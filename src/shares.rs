//! SuperRemote: the folders this computer shares through its sign-in provider (docs/DESIGN.md
//! §3.12, SRM41).
//!
//! The person at the computer picks a folder and names the share. The provider is told the name
//! and an id of this device's own, never the path; who reads the folder is decided there and is
//! never shown here. A share is served in one of two ways, as the provider says:
//!
//! * read from the computer: the provider's share reader connects with a `share_read` grant
//!   and is answered here, about that folder and nothing else;
//! * a copy kept on the provider: the task in [`sync`] sends what changed.
//!
//! Both go by one rule for what a share holds ([`Folder`]): inside the folder only, no hidden or
//! system file, nothing is ever changed.
//!
//! The process that answers connections keeps the shares and does all of this; the interface
//! asks it over IPC ([`asked`]).

mod sync;

use crate::server::drive;
use base::message_proto::{drive_request, drive_response, DriveRequest, DriveResponse};
use hbb_common::{
    bail,
    config::{self, Config},
    log, rand,
    tokio::{self, sync::Notify},
    ResultType,
};
use serde_derive::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        RwLock,
    },
    time::Duration,
};

const STATE_FILE: &str = "SuperRemote_shares.toml";
const POLL: Duration = Duration::from_secs(300);
const POLL_UNBOUND: Duration = Duration::from_secs(10);
const POLL_FAILED: Duration = Duration::from_secs(60);
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
const MAX_NAME: usize = 191;

/// What the reader is told when this device has no such share (any more).
pub const UNKNOWN: &str = "share_unknown";

/// One shared folder. The path stays on this device.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Share {
    /// This device's own name for the share, the `root` of a grant.
    pub local_id: String,
    /// The provider's.
    pub code: String,
    pub name: String,
    /// The folder, resolved when it was shared.
    pub path: String,
    /// The provider keeps a copy, which this device sends. Never shown to the person.
    #[serde(default)]
    pub sync: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    shares: Vec<Share>,
}

lazy_static::lazy_static! {
    static ref KEPT: RwLock<Kept> = RwLock::new(config::load_path(Config::path(STATE_FILE)));
    static ref ASK_NOW: Notify = Notify::new();
    static ref CHANGED: Notify = Notify::new();
}
/// Whether the provider takes shared folders of this device, as it last said.
static OFFERED: AtomicBool = AtomicBool::new(false);

fn all() -> Vec<Share> {
    KEPT.read().unwrap().shares.clone()
}

/// The share a grant names: both its code and this device's own id have to fit.
pub fn find(code: &str, local_id: &str) -> Option<Share> {
    let kept = KEPT.read().unwrap();
    kept.shares.iter().find(|s| s.code == code && s.local_id == local_id).cloned()
}

fn change(what: impl FnOnce(&mut Vec<Share>)) {
    let mut kept = KEPT.write().unwrap();
    let mut new = kept.clone();
    what(&mut new.shares);
    if new == *kept {
        return;
    }
    if let Err(err) = config::store_path(Config::path(STATE_FILE), new.clone()) {
        log::error!("shared folders not stored: {}", err);
    }
    *kept = new;
    CHANGED.notify_one();
}

// --- what a share holds ---

/// A shared folder, resolved.
pub struct Folder(PathBuf);

