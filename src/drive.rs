//! The controller's side of a mapped drive: a device's files mounted on this machine as a disk.
//!
//! A drive is a file transfer session without a window. The device's files are served to this
//! machine's own WebDAV client from a loopback address, under a path nobody else knows, and the
//! system mounts that: no driver is installed. The drive lives as long as its session; when
//! either ends, so does the other.

use crate::client::{Client, Data, Interface, LoginConfigHandler};
use async_trait::async_trait;
use base::message_proto::*;
use dav_server::{
    davpath::DavPath,
    fakels::FakeLs,
    fs::{
        DavDirEntry, DavFile, DavFileSystem, DavMetaData, FsError, FsFuture, FsResult, FsStream,
        OpenOptions, ReadDirMeta,
    },
    DavHandler,
};
use futures_util::FutureExt;
use hbb_common::{
    bail,
    config::LocalConfig,
    log,
    protobuf::Message as _,
    rendezvous_proto::ConnType,
    tokio::{
        self,
        sync::{mpsc, oneshot},
    },
    ResultType, Stream,
};
use std::{
    collections::HashMap,
    io::SeekFrom,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The most asked of the device at once, as it answers.
const CHUNK: usize = 256 * 1024;
/// How long an answer about a file is taken as still true. The system's file browser asks
/// about the same file many times in a row.
const KEPT: Duration = Duration::from_secs(2);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

type Told = drive_response::Union;
type Asked = drive_request::Union;

// --- the session ---

#[derive(Clone)]
struct Ui {
    lc: Arc<RwLock<LoginConfigHandler>>,
}

#[async_trait]
impl Interface for Ui {
    fn send(&self, _data: Data) {}
    fn msgbox(&self, _msgtype: &str, _title: &str, _text: &str, _link: &str) {}
    fn handle_login_error(&self, _err: &str) -> bool {
        false
    }
    fn handle_peer_info(&self, _pi: PeerInfo) {}
    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}
    async fn handle_hash(
        &self,
        _pass: &str,
        _hash: Hash,
        _trust: &mut crate::trusted_devices::client::Session,
        _peer: &mut Stream,
    ) -> bool {
        true
    }
    async fn handle_login_from_ui(
        &self,
        _os_username: String,
        _os_password: String,
        _password: String,
        _remember: bool,
        _trust: &mut crate::trusted_devices::client::Session,
        _peer: &mut Stream,
    ) {
    }
    async fn handle_test_delay(&self, _t: TestDelay, _peer: &mut Stream) {}
    fn get_lch(&self) -> Arc<RwLock<LoginConfigHandler>> {
        self.lc.clone()
    }
}

type Question = (Asked, oneshot::Sender<Told>);

/// The device, asked one thing at a time by whoever holds this.
#[derive(Clone)]
struct Remote {
    tx: mpsc::UnboundedSender<Question>,
}

impl Remote {
    async fn ask(&self, asked: Asked) -> FsResult<Told> {
        let (tx, rx) = oneshot::channel();
        self.tx.send((asked, tx)).map_err(|_| FsError::GeneralFailure)?;
        match tokio::time::timeout(ANSWER_TIMEOUT, rx).await {
            Ok(Ok(Told::Error(err))) => Err(match err.as_str() {
                "not_found" => FsError::NotFound,
                "exists" | "not_empty" => FsError::Exists,
                "denied" | "read_only" | "bad_path" => FsError::Forbidden,
                _ => {
                    log::warn!("drive: the device answered {err}");
                    FsError::GeneralFailure
                }
            }),
            Ok(Ok(told)) => Ok(told),
            _ => Err(FsError::GeneralFailure),
        }
    }

    async fn done(&self, asked: Asked) -> FsResult<()> {
        self.ask(asked).await.map(|_| ())
    }
}

/// What the device said of itself at login.
struct Device {
    hostname: String,
}

