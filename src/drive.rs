//! The controller's side of a mapped drive: a device's files mounted on this machine as a disk.
//!
//! A drive is a file transfer session without a window. The device's files are served to this
//! machine's own WebDAV client from a loopback address, under a path nobody else knows, and the
//! system mounts that: no driver is installed. The drive lives as long as its session; when
//! either ends, so does the other.
//!
//! The other direction (SRM28) is here too. A controller offers a folder of its own on such a
//! session ([`offer`]); the device mounts it the same way ([`Guest`]) and asks the controller
//! for the files, which answers as a device does, inside that folder.

use crate::client::{Client, Data, Interface, LoginConfigHandler};
use async_trait::async_trait;
use base::message_proto::*;
use dav_server::{
    davpath::DavPath,
    fs::{
        DavDirEntry, DavFile, DavFileSystem, DavMetaData, FsError, FsFuture, FsResult, FsStream,
        OpenOptions, ReadDirMeta,
    },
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

/// The remembered password as a login sends it: hashed once more with the device's challenge.
/// `kept` is the password as it is remembered, hashed with the device's salt.
fn remembered(kept: &[u8], hash: &Hash) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut kept = kept.to_vec();
    // A live test names the password itself.
    #[cfg(test)]
    if let Ok(typed) = std::env::var("SR_LIVE_PASSWORD") {
        let mut hasher = Sha256::new();
        hasher.update(typed);
        hasher.update(&hash.salt);
        kept = hasher.finalize()[..].into();
    }
    if kept.is_empty() {
        return Vec::new();
    }
    let mut hasher = Sha256::new();
    hasher.update(&kept);
    hasher.update(&hash.challenge);
    hasher.finalize()[..].into()
}