/// Names the share does not show: hidden and system files, and names that no path of the
/// provider can carry.
fn hidden_name(name: &str) -> bool {
    name.starts_with('.')
        || name.contains(|c: char| c == '\\' || c.is_control())
        || name.eq_ignore_ascii_case("thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}

#[cfg(windows)]
fn hidden_here(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    fs::symlink_metadata(path).map_or(false, |meta| meta.file_attributes() & HIDDEN_OR_SYSTEM != 0)
}

/// The flag of Finder, which hides the library of a person's own folder.
#[cfg(target_os = "macos")]
fn hidden_here(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x8000;
    fs::symlink_metadata(path).map_or(false, |meta| meta.st_flags() & UF_HIDDEN != 0)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn hidden_here(_path: &Path) -> bool {
    false
}

/// SuperRemote's own settings hold this device's keys and tokens: no share shows them, whatever
/// folder was picked.
fn our_own() -> Option<&'static Path> {
    lazy_static::lazy_static! {
        static ref OUR_OWN: Option<PathBuf> = fs::canonicalize(Config::path("")).ok();
    }
    OUR_OWN.as_deref()
}

impl Folder {
    /// The folder of a share. One that was moved away, or replaced by a link to elsewhere since
    /// it was shared, is not there.
    pub fn of(share: &Share) -> Result<Self, &'static str> {
        let root = PathBuf::from(&share.path);
        match fs::canonicalize(&root) {
            Ok(real) if real == root && real.is_dir() => Ok(Self(root)),
            _ => Err("not_found"),
        }
    }

    /// Whether anything on the way from the folder to `path` is hidden.
    fn hides(&self, path: &Path) -> bool {
        let Ok(below) = path.strip_prefix(&self.0) else {
            return true;
        };
        if our_own().map_or(false, |own| path.starts_with(own)) {
            return true;
        }
        let mut at = self.0.clone();
        for part in below.components() {
            at.push(part);
            if part.as_os_str().to_str().map_or(true, hidden_name) || hidden_here(&at) {
                return true;
            }
        }
        false
    }

    /// Whether the share holds what is at `path`, a place below the folder: neither it nor what a
    /// link there leads to is hidden or outside.
    fn holds(&self, path: &Path) -> bool {
        !self.hides(path) && fs::canonicalize(path).map_or(false, |real| !self.hides(&real))
    }

    fn at(&self, path: &str) -> PathBuf {
        let mut at = self.0.clone();
        at.extend(path.split('/').filter(|name| !name.is_empty()));
        at
    }

    /// Answers one request of the share reader. It may wait on the disk.
    pub fn told(&self, request: &DriveRequest) -> DriveResponse {
        use drive_request::Union as Asked;
        let path = match &request.union {
            Some(Asked::Stat(path)) | Some(Asked::List(path)) => path,
            Some(Asked::Read(read)) => &read.path,
            Some(_) => return drive::told_error(request.id, "read_only"),
            None => return drive::told_error(request.id, "bad_request"),
        };
        let plain = |name: &str| name != "." && name != ".." && !name.contains(['\\', '\0']) && !(cfg!(windows) && name.contains(':'));
        if !path.starts_with('/') || !path.split('/').all(plain) {
            return drive::told_error(request.id, "bad_path");
        }
        let at = self.at(path);
        if !self.holds(&at) {
            return drive::told_error(request.id, "not_found");
        }
        let mut answer = drive::told(request, true, Some(&self.0));
        if let Some(drive_response::Union::Entries(found)) = answer.union.as_mut() {
            found.entries.retain(|entry| self.holds(&at.join(&entry.name)));
        }
        answer
    }
}

/// Answers one request about the share a connection was let in for. The share is looked up each
/// time: one that was stopped is gone at once.
pub fn told(code: &str, local_id: &str, request: &DriveRequest) -> DriveResponse {
    let Some(share) = find(code, local_id) else {
        return drive::told_error(request.id, UNKNOWN);
    };
    match Folder::of(&share) {
        Ok(folder) => folder.told(request),
        Err(err) => drive::told_error(request.id, err),
    }
}

// --- the provider ---

async fn client(url: &str) -> ResultType<reqwest::Client> {
    use crate::hbbs_http::http_client;
    if url.starts_with("https://") {
        http_client::create_http_client_async_with_url_strict(url).await
    } else {
        // A provider on a test host.
        Ok(http_client::create_http_client_async(hbb_common::tls::TlsType::Plain, false))
    }
}

struct Provider {
    http: reqwest::Client,
    shares: String,
    token: String,
}

impl Provider {
    /// `None`: this device belongs to no owner, and so shares nothing.
    async fn of_this_device() -> ResultType<Option<Self>> {
        let state = crate::provider::state();
        if !state.bound || state.device_token.is_empty() {
            return Ok(None);
        }
        let shares = format!("{}/api/v1/remote-devices/device/shares", crate::provider::api());
        Ok(Some(Self { http: client(&shares).await?, shares, token: state.device_token }))
    }

    fn request(&self, method: reqwest::Method, below: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{}", self.shares, below))
            .header("X-Device-Token", &self.token)
            .header("Accept", "application/json")
    }
}

/// The status and the JSON of an answer; `null` for one that is no JSON.
async fn answer(request: reqwest::RequestBuilder, within: Duration) -> ResultType<(u16, serde_json::Value)> {
    let response = request.timeout(within).send().await?;
    let status = response.status().as_u16();
    let body = response.bytes().await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
}

/// The shares after the provider said which of them it still has, and how each is served.
fn as_told(shares: &mut Vec<Share>, told: &[serde_json::Value]) {
    shares.retain_mut(|share| {
        let Some(t) = told.iter().find(|t| t["code"] == share.code.as_str()) else {
            return false;
        };
        share.sync = t["sync"].as_bool().unwrap_or(false);
        if let Some(name) = t["name"].as_str() {
            share.name = name.to_owned();
        }
        true
    });
}

async fn ask_provider() -> ResultType<bool> {
    let Some(provider) = Provider::of_this_device().await? else {
        // Unbound by its owner: the shares ended with that.
        OFFERED.store(false, Ordering::SeqCst);
        change(Vec::clear);
        return Ok(false);
    };
    // A share made while the provider answers is not in its answer yet.
    let _one_at_a_time = CHANGING.lock().await;
    let (status, told) = answer(provider.request(reqwest::Method::GET, ""), ANSWER_WITHIN).await?;
    let (200, Some(shares)) = (status, told["shares"].as_array()) else {
        // An older provider, or one that cannot say now: what there is stays.
        if status == 404 {
            OFFERED.store(false, Ordering::SeqCst);
        }
        bail!("the provider answered {}", status);
    };
    OFFERED.store(told["offered"].as_bool().unwrap_or(false), Ordering::SeqCst);
    change(|kept| as_told(kept, shares));
    Ok(true)
}

lazy_static::lazy_static! {
    static ref CHANGING: tokio::sync::Mutex<()> = Default::default();
}

/// Runs for as long as the device service does.
pub async fn run() {
    tokio::spawn(sync::run());
    loop {
        let wait = match ask_provider().await {
            Ok(true) => POLL,
            Ok(false) => POLL_UNBOUND,
            Err(err) => {
                log::debug!("shared folders not asked for: {}", err);
                POLL_FAILED
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = ASK_NOW.notified() => {}
        }
    }
}

// --- the interface ---

/// Whether the person at the computer may share this folder: it is one, and the person can list
/// and read it. Asked in the interface, which runs as the person; the service of Windows and
/// Linux could read more. The folder resolved, or why not.
pub fn shareable(folder: &str) -> Result<String, String> {
    let root = fs::canonicalize(folder).map_err(|_| "share-folder-unreadable-tip".to_owned())?;
    let readable = root.is_dir()
        && fs::read_dir(&root).map_or(false, |mut items| {
            // The first plain file says whether files here open.
            items
                .by_ref()
                .take(1000)
                .flatten()
                .find(|item| item.file_type().map_or(false, |kind| kind.is_file()))
                .map_or(true, |item| fs::File::open(item.path()).is_ok())
        });
    match root.to_str() {
        Some(path) if readable => Ok(path.to_owned()),
        _ => Err("share-folder-unreadable-tip".to_owned()),
    }
}

fn new_local_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

async fn share(name: &str, path: &str) -> Result<(), String> {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if name.is_empty() {
        return Err("share-name-needed-tip".to_owned());
    }
    let new = Share { local_id: new_local_id(), name, path: path.to_owned(), ..Default::default() };
    Folder::of(&new).map_err(|_| "share-folder-unreadable-tip".to_owned())?;
    let _one_at_a_time = CHANGING.lock().await;
    if all().iter().any(|s| s.path == new.path) {
        return Err("share-already-tip".to_owned());
    }
    let failed = |err: hbb_common::anyhow::Error| {
        log::warn!("folder not shared: {}", err);
        "share-provider-failed-tip".to_owned()
    };
    let Some(provider) = Provider::of_this_device().await.map_err(failed)? else {
        return Err("share-not-offered-tip".to_owned());
    };
    let body = serde_json::json!({ "local_id": new.local_id, "name": new.name });
    let request = provider.request(reqwest::Method::POST, "").json(&body);
    let (status, told) = answer(request, ANSWER_WITHIN).await.map_err(failed)?;
    let code = told["share"]["code"].as_str().unwrap_or_default().to_owned();
    if status == 403 {
        OFFERED.store(false, Ordering::SeqCst);
        return Err("share-not-offered-tip".to_owned());
    }
    if status != 200 || code.is_empty() {
        log::warn!("folder not shared: the provider answered {} {}", status, told["error"]);
        return Err("share-provider-failed-tip".to_owned());
    }
    let sync = told["share"]["sync"].as_bool().unwrap_or(false);
    change(|kept| kept.push(Share { code, sync, ..new }));
    Ok(())
}

async fn stop(code: &str) -> Result<(), String> {
    let _one_at_a_time = CHANGING.lock().await;
    let failed = |err: hbb_common::anyhow::Error| {
        log::warn!("share not stopped: {}", err);
        "share-provider-failed-tip".to_owned()
    };
    if let Some(provider) = Provider::of_this_device().await.map_err(failed)? {
        // Only a code of our own goes into an address.
        if !all().iter().any(|s| s.code == code) {
            return Ok(());
        }
        let request = provider.request(reqwest::Method::DELETE, &format!("/{code}"));
        let (status, told) = answer(request, ANSWER_WITHIN).await.map_err(failed)?;
        // Not there any more is stopped too.
        if status != 200 && status != 404 {
            log::warn!("share not stopped: the provider answered {} {}", status, told["error"]);
            return Err("share-provider-failed-tip".to_owned());
        }
    }
    change(|kept| kept.retain(|s| s.code != code));
    Ok(())
}

/// Answers the interface: `{"do": "list" | "share" | "stop", "name", "path", "code"}` →
/// `{"offered", "shares": [{"code", "name", "path"}], "error"?}`. Nothing here says how a share is
/// served or who reads it.
pub async fn asked(request: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(request).unwrap_or_default();
    let text = |k: &str| v[k].as_str().unwrap_or_default();
    let done = match text("do") {
        "share" => share(text("name"), text("path")).await,
        "stop" => stop(text("code")).await,
        _ => Ok(()),
    };
    if done.is_err() {
        ASK_NOW.notify_one();
    }
    let shares: Vec<_> = all()
        .iter()
        .map(|s| {
            // Windows writes a resolved path with a prefix nobody types.
            let path = s.path.strip_prefix(r"\\?\").unwrap_or(&s.path);
            serde_json::json!({ "code": s.code, "name": s.name, "path": path })
        })
        .collect();
    let mut answer = serde_json::json!({ "offered": OFFERED.load(Ordering::SeqCst), "shares": shares });
    if let Err(err) = done {
        answer["error"] = err.into();
    }
    answer.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base::message_proto::{DriveCreate, DriveRead};

    /// A folder of its own for one test, removed with it.
    pub(super) struct Dir(pub PathBuf);

    impl Dir {
        pub fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("sr-shares-{}", new_local_id()));
            fs::create_dir_all(dir.join("shared/below")).unwrap();
            Self(fs::canonicalize(dir).unwrap())
        }

        pub fn put(&self, path: &str, data: &str) {
            fs::write(self.0.join(path), data).unwrap();
        }

        pub fn share(&self) -> Share {
            Share {
                local_id: "r1".to_owned(),
                code: "rfs_a".to_owned(),
                name: "Plans".to_owned(),
                path: self.0.join("shared").to_str().unwrap().to_owned(),
                sync: true,
            }
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn ask(folder: &Folder, asked: drive_request::Union) -> drive_response::Union {
        folder.told(&DriveRequest { id: 3, union: Some(asked), ..Default::default() }).union.unwrap()
    }

    fn names(folder: &Folder, path: &str) -> Vec<String> {
        match ask(folder, drive_request::Union::List(path.to_owned())) {
            drive_response::Union::Entries(found) => {
                let mut names: Vec<_> = found.entries.iter().map(|e| e.name.clone()).collect();
                names.sort();
                names
            }
            other => panic!("{other:?}"),
        }
    }

    fn read(folder: &Folder, path: &str) -> Result<Vec<u8>, String> {
        let asked = DriveRead { path: path.to_owned(), offset: 0, length: 100, ..Default::default() };
        match ask(folder, drive_request::Union::Read(asked)) {
            drive_response::Union::Data(data) => Ok(data.to_vec()),
            drive_response::Union::Error(err) => Err(err),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_share_shows_its_folder_and_nothing_hidden() {
        let dir = Dir::new();
        dir.put("shared/plan.txt", "plan");
        dir.put("shared/.env", "secret");
        dir.put("shared/Thumbs.db", "x");
        dir.put("shared/below/a.txt", "a");
        let folder = Folder::of(&dir.share()).unwrap();
        assert_eq!(names(&folder, "/"), ["below", "plan.txt"]);
        assert_eq!(read(&folder, "/below/a.txt"), Ok(b"a".to_vec()));
        for path in ["/.env", "/Thumbs.db", "/none"] {
            assert_eq!(read(&folder, path), Err("not_found".to_owned()), "{path}");
        }
        for path in ["/../outside", "/below/../plan.txt", "plan.txt", "/a\\b"] {
            assert_eq!(read(&folder, path), Err("bad_path".to_owned()), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_shows_only_what_the_share_holds() {
        use std::os::unix::fs::symlink;
        let dir = Dir::new();
        dir.put("outside.txt", "out");
        dir.put("shared/.env", "secret");
        dir.put("shared/plan.txt", "plan");
        symlink(dir.0.join("outside.txt"), dir.0.join("shared/out")).unwrap();
        symlink(dir.0.join("shared/.env"), dir.0.join("shared/env")).unwrap();
        symlink(dir.0.join("shared/plan.txt"), dir.0.join("shared/same")).unwrap();
        let folder = Folder::of(&dir.share()).unwrap();
        assert_eq!(names(&folder, "/"), ["below", "plan.txt", "same"]);
        assert_eq!(read(&folder, "/same"), Ok(b"plan".to_vec()));
        for path in ["/out", "/env"] {
            assert_eq!(read(&folder, path), Err("not_found".to_owned()), "{path}");
        }
        // The folder itself replaced by a link.
        fs::rename(dir.0.join("shared"), dir.0.join("moved")).unwrap();
        symlink(dir.0.join("moved"), dir.0.join("shared")).unwrap();
        assert!(Folder::of(&dir.share()).is_err());
    }

    #[test]
    fn a_share_is_never_written_to() {
        let dir = Dir::new();
        dir.put("shared/plan.txt", "plan");
        let folder = Folder::of(&dir.share()).unwrap();
        let create = DriveCreate { path: "/new".to_owned(), ..Default::default() };
        for asked in [
            drive_request::Union::Create(create),
            drive_request::Union::CreateDir("/new".to_owned()),
            drive_request::Union::RemoveFile("/plan.txt".to_owned()),
        ] {
            assert_eq!(ask(&folder, asked), drive_response::Union::Error("read_only".to_owned()));
        }
        assert!(dir.0.join("shared/plan.txt").exists() && !dir.0.join("shared/new").exists());
    }

    #[test]
    fn the_provider_says_which_shares_there_are_and_how_they_are_served() {
        let share = |code: &str| Share { code: code.to_owned(), name: "old".to_owned(), ..Default::default() };
        let mut shares = vec![share("rfs_a"), share("rfs_b")];
        // One this device does not know has no folder here.
        let told = serde_json::json!([{ "code": "rfs_a", "name": "new", "sync": true }, { "code": "rfs_c" }]);
        as_told(&mut shares, told.as_array().unwrap());
        assert_eq!(shares.len(), 1);
        assert_eq!((shares[0].code.as_str(), shares[0].name.as_str(), shares[0].sync), ("rfs_a", "new", true));
    }

    #[test]
    fn only_a_readable_folder_can_be_shared() {
        let dir = Dir::new();
        dir.put("shared/plan.txt", "plan");
        let shared = dir.share().path;
        assert_eq!(shareable(&shared), Ok(shared.clone()));
        for path in [format!("{shared}/plan.txt"), format!("{shared}/none"), String::new()] {
            assert!(shareable(&path).is_err(), "{path}");
        }
    }
}