/// Opens the session and logs in. A grant for the device is used if one waits for it.
async fn connect(id: &str) -> ResultType<(Stream, Device)> {
    let mut lc = LoginConfigHandler::default();
    lc.initialize(id.to_owned(), ConnType::FILE_TRANSFER, None, false, None, None, None, "");
    let ui = Ui { lc: Arc::new(RwLock::new(lc)) };
    let key = crate::get_key(false).await;
    let token = LocalConfig::get_option("access_token");
    let ((mut conn, ..), _) = Client::start(id, &key, &token, ConnType::FILE_TRANSFER, ui.clone()).await?;
    let login = async {
        loop {
            let Some(Ok(bytes)) = conn.next().await else { bail!("The connection was closed") };
            let Ok(msg) = Message::parse_from_bytes(&bytes) else { continue };
            match msg.union {
                Some(message::Union::Hash(_)) => {
                    let login = ui.lc.read().unwrap().create_login_msg(String::new(), String::new(), vec![]);
                    conn.send(&login).await?;
                }
                Some(message::Union::LoginResponse(answer)) => match answer.union {
                    Some(login_response::Union::Error(err)) => bail!(err),
                    Some(login_response::Union::PeerInfo(info)) => return Ok(info),
                    _ => bail!("The device did not answer the login"),
                },
                _ => {}
            }
        }
    };
    let info: PeerInfo = match tokio::time::timeout(Duration::from_secs(30), login).await {
        Ok(answer) => answer?,
        Err(_) => bail!("The device did not answer in time"),
    };
    let maps = serde_json::from_str::<serde_json::Value>(&info.platform_additions)
        .ok()
        .and_then(|told| told.get("drive").and_then(|drive| drive.as_bool()))
        .unwrap_or(false);
    if !maps {
        bail!("drive-unsupported-tip");
    }
    Ok((conn, Device { hostname: info.hostname }))
}

/// Carries questions to the device and its answers back, until either side is gone.
async fn carry(mut conn: Stream, mut rx: mpsc::UnboundedReceiver<Question>) {
    let mut waiting: HashMap<i32, oneshot::Sender<Told>> = HashMap::new();
    let mut next_id = 0i32;
    loop {
        tokio::select! {
            received = conn.next() => {
                let Some(Ok(bytes)) = received else { break };
                let Ok(msg) = Message::parse_from_bytes(&bytes) else { continue };
                match msg.union {
                    Some(message::Union::TestDelay(delay)) => {
                        crate::client::handle_test_delay(delay, &mut conn).await;
                    }
                    Some(message::Union::FileResponse(response)) => {
                        if let Some(file_response::Union::Drive(answer)) = response.union {
                            if let (Some(tx), Some(told)) = (waiting.remove(&answer.id), answer.union) {
                                tx.send(told).ok();
                            }
                        }
                    }
                    _ => {}
                }
            }
            question = rx.recv() => {
                // Nobody asks any more: the drive was taken away.
                let Some((asked, tx)) = question else { break };
                next_id = next_id.wrapping_add(1);
                waiting.insert(next_id, tx);
                let mut action = FileAction::new();
                action.set_drive(DriveRequest { id: next_id, union: Some(asked), ..Default::default() });
                let mut msg = Message::new();
                msg.set_file_action(action);
                if conn.send(&msg).await.is_err() {
                    break;
                }
            }
        }
    }
}

// --- the device's files, as the WebDAV server asks for them ---

#[derive(Clone, Debug)]
struct Meta {
    len: u64,
    modified: u64,
    dir: bool,
}

impl Meta {
    fn of(entry: &FileEntry) -> Self {
        Meta {
            len: entry.size,
            modified: entry.modified_time,
            dir: entry.entry_type.enum_value() != Ok(FileType::File),
        }
    }
}

impl DavMetaData for Meta {
    fn len(&self) -> u64 {
        self.len
    }
    fn modified(&self) -> FsResult<SystemTime> {
        Ok(UNIX_EPOCH + Duration::from_secs(self.modified))
    }
    fn is_dir(&self) -> bool {
        self.dir
    }
    fn is_symlink(&self) -> bool {
        false
    }
}