/// Opens the session and logs in. A grant for the device is used if one waits for it.
/// `able`: what the device must have said it can, `drive` or `drive_offer`.
async fn connect(id: &str, able: &str) -> ResultType<(Stream, Device)> {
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
                Some(message::Union::Hash(hash)) => {
                    // A device reached by its password takes the one this controller remembers
                    // for it; one that takes a grant looks at the grant alone.
                    let kept = std::ops::Deref::deref(&*ui.lc.read().unwrap()).password.clone();
                    let password = remembered(&kept, &hash);
                    let login = ui.lc.read().unwrap().create_login_msg(String::new(), String::new(), password);
                    conn.send(&login).await?;
                }
                Some(message::Union::LoginResponse(answer)) => match answer.union {
                    Some(login_response::Union::Error(err)) => bail!(err),
                    Some(login_response::Union::PeerInfo(info)) => return Ok(info),
                    _ => bail!("The device did not answer the login"),
                },
                // The device measures the delay from the start, and asks again only once it
                // was answered: one left unanswered here is the last, and with nothing else
                // said the device ends the session after half a minute.
                Some(message::Union::TestDelay(delay)) => {
                    crate::client::handle_test_delay(delay, &mut conn).await;
                }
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
        .and_then(|told| told.get(able).and_then(|drive| drive.as_bool()))
        .unwrap_or(false);
    if !maps {
        bail!(if able == "drive" { "drive-unsupported-tip" } else { "drive-offer-unsupported-tip" });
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

lazy_static::lazy_static! {
    static ref RUNTIME: tokio::runtime::Runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("drive")
        .enable_all()
        .build()
        .expect("the drives' runtime");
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

// --- this machine's folder, offered to a device (SRM28) ---

struct Offer {
    folder: String,
    place: String,
    read_only: bool,
    carried: tokio::task::JoinHandle<()>,
}

lazy_static::lazy_static! {
    static ref OFFERS: Mutex<HashMap<String, Offer>> = Default::default();
}

/// Answers what the device asks about the offered folder, until either side is gone.
/// `placed` is told where the device mounted it, or why it did not.
async fn answer_asks(
    mut conn: Stream,
    root: crate::server::drive::Offered,
    read_only: bool,
    placed: oneshot::Sender<Result<String, String>>,
) {
    let mut placed = Some(placed);
    let root = Arc::new(root);
    let (tx, mut rx) = mpsc::unbounded_channel::<DriveResponse>();
    loop {
        tokio::select! {
            received = conn.next() => {
                let Some(Ok(bytes)) = received else { break };
                let Ok(msg) = Message::parse_from_bytes(&bytes) else { continue };
                match msg.union {
                    Some(message::Union::TestDelay(delay)) => {
                        crate::client::handle_test_delay(delay, &mut conn).await;
                    }
                    Some(message::Union::FileResponse(response)) => match response.union {
                        Some(file_response::Union::DriveAsk(request)) => {
                            let (tx, root) = (tx.clone(), root.clone());
                            // It may wait on the disk.
                            tokio::task::spawn_blocking(move || {
                                tx.send(root.told(&request, read_only)).ok();
                            });
                        }
                        Some(file_response::Union::DriveOffered(told)) => {
                            if let Some(placed) = placed.take() {
                                placed.send(if told.error.is_empty() { Ok(told.place) } else { Err(told.error) }).ok();
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            Some(told) = rx.recv() => {
                let mut action = FileAction::new();
                action.set_drive_told(told);
                let mut msg = Message::new();
                msg.set_file_action(action);
                if conn.send(&msg).await.is_err() {
                    break;
                }
            }
        }
    }
}

async fn offering(id: String, folder: String, read_only: bool) -> ResultType<String> {
    let root = match crate::server::drive::offered(&folder) {
        Ok(root) => root,
        Err(err) => bail!(err),
    };
    let (mut conn, _device) = connect(&id, "drive_offer").await?;
    let mut action = FileAction::new();
    action.set_drive_offer(DriveOffer { name: crate::common::hostname(), read_only, ..Default::default() });
    let mut msg = Message::new();
    msg.set_file_action(action);
    conn.send(&msg).await?;
    let (placed_tx, placed_rx) = oneshot::channel();
    let ended = id.clone();
    let carried = tokio::spawn(async move {
        answer_asks(conn, root, read_only, placed_tx).await;
        // The session is over: the folder is offered no more.
        tokio::task::spawn_blocking(move || withdraw(&ended));
    });
    // The device asks about the folder while it mounts it.
    let place = match tokio::time::timeout(Duration::from_secs(90), placed_rx).await {
        Ok(Ok(Ok(place))) => place,
        Ok(Ok(Err(err))) => {
            carried.abort();
            bail!(err);
        }
        _ => {
            carried.abort();
            bail!("The device did not answer in time");
        }
    };
    OFFERS.lock().unwrap().insert(id, Offer { folder, place: place.clone(), read_only, carried });
    Ok(place)
}

/// Offers a folder of this machine to a device, which mounts it as a drive of its own. Answers
/// where the drive is on the device. Not to be called from a thread of an async runtime.
pub fn offer(id: &str, folder: &str, read_only: bool) -> ResultType<String> {
    if let Some(offered) = OFFERS.lock().unwrap().get(id) {
        if offered.folder == folder && offered.read_only == read_only {
            return Ok(offered.place.clone());
        }
    }
    withdraw(id);
    RUNTIME.block_on(offering(id.to_owned(), folder.to_owned(), read_only))
}

/// Takes the offered folder back: its session ends, and the device's drive with it.
pub fn withdraw(id: &str) {
    let Some(offered) = OFFERS.lock().unwrap().remove(id) else { return };
    offered.carried.abort();
}

/// The folders offered now, as JSON: `[{"id": …, "folder": …, "place": …, "read_only": …}]`.
pub fn offers() -> String {
    let offers: Vec<serde_json::Value> = OFFERS
        .lock()
        .unwrap()
        .iter()
        .map(|(id, offered)| {
            serde_json::json!({
                "id": id,
                "folder": offered.folder,
                "place": offered.place,
                "read_only": offered.read_only,
            })
        })
        .collect();
    serde_json::Value::Array(offers).to_string()
}

// --- a controller's folder on this device: what both kinds of device share (SRM28) ---

type Waiting = Arc<Mutex<HashMap<i32, oneshot::Sender<Told>>>>;

/// The controller, asked about its offered folder through `send`, which carries a message to
/// it and says whether it could. Answers who to ask, who waits for answers, and the task.
fn asking(
    send: Arc<dyn Fn(Message) -> bool + Send + Sync>,
) -> (Remote, Waiting, tokio::task::JoinHandle<()>) {
    let waiting = Waiting::default();
    let (tx, mut rx) = mpsc::unbounded_channel::<Question>();
    let task = {
        let waiting = waiting.clone();
        RUNTIME.spawn(async move {
            let mut next_id = 0i32;
            while let Some((asked, answer)) = rx.recv().await {
                next_id = next_id.wrapping_add(1);
                waiting.lock().unwrap().insert(next_id, answer);
                let mut response = FileResponse::new();
                response.set_drive_ask(DriveRequest { id: next_id, union: Some(asked), ..Default::default() });
                let mut msg = Message::new();
                msg.set_file_response(response);
                if !send(msg) {
                    break;
                }
            }
        })
    };
    (Remote { tx }, waiting, task)
}

fn tell_offered(send: &Arc<dyn Fn(Message) -> bool + Send + Sync>, told: DriveOffered) {
    let mut response = FileResponse::new();
    response.set_drive_offered(told);
    let mut msg = Message::new();
    msg.set_file_response(response);
    send(msg);
}

// What follows mounts: a computer's part. An Android controller mounts nothing and reaches a
// device's files through the system's Files app (`files_app`, below).
#[cfg(not(target_os = "android"))]
mod mounting {
    use super::*;
    use dav_server::{fakels::FakeLs, DavHandler};

    // --- served on this machine, and mounted ---

    /// Told by the helper that mounts for the person at this machine where the drive is (Windows,
    /// where the service is another account): the path it reports at, and who waits for it.
    type Report = (String, std::sync::mpsc::Sender<String>);

    /// Serves the files to this machine alone, under `prefix`. Answers the port.
    async fn serve(
        files: Files,
        prefix: String,
        report: Option<Report>,
    ) -> ResultType<(u16, tokio::task::JoinHandle<()>)> {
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
                let report = report.clone();
                tokio::spawn(async move {
                    let service = hyper::service::service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
                        let (handler, prefix, host) = (handler.clone(), prefix.clone(), host.clone());
                        let report = report.clone();
                        async move {
                            // Only who was told the path, and only by this machine's own name for
                            // itself: a page in a browser is told neither.
                            let named = request.headers().get(hyper::header::HOST).and_then(|h| h.to_str().ok()) == Some(host.as_str());
                            let path = request.uri().path();
                            if let (true, Some((at, tx))) = (named, report.as_ref()) {
                                if path == at {
                                    tx.send(request.uri().query().unwrap_or_default().to_owned()).ok();
                                    return Ok(hyper::Response::new(dav_server::body::Body::empty()));
                                }
                            }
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

    struct Mapped {
        place: String,
        name: String,
        served: tokio::task::JoinHandle<()>,
        carried: tokio::task::JoinHandle<()>,
    }

    lazy_static::lazy_static! {
        static ref DRIVES: Mutex<HashMap<String, Mapped>> = Default::default();
    }

    async fn open(id: String) -> ResultType<String> {
        let (conn, device) = connect(&id, "drive").await?;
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
        let (port, served) = match serve(files, prefix.clone(), None).await {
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

    // --- a controller's folder, mounted on this device (SRM28) ---

    #[derive(Default)]
    struct GuestState {
        place: Option<String>,
        served: Option<tokio::task::JoinHandle<()>>,
        gone: bool,
    }

    lazy_static::lazy_static! {
        /// Where controllers' folders are mounted on this device: none outlives this process.
        static ref GUESTS: Mutex<Vec<String>> = Default::default();
    }

    extern "C" fn guests_at_exit() {
        let places: Vec<String> = std::mem::take(&mut *GUESTS.lock().unwrap());
        for place in places {
            unmount_here(&place);
        }
    }

    /// Mounts for the person at this machine. On Windows the service is another account, whose
    /// drive letters the person does not see: there a helper started as the person mounts, and
    /// tells where through `report`.
    fn mount_here(url: &str, name: &str, _report: Option<(&str, &std::sync::mpsc::Receiver<String>)>) -> ResultType<String> {
        #[cfg(windows)]
        if crate::platform::is_root() {
            let Some((report, told)) = _report else { bail!("No way to hear of the drive") };
            crate::platform::run_as_user(vec!["--drive-mount", url, report])?;
            let told = match told.recv_timeout(Duration::from_secs(60)) {
                Ok(told) => told,
                Err(_) => bail!("The drive was not mounted in time"),
            };
            return match told.split_once('=') {
                Some(("at", place)) if !place.is_empty() => Ok(place.to_owned()),
                Some(("error", err)) => bail!(err.to_owned()),
                _ => bail!("The drive was not mounted"),
            };
        }
        mount(url, name)
    }

    fn unmount_here(place: &str) {
        #[cfg(windows)]
        if crate::platform::is_root() {
            crate::platform::run_as_user(vec!["--drive-unmount", place]).ok();
            return;
        }
        unmount(place);
    }

    /// The helper of [`mount_here`], run as the person at the machine: mounts what is at `url` and
    /// tells the service where at `report`.
    #[cfg(windows)]
    pub fn helper_mount(url: &str, report: &str) {
        use std::io::{Read, Write};
        let told = match mount(url, "") {
            Ok(place) => format!("at={place}"),
            Err(err) => {
                let err: String = err
                    .to_string()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                    .take(200)
                    .collect();
                format!("error={err}")
            }
        };
        let Some((host, path)) = report.strip_prefix("http://").and_then(|rest| rest.split_once('/')) else { return };
        let Ok(mut stream) = std::net::TcpStream::connect(host) else { return };
        let request = format!("GET /{path}?{told} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        if stream.write_all(request.as_bytes()).is_ok() {
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).ok();
        }
    }

    /// The helper of [`unmount_here`].
    #[cfg(windows)]
    pub fn helper_unmount(place: &str) {
        unmount(place);
    }

    /// A controller's offered folder, mounted on this device as a drive. Dropped, the drive is
    /// taken away.
    pub struct Guest {
        waiting: Waiting,
        state: Arc<Mutex<GuestState>>,
        asking: tokio::task::JoinHandle<()>,
        mounting: tokio::task::JoinHandle<()>,
    }

    impl Guest {
        /// Mounts the folder a controller offers. `peer`: the controller's ID, the drive's name
        /// when the offer names none. `send` carries a message to the controller and says whether
        /// it could. The controller is told where the drive is, or why there is none.
        pub fn mount(offer: DriveOffer, peer: &str, send: impl Fn(Message) -> bool + Send + Sync + 'static) -> Guest {
            static AT_EXIT: std::sync::Once = std::sync::Once::new();
            AT_EXIT.call_once(|| unsafe {
                hbb_common::libc::atexit(guests_at_exit);
            });
            let send: Arc<dyn Fn(Message) -> bool + Send + Sync> = Arc::new(send);
            let state: Arc<Mutex<GuestState>> = Default::default();
            let (remote, waiting, asking) = asking(send.clone());
            let name = drive_name(&offer.name, peer);
            let mounting = {
                let state = state.clone();
                RUNTIME.spawn(async move {
                    let files = Files { remote, root: "/".to_owned(), kept: Default::default() };
                    let mounted = mount_guest(files, name).await;
                    let mut told = DriveOffered::new();
                    match mounted {
                        Ok((place, served)) => {
                            let mut state = state.lock().unwrap();
                            if state.gone {
                                // The session ended while the drive was being mounted.
                                served.abort();
                                let place = place.clone();
                                std::thread::spawn(move || unmount_here(&place));
                            } else {
                                GUESTS.lock().unwrap().push(place.clone());
                                state.place = Some(place.clone());
                                state.served = Some(served);
                            }
                            told.place = place;
                        }
                        Err(err) => {
                            log::warn!("drive: an offered folder was not mounted: {err}");
                            told.error = err.to_string();
                        }
                    }
                    tell_offered(&send, told);
                })
            };
            Guest { waiting, state, asking, mounting }
        }

        /// What the controller answered to one of the drive's questions.
        pub fn told(&self, answer: DriveResponse) {
            if let (Some(tx), Some(told)) = (self.waiting.lock().unwrap().remove(&answer.id), answer.union) {
                tx.send(told).ok();
            }
        }
    }

    impl Drop for Guest {
        fn drop(&mut self) {
            let (place, served) = {
                let mut state = self.state.lock().unwrap();
                state.gone = true;
                (state.place.take(), state.served.take())
            };
            self.asking.abort();
            self.waiting.lock().unwrap().clear();
            if let Some(place) = place {
                GUESTS.lock().unwrap().retain(|kept| kept != &place);
                // The server answers until the system has let the drive go.
                std::thread::spawn(move || {
                    unmount_here(&place);
                    if let Some(served) = served {
                        served.abort();
                    }
                });
            } else if let Some(served) = served {
                served.abort();
            }
            let _ = &self.mounting;
        }
    }

    /// Serves a controller's folder on this device and mounts it. Answers where, and the server.
    async fn mount_guest(files: Files, name: String) -> ResultType<(String, tokio::task::JoinHandle<()>)> {
        let secret: String = (0..32).map(|_| format!("{:x}", hbb_common::rand::random::<u8>() & 15)).collect();
        let prefix = format!("/{secret}/{}", name.replace(' ', "-"));
        let report_at = format!("/{secret}-at");
        let (report_tx, report_rx) = std::sync::mpsc::channel();
        let (port, served) = serve(files, prefix.clone(), Some((report_at.clone(), report_tx))).await?;
        let url = format!("http://127.0.0.1:{port}{prefix}/");
        let report = format!("http://127.0.0.1:{port}{report_at}");
        let mounted = tokio::task::spawn_blocking(move || mount_here(&url, &name, Some((&report, &report_rx)))).await;
        match mounted {
            Ok(Ok(place)) => Ok((place, served)),
            Ok(Err(err)) => {
                served.abort();
                Err(err)
            }
            Err(err) => {
                served.abort();
                Err(err.into())
            }
        }
    }
}
#[cfg(not(target_os = "android"))]
pub use mounting::*;
#[cfg(target_os = "android")]
pub use files_app::Guest;

/// A device's files for an Android controller (SRM28). Android mounts no disk for an app: the
/// app's document provider shows each reached device as a place in the system's Files app, and
/// asks here for what it shows.
#[cfg(target_os = "android")]
pub mod files_app {
    use super::*;
    use serde_json::{json, Value};

    /// A place in the Files app: a device this controller reached (its session is `carried`),
    /// or a folder a controller offers to this device.
    struct Reached {
        files: Files,
        name: String,
        carried: Option<tokio::task::JoinHandle<()>>,
    }

    /// The Files app is told that the places changed. Only the service can be told from here;
    /// the interface tells it too after it reaches a device or lets one go.
    fn places_changed() {
        scrap::android::call_main_service_set_by_name("drive_roots_changed", None, None).ok();
    }

    lazy_static::lazy_static! {
        static ref REACHED: Mutex<HashMap<String, Reached>> = Default::default();
    }

    async fn open(id: String) -> ResultType<String> {
        let (conn, device) = connect(&id, "drive").await?;
        let (tx, rx) = mpsc::unbounded_channel();
        let ended = id.clone();
        let carried = tokio::spawn(async move {
            carry(conn, rx).await;
            // The session is over: the place goes with it.
            tokio::task::spawn_blocking(move || unmap(&ended));
        });
        let files = Files { remote: Remote { tx }, root: "/".to_owned(), kept: Default::default() };
        let name = drive_name(&device.hostname, &id);
        REACHED.lock().unwrap().insert(id, Reached { files, name: name.clone(), carried: Some(carried) });
        places_changed();
        Ok(name)
    }

    /// Reaches a device's files. Answers the name its place has. Not to be called from a thread
    /// of an async runtime.
    pub fn map(id: &str) -> ResultType<String> {
        if let Some(reached) = REACHED.lock().unwrap().get(id) {
            return Ok(reached.name.clone());
        }
        RUNTIME.block_on(open(id.to_owned()))
    }

    /// Lets a device's files go, and ends the session.
    pub fn unmap(id: &str) {
        let reached = REACHED.lock().unwrap().remove(id);
        if let Some(reached) = reached {
            if let Some(carried) = reached.carried {
                carried.abort();
            }
            places_changed();
        }
    }

    /// A controller's offered folder on this device: a place in the Files app for as long as
    /// the session. Dropped, the place is gone.
    pub struct Guest {
        waiting: Waiting,
        key: String,
        asking: tokio::task::JoinHandle<()>,
    }

    impl Guest {
        /// Shows the folder a controller offers. `peer`: the controller's ID. `send` carries a
        /// message to the controller and says whether it could.
        pub fn mount(offer: DriveOffer, peer: &str, send: impl Fn(Message) -> bool + Send + Sync + 'static) -> Guest {
            let send: Arc<dyn Fn(Message) -> bool + Send + Sync> = Arc::new(send);
            let (remote, waiting, asking) = asking(send.clone());
            let name = drive_name(&offer.name, peer);
            // Apart from the devices this phone reaches as a controller.
            let key = format!("from-{peer}");
            let files = Files { remote, root: "/".to_owned(), kept: Default::default() };
            REACHED.lock().unwrap().insert(key.clone(), Reached { files, name: name.clone(), carried: None });
            places_changed();
            tell_offered(&send, DriveOffered { place: name, ..Default::default() });
            Guest { waiting, key, asking }
        }

        /// What the controller answered to one of the place's questions.
        pub fn told(&self, answer: DriveResponse) {
            if let (Some(tx), Some(told)) = (self.waiting.lock().unwrap().remove(&answer.id), answer.union) {
                tx.send(told).ok();
            }
        }
    }

    impl Drop for Guest {
        fn drop(&mut self) {
            REACHED.lock().unwrap().remove(&self.key);
            self.asking.abort();
            self.waiting.lock().unwrap().clear();
            places_changed();
        }
    }

    /// The devices reached now, as JSON: `[{"id": …, "place": …, "name": …}]`.
    pub fn mapped() -> String {
        let reached: Vec<Value> = REACHED
            .lock()
            .unwrap()
            .iter()
            .map(|(id, reached)| json!({ "id": id, "place": reached.name, "name": reached.name }))
            .collect();
        Value::Array(reached).to_string()
    }

    fn files(id: &str) -> Result<Files, String> {
        REACHED.lock().unwrap().get(id).map(|reached| reached.files.clone()).ok_or_else(|| "gone".to_owned())
    }

    fn said(err: FsError) -> String {
        match err {
            FsError::NotFound => "not_found",
            FsError::Exists => "exists",
            FsError::Forbidden => "denied",
            _ => "failed",
        }
        .to_owned()
    }

    fn entry(name: &str, meta: &Meta) -> Value {
        json!({ "name": name, "dir": meta.dir, "size": meta.len, "modified": meta.modified })
    }

    fn name_of(path: &str) -> &str {
        path.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
    }

    async fn remove(files: &Files, path: &str) -> FsResult<()> {
        if !files.stat(path).await?.dir {
            return files.remote.done(Asked::RemoveFile(path.to_owned())).await;
        }
        // A folder goes with what is in it. No recursion in an async fn: folders are listed
        // as they are met and removed from the innermost.
        let mut folders = vec![path.to_owned()];
        let mut at = 0;
        while at < folders.len() {
            let folder = folders[at].clone();
            for (name, meta) in files.list(&folder).await? {
                let child = joined(&folder, &name);
                if meta.dir {
                    folders.push(child);
                } else {
                    files.remote.done(Asked::RemoveFile(child)).await?;
                }
            }
            at += 1;
        }
        for folder in folders.into_iter().rev() {
            files.remote.done(Asked::RemoveDir(folder)).await?;
        }
        Ok(())
    }

    async fn asked(request: &Value) -> Result<Value, String> {
        let text = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        if text("op") == "places" {
            let places: Vec<Value> = REACHED
                .lock()
                .unwrap()
                .iter()
                .map(|(id, reached)| json!({ "id": id, "name": reached.name }))
                .collect();
            return Ok(Value::Array(places));
        }
        let files = files(&text("id"))?;
        let path = text("path");
        if !path.starts_with('/') || path.split('/').any(|name| name == "..") {
            return Err("denied".to_owned());
        }
        let done = match text("op").as_str() {
            "stat" => {
                let meta = files.stat(&path).await.map_err(said)?;
                return Ok(entry(name_of(&path), &meta));
            }
            "list" => {
                let listed = files.list(&path).await.map_err(said)?;
                return Ok(Value::Array(listed.iter().map(|(name, meta)| entry(name, meta)).collect()));
            }
            "create" => {
                let create = DriveCreate { path, new_only: true, ..Default::default() };
                files.remote.done(Asked::Create(create)).await
            }
            "truncate" => {
                let create = DriveCreate { path, truncate: true, ..Default::default() };
                files.remote.done(Asked::Create(create)).await
            }
            "mkdir" => files.remote.done(Asked::CreateDir(path)).await,
            "remove" => remove(&files, &path).await,
            "rename" => {
                let to = text("to");
                if !to.starts_with('/') || to.split('/').any(|name| name == "..") {
                    return Err("denied".to_owned());
                }
                files.remote.done(Asked::Rename(DriveMove { from: path, to, ..Default::default() })).await
            }
            _ => return Err("bad_request".to_owned()),
        };
        files.changed();
        done.map(|_| Value::Bool(true)).map_err(said)
    }

    /// Answers the document provider: `{"op", "id", "path", …}` in, `{"value": …}` or
    /// `{"error": …}` out. It waits for the device.
    pub fn ask(request: &str) -> String {
        let answer = match serde_json::from_str::<Value>(request) {
            Ok(request) => RUNTIME.block_on(asked(&request)),
            Err(_) => Err("bad_request".to_owned()),
        };
        match answer {
            Ok(value) => json!({ "value": value }),
            Err(err) => json!({ "error": err }),
        }
        .to_string()
    }

    /// Reads a part of a file. Fewer bytes than asked for is the end of the file.
    pub fn read(id: &str, path: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let files = files(id)?;
        RUNTIME.block_on(async {
            let mut read = Vec::with_capacity(length);
            while read.len() < length {
                let part = DriveRead {
                    path: path.to_owned(),
                    offset: offset + read.len() as u64,
                    length: (length - read.len()).min(CHUNK) as u32,
                    ..Default::default()
                };
                match files.remote.ask(Asked::Read(part)).await.map_err(said)? {
                    Told::Data(data) if data.is_empty() => break,
                    Told::Data(data) => read.extend_from_slice(&data),
                    _ => return Err("failed".to_owned()),
                }
            }
            Ok(read)
        })
    }

    /// Writes a part of a file that is there.
    pub fn write(id: &str, path: &str, offset: u64, data: &[u8]) -> Result<(), String> {
        let files = files(id)?;
        RUNTIME.block_on(async {
            let mut at = offset;
            for part in data.chunks(CHUNK) {
                let write = DriveWrite { path: path.to_owned(), offset: at, data: part.to_vec().into(), ..Default::default() };
                files.remote.done(Asked::Write(write)).await.map_err(said)?;
                at += part.len() as u64;
            }
            files.changed();
            Ok(())
        })
    }
}

#[cfg(all(test, not(target_os = "android")))]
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
    /// The other direction, against a running device: `SR_LIVE_ID` its ID, `SR_LIVE_OFFER` a
    /// folder of this machine to offer, and `SR_LIVE_GRANT` or `SR_LIVE_PASSWORD` to be let in.
    /// Says where the device mounted it and keeps it offered for `SR_LIVE_KEEP` seconds.
    #[test]
    #[ignore]
    fn a_folder_is_offered_to_a_running_device() {
        let id = std::env::var("SR_LIVE_ID").expect("SR_LIVE_ID");
        let app = std::env::var("SR_LIVE_APP").expect("SR_LIVE_APP");
        assert_ne!(app, "SuperRemote", "the live controller must not be the installed one");
        *hbb_common::config::APP_NAME.write().unwrap() = app;
        if let Ok(grant) = std::env::var("SR_LIVE_GRANT") {
            crate::provider::set_grant(&id, grant);
        }
        let folder = std::env::var("SR_LIVE_OFFER").expect("SR_LIVE_OFFER");
        let read_only = std::env::var("SR_LIVE_READ_ONLY").is_ok();
        match offer(&id, &folder, read_only) {
            Ok(place) => println!("LIVE offered {folder}, on the device at {place}: {}", offers()),
            Err(err) => {
                println!("LIVE folder not offered: {err}");
                return;
            }
        }
        let keep = std::env::var("SR_LIVE_KEEP").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
        std::thread::sleep(Duration::from_secs(keep));
        withdraw(&id);
        std::thread::sleep(Duration::from_secs(3));
        println!("LIVE withdrawn: {}", offers());
    }
    /// Prepares a device for the live tests: gives the device whose settings are under this
    /// `HOME` the permanent password `SR_LIVE_PASSWORD`. Run it with the `HOME` the device runs
    /// with, never the person's own.
    #[test]
    #[ignore]
    fn a_live_device_is_given_its_password() {
        let home = std::env::var("HOME").unwrap_or_default();
        assert!(home.contains("sr-live"), "a HOME of the live device, not {home}");
        let password = std::env::var("SR_LIVE_PASSWORD").expect("SR_LIVE_PASSWORD");
        println!("LIVE password set: {}", hbb_common::config::Config::set_permanent_password(&password));
        println!("LIVE device id: {}", hbb_common::config::Config::get_id());
    }
    /// A device for the live tests, in this process and under a name of its own (`SR_LIVE_APP`),
    /// apart from the SuperRemote installed here. With `SR_LIVE_PASSWORD` it takes that
    /// permanent password. It runs until it is killed.
    #[test]
    #[ignore]
    fn a_live_device_runs() {
        let app = std::env::var("SR_LIVE_APP").expect("SR_LIVE_APP");
        assert_ne!(app, "SuperRemote", "the live device must not be the installed one");
        *hbb_common::config::APP_NAME.write().unwrap() = app;
        if let Ok(password) = std::env::var("SR_LIVE_PASSWORD") {
            println!("LIVE password set: {}", hbb_common::config::Config::set_permanent_password(&password));
        }
        println!("LIVE device id: {}", hbb_common::config::Config::get_id());
        crate::start_server(true, false);
    }
}