struct Entry {
    name: String,
    meta: Meta,
}

impl DavDirEntry for Entry {
    fn name(&self) -> Vec<u8> {
        self.name.clone().into_bytes()
    }
    fn metadata(&'_ self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        let meta: Box<dyn DavMetaData> = Box::new(self.meta.clone());
        async move { Ok(meta) }.boxed()
    }
}

#[derive(Default)]
struct Kept {
    files: HashMap<String, (Instant, Option<Meta>)>,
    folders: HashMap<String, (Instant, Vec<(String, Meta)>)>,
}

#[derive(Clone)]
struct Files {
    remote: Remote,
    /// The folder of the device the drive shows, `/` for all of it.
    root: String,
    kept: Arc<Mutex<Kept>>,
}

fn joined(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}

impl Files {
    /// The device's path for one of the drive's.
    fn at(&self, path: &DavPath) -> FsResult<String> {
        let within = path.as_pathbuf();
        let within = within.to_str().ok_or(FsError::Forbidden)?.trim_matches('/');
        if within.split('/').any(|name| name == "..") {
            return Err(FsError::Forbidden);
        }
        Ok(if within.is_empty() { self.root.clone() } else { joined(&self.root, within) })
    }

    fn changed(&self) {
        let mut kept = self.kept.lock().unwrap();
        kept.files.clear();
        kept.folders.clear();
    }

    async fn stat(&self, at: &str) -> FsResult<Meta> {
        if let Some((when, meta)) = self.kept.lock().unwrap().files.get(at) {
            if when.elapsed() < KEPT {
                return meta.clone().ok_or(FsError::NotFound);
            }
        }
        let answer = match self.remote.ask(Asked::Stat(at.to_owned())).await {
            Ok(Told::Entry(entry)) => Ok(Meta::of(&entry)),
            Ok(_) => Err(FsError::GeneralFailure),
            Err(err) => Err(err),
        };
        if matches!(answer, Ok(_) | Err(FsError::NotFound)) {
            let mut kept = self.kept.lock().unwrap();
            if kept.files.len() > 4096 {
                kept.files.clear();
            }
            kept.files.insert(at.to_owned(), (Instant::now(), answer.clone().ok()));
        }
        answer
    }

    async fn list(&self, at: &str) -> FsResult<Vec<(String, Meta)>> {
        if let Some((when, entries)) = self.kept.lock().unwrap().folders.get(at) {
            if when.elapsed() < KEPT {
                return Ok(entries.clone());
            }
        }
        let Told::Entries(listed) = self.remote.ask(Asked::List(at.to_owned())).await? else {
            return Err(FsError::GeneralFailure);
        };
        let entries: Vec<(String, Meta)> = listed
            .entries
            .iter()
            .filter(|entry| !entry.name.is_empty() && !entry.name.contains('/'))
            .map(|entry| (entry.name.clone(), Meta::of(entry)))
            .collect();
        let mut kept = self.kept.lock().unwrap();
        if kept.folders.len() > 256 {
            kept.folders.clear();
        }
        let now = Instant::now();
        for (name, meta) in &entries {
            kept.files.insert(joined(at, name), (now, Some(meta.clone())));
        }
        kept.folders.insert(at.to_owned(), (now, entries.clone()));
        Ok(entries)
    }
}

#[derive(Debug)]
struct Open {
    at: String,
    pos: u64,
    #[allow(dead_code)]
    files: FilesDebug,
}

/// `Files`, for a file that is open; printed as nothing.
#[derive(Clone)]
struct FilesDebug(Files);

impl std::fmt::Debug for FilesDebug {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Files")
    }
}

impl Open {
    async fn write(&mut self, data: &[u8]) -> FsResult<()> {
        for part in data.chunks(CHUNK) {
            self.files
                .0
                .remote
                .done(Asked::Write(DriveWrite {
                    path: self.at.clone(),
                    offset: self.pos,
                    data: part.to_vec().into(),
                    ..Default::default()
                }))
                .await?;
            self.pos += part.len() as u64;
        }
        self.files.0.changed();
        Ok(())
    }
}

impl DavFile for Open {
    fn metadata(&'_ mut self) -> FsFuture<'_, Box<dyn DavMetaData>> {
        async move {
            let meta: Box<dyn DavMetaData> = Box::new(self.files.0.stat(&self.at).await?);
            Ok(meta)
        }
        .boxed()
    }

    fn write_buf(&'_ mut self, mut buf: Box<dyn bytes::Buf + Send>) -> FsFuture<'_, ()> {
        async move {
            let data = buf.copy_to_bytes(buf.remaining());
            self.write(&data).await
        }
        .boxed()
    }

    fn write_bytes(&'_ mut self, buf: bytes::Bytes) -> FsFuture<'_, ()> {
        async move { self.write(&buf).await }.boxed()
    }

    fn read_bytes(&'_ mut self, count: usize) -> FsFuture<'_, bytes::Bytes> {
        async move {
            let mut read = bytes::BytesMut::new();
            while read.len() < count {
                let Told::Data(data) = self
                    .files
                    .0
                    .remote
                    .ask(Asked::Read(DriveRead {
                        path: self.at.clone(),
                        offset: self.pos,
                        length: (count - read.len()).min(CHUNK) as u32,
                        ..Default::default()
                    }))
                    .await?
                else {
                    return Err(FsError::GeneralFailure);
                };
                // The end of the file.
                if data.is_empty() {
                    break;
                }
                self.pos += data.len() as u64;
                read.extend_from_slice(&data);
            }
            Ok(read.freeze())
        }
        .boxed()
    }

    fn seek(&'_ mut self, pos: SeekFrom) -> FsFuture<'_, u64> {
        async move {
            self.pos = match pos {
                SeekFrom::Start(at) => at,
                SeekFrom::Current(by) => self.pos.saturating_add_signed(by),
                SeekFrom::End(by) => self.files.0.stat(&self.at).await?.len.saturating_add_signed(by),
            };
            Ok(self.pos)
        }
        .boxed()
    }

    fn flush(&'_ mut self) -> FsFuture<'_, ()> {
        async move { Ok(()) }.boxed()
    }
}

impl DavFileSystem for Files {
    fn open<'a>(&'a self, path: &'a DavPath, options: OpenOptions) -> FsFuture<'a, Box<dyn DavFile>> {
        async move {
            let at = self.at(path)?;
            let mut pos = 0;
            if options.create_new || options.create || options.truncate {
                self.remote
                    .done(Asked::Create(DriveCreate {
                        path: at.clone(),
                        new_only: options.create_new,
                        truncate: options.truncate,
                        ..Default::default()
                    }))
                    .await?;
                self.changed();
            } else {
                let meta = self.stat(&at).await?;
                if meta.dir {
                    return Err(FsError::Forbidden);
                }
                if options.append {
                    pos = meta.len;
                }
            }
            let open: Box<dyn DavFile> = Box::new(Open { at, pos, files: FilesDebug(self.clone()) });
            Ok(open)
        }
        .boxed()
    }

    fn read_dir<'a>(
        &'a self,
        path: &'a DavPath,
        _meta: ReadDirMeta,
    ) -> FsFuture<'a, FsStream<Box<dyn DavDirEntry>>> {
        async move {
            let entries = self.list(&self.at(path)?).await?;
            let stream = futures_util::stream::iter(entries.into_iter().map(|(name, meta)| {
                let entry: Box<dyn DavDirEntry> = Box::new(Entry { name, meta });
                Ok(entry)
            }));
            let stream: FsStream<Box<dyn DavDirEntry>> = Box::pin(stream);
            Ok(stream)
        }
        .boxed()
    }

    fn metadata<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, Box<dyn DavMetaData>> {
        async move {
            let meta: Box<dyn DavMetaData> = Box::new(self.stat(&self.at(path)?).await?);
            Ok(meta)
        }
        .boxed()
    }

    fn symlink_metadata<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, Box<dyn DavMetaData>> {
        self.metadata(path)
    }

    fn create_dir<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        async move {
            let done = self.remote.done(Asked::CreateDir(self.at(path)?)).await;
            self.changed();
            done
        }
        .boxed()
    }

    fn remove_dir<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        async move {
            let done = self.remote.done(Asked::RemoveDir(self.at(path)?)).await;
            self.changed();
            done
        }
        .boxed()
    }

    fn remove_file<'a>(&'a self, path: &'a DavPath) -> FsFuture<'a, ()> {
        async move {
            let done = self.remote.done(Asked::RemoveFile(self.at(path)?)).await;
            self.changed();
            done
        }
        .boxed()
    }

    fn rename<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        async move {
            let moved = DriveMove { from: self.at(from)?, to: self.at(to)?, ..Default::default() };
            let done = self.remote.done(Asked::Rename(moved)).await;
            self.changed();
            done
        }
        .boxed()
    }

    fn copy<'a>(&'a self, from: &'a DavPath, to: &'a DavPath) -> FsFuture<'a, ()> {
        async move {
            let moved = DriveMove { from: self.at(from)?, to: self.at(to)?, ..Default::default() };
            let done = self.remote.done(Asked::Copy(moved)).await;
            self.changed();
            done
        }
        .boxed()
    }

    fn get_quota(&'_ self) -> FsFuture<'_, (u64, Option<u64>)> {
        async move {
            match self.remote.ask(Asked::Space(self.root.clone())).await {
                Ok(Told::Space(space)) => Ok((space.total.saturating_sub(space.free), Some(space.total))),
                _ => Err(FsError::NotImplemented),
            }
        }
        .boxed()
    }
}

// --- served on this machine, and mounted ---

/// Serves the files to this machine alone, under `prefix`. Answers the port.
async fn serve(files: Files, prefix: String) -> ResultType<(u16, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let handler = DavHandler::builder()
        .filesystem(Box::new(files))
        .locksystem(FakeLs::new())
        .strip_prefix(prefix.clone())
        .read_buf_size(CHUNK)
        .build_handler();
    let host = format!("127.0.0.1:{port}");
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { break };
            let (handler, prefix, host) = (handler.clone(), prefix.clone(), host.clone());
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
                    let (handler, prefix, host) = (handler.clone(), prefix.clone(), host.clone());
                    async move {
                        // Only who was told the path, and only by this machine's own name for
                        // itself: a page in a browser is told neither.
                        let named = request.headers().get(hyper::header::HOST).and_then(|h| h.to_str().ok()) == Some(host.as_str());
                        let path = request.uri().path();
                        let within = path == prefix || path.starts_with(&format!("{prefix}/"));
                        if !named || !within {
                            let mut refused = hyper::Response::new(dav_server::body::Body::empty());
                            *refused.status_mut() = hyper::StatusCode::NOT_FOUND;
                            return Ok::<_, std::convert::Infallible>(refused);
                        }
                        Ok(handler.handle(request).await)
                    }
                });
                let io = hyper_util::rt::TokioIo::new(stream);
                hyper::server::conn::http1::Builder::new().serve_connection(io, service).await.ok();
            });
        }
    });
    Ok((port, task))
}

fn run(program: &str, args: &[&str]) -> ResultType<String> {
    let output = std::process::Command::new(program).args(args).output()?;
    if !output.status.success() {
        bail!("{program}: {}", String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Mounts what is served at `url`. Answers where it is on this machine.
#[cfg(target_os = "macos")]
fn mount(url: &str, name: &str) -> ResultType<String> {
    let place = hbb_common::config::Config::get_home().join(crate::get_app_name()).join(name);
    std::fs::create_dir_all(&place)?;
    let at = place.to_string_lossy().to_string();
    run("/sbin/mount_webdav", &["-S", "-v", name, url, &at])?;
    Ok(at)
}

#[cfg(target_os = "macos")]
fn unmount(place: &str) {
    if run("/sbin/umount", &[place]).is_err() {
        run("/usr/sbin/diskutil", &["unmount", "force", place]).ok();
    }
    std::fs::remove_dir(place).ok();
}

/// A free drive letter, from the end of the alphabet.
#[cfg(windows)]
fn free_letter() -> Option<char> {
    let taken = unsafe { winapi::um::fileapi::GetLogicalDrives() };
    (b'D'..=b'Z').rev().find(|letter| taken & (1 << (letter - b'A')) == 0).map(char::from)
}

#[cfg(windows)]
fn mount(url: &str, _name: &str) -> ResultType<String> {
    let Some(letter) = free_letter() else { bail!("No drive letter is free") };
    let at = format!("{letter}:");
    run("net", &["use", &at, url, "/persistent:no"])?;
    Ok(at)
}

#[cfg(windows)]
fn unmount(place: &str) {
    run("net", &["use", place, "/delete", "/y"]).ok();
}

#[cfg(target_os = "linux")]
fn mount(url: &str, _name: &str) -> ResultType<String> {
    let location = url.replacen("http://", "dav://", 1);
    run("gio", &["mount", &location])?;
    Ok(location)
}

#[cfg(target_os = "linux")]
fn unmount(place: &str) {
    run("gio", &["mount", "-u", place]).ok();
}

/// Shows a mounted drive in the system's file browser.
pub fn show(place: &str) {
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(windows)]
    let program = "explorer";
    #[cfg(target_os = "linux")]
    let program = "xdg-open";
    std::process::Command::new(program).arg(place).spawn().ok();
}

/// A name for the drive that is one plain folder name.
fn drive_name(hostname: &str, id: &str) -> String {
    let name: String = hostname
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        .collect();
    let name = name.trim_matches(|c| c == '.' || c == ' ').to_owned();
    if name.is_empty() {
        id.to_owned()
    } else {
        name
    }
}

struct Mapped {
    place: String,
    name: String,
    served: tokio::task::JoinHandle<()>,
    carried: tokio::task::JoinHandle<()>,
}

lazy_static::lazy_static! {
    static ref RUNTIME: tokio::runtime::Runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("drive")
        .enable_all()
        .build()
        .expect("the drives' runtime");
    static ref DRIVES: Mutex<HashMap<String, Mapped>> = Default::default();
}

async fn open(id: String) -> ResultType<String> {
    let (conn, device) = connect(&id).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let ended = id.clone();
    let carried = tokio::spawn(async move {
        carry(conn, rx).await;
        // The session is over: the drive goes with it.
        tokio::task::spawn_blocking(move || unmap(&ended));
    });
    let files = Files { remote: Remote { tx }, root: "/".to_owned(), kept: Default::default() };
    let name = drive_name(&device.hostname, &id);
    let secret: String = (0..32).map(|_| format!("{:x}", hbb_common::rand::random::<u8>() & 15)).collect();
    let prefix = format!("/{secret}/{}", name.replace(' ', "-"));
    let (port, served) = match serve(files, prefix.clone()).await {
        Ok(served) => served,
        Err(err) => {
            carried.abort();
            return Err(err);
        }
    };
    let url = format!("http://127.0.0.1:{port}{prefix}/");
    let mounted = {
        let name = name.clone();
        tokio::task::spawn_blocking(move || mount(&url, &name)).await?
    };
    let place = match mounted {
        Ok(place) => place,
        Err(err) => {
            served.abort();
            carried.abort();
            return Err(err);
        }
    };
    DRIVES.lock().unwrap().insert(id, Mapped { place: place.clone(), name, served, carried });
    Ok(place)
}

extern "C" fn at_exit() {
    unmap_all();
}

/// Mounts a device's files as a drive of this machine. Answers where the drive is. Not to be
/// called from a thread of an async runtime.
pub fn map(id: &str) -> ResultType<String> {
    if let Some(mapped) = DRIVES.lock().unwrap().get(id) {
        return Ok(mapped.place.clone());
    }
    // A drive whose server is gone hangs whoever looks at it: none outlives this process.
    static AT_EXIT: std::sync::Once = std::sync::Once::new();
    AT_EXIT.call_once(|| unsafe {
        hbb_common::libc::atexit(at_exit);
    });
    RUNTIME.block_on(open(id.to_owned()))
}

/// Takes a device's drive away, and ends its session.
pub fn unmap(id: &str) {
    let Some(mapped) = DRIVES.lock().unwrap().remove(id) else { return };
    unmount(&mapped.place);
    mapped.served.abort();
    mapped.carried.abort();
}

/// Takes every drive away: the app is closing.
pub fn unmap_all() {
    let ids: Vec<String> = DRIVES.lock().unwrap().keys().cloned().collect();
    for id in ids {
        unmap(&id);
    }
}

/// The drives there are, as JSON: `[{"id": …, "place": …, "name": …}]`.
pub fn mapped() -> String {
    let drives: Vec<serde_json::Value> = DRIVES
        .lock()
        .unwrap()
        .iter()
        .map(|(id, mapped)| serde_json::json!({ "id": id, "place": mapped.place, "name": mapped.name }))
        .collect();
    serde_json::Value::Array(drives).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_is_named_by_one_plain_folder_name() {
        assert_eq!(drive_name("Front desk-2", "123"), "Front desk-2");
        assert_eq!(drive_name("../../etc", "123"), "etc");
        assert_eq!(drive_name("a/b\\c:d", "123"), "abcd");
        assert_eq!(drive_name("", "123"), "123");
        assert_eq!(drive_name("...", "123"), "123");
        assert_eq!(drive_name("收银台", "123"), "收银台");
    }

    /// The whole way, against a running device: `SR_LIVE_ID` its ID, and with `SR_LIVE_GRANT`
    /// a grant for it. Mounts its drive, reads and writes through the mount, and takes it away.
    #[test]
    #[ignore]
    fn a_running_device_s_files_are_mounted_read_and_written() {
        let id = std::env::var("SR_LIVE_ID").expect("SR_LIVE_ID");
        // `SR_LIVE_APP`: settings of its own, apart from the SuperRemote installed here.
        let app = std::env::var("SR_LIVE_APP").expect("SR_LIVE_APP");
        assert_ne!(app, "SuperRemote", "the live controller must not be the installed one");
        *hbb_common::config::APP_NAME.write().unwrap() = app;
        if let Ok(grant) = std::env::var("SR_LIVE_GRANT") {
            crate::provider::set_grant(&id, grant);
        }
        let place = match map(&id) {
            Ok(place) => place,
            Err(err) => {
                println!("LIVE drive not mapped: {err}");
                return;
            }
        };
        println!("LIVE drive at {place}: {}", mapped());
        let folder = std::env::var("SR_LIVE_FOLDER").expect("SR_LIVE_FOLDER, a folder of the device to work in");
        let there = format!("{place}{folder}");
        let listed = std::fs::read_dir(&there).map(|d| d.count());
        println!("LIVE listed {there}: {listed:?}");
        let file = format!("{there}/drive-live.txt");
        let wrote = std::fs::write(&file, vec![b'x'; 700_000]);
        let read = std::fs::read(&file).map(|data| data.len());
        println!("LIVE wrote {wrote:?}, read back {read:?}, on the device {:?}", std::fs::metadata(format!("{folder}/drive-live.txt")).map(|m| m.len()));
        let renamed = std::fs::rename(&file, format!("{there}/drive-live-2.txt"));
        let removed = std::fs::remove_file(format!("{there}/drive-live-2.txt"));
        println!("LIVE renamed {renamed:?}, removed {removed:?}");
        if std::env::var("SR_LIVE_KEEP").is_ok() {
            println!("LIVE kept for 120 s");
            std::thread::sleep(Duration::from_secs(120));
        }
        unmap(&id);
        println!("LIVE unmapped: {}", mapped());
    }
}
