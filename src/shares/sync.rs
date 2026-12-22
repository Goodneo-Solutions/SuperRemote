//! The copies the provider keeps of the shares it says are to be copied (docs/DESIGN.md §3.12).
//!
//! What a folder holds is listed after a change in it and every hour, by path, size, time and
//! SHA-256; the provider answers which contents it still needs, and those are sent. One share
//! at a time and at a rate that leaves the computer usable. A file is hashed again only when its
//! size or time changed.

use super::{answer, Folder, Provider, Share, CHANGED};
use hbb_common::{
    anyhow::anyhow,
    bail,
    bytes::Bytes,
    config::Config,
    log,
    sha2::{Digest, Sha256},
    tokio::{
        self,
        sync::Notify,
        time::{sleep_until, Instant},
    },
    ResultType,
};
use notify::Watcher as _;
use serde_derive::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

const EVERY: Duration = Duration::from_secs(3600);
/// After a failure, for example without a network.
const AGAIN: Duration = Duration::from_secs(300);
/// Changes come in bunches: this long after the first of them the folder is looked at, and not
/// again before it rested for a while.
const QUIET: Duration = Duration::from_secs(5);
const REST: Duration = Duration::from_secs(30);
/// What the provider takes in one listing.
const MAX_FILES: usize = 200_000;
const MAX_PATH: usize = 1024;
/// So many files refused one after the other: the rest waits as well.
const MAX_REFUSED: usize = 5;
const BYTES_PER_SECOND: u64 = 8 * 1024 * 1024;
/// The provider takes 600 uploads a minute.
const BETWEEN_UPLOADS: Duration = Duration::from_millis(110);
const LISTING_WITHIN: Duration = Duration::from_secs(300);
const UPLOAD_WITHIN: Duration = Duration::from_secs(600);
const DEFAULT_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const DEFAULT_PART_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;

/// A file of a share as it was last looked at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Seen {
    size: u64,
    /// Nanoseconds: two changes within a second are two.
    modified: u64,
    /// `None`: not read, because it is over the limit or could not be.
    sha256: Option<String>,
}

type Index = BTreeMap<String, Seen>;

fn index_file(share: &Share) -> PathBuf {
    Config::path(format!("SuperRemote_share_{}.json", share.local_id))
}

fn load_index(file: &Path) -> Index {
    fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn store_index(file: &Path, index: &Index) -> ResultType<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let to = io::BufWriter::new(options.open(file)?);
    Ok(serde_json::to_writer(to, index)?)
}

/// Removes what was kept of shares there are no more.
fn forget_others(shares: &[Share]) {
    for item in fs::read_dir(Config::path("")).into_iter().flatten().flatten() {
        let name = item.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|n| n.strip_prefix("SuperRemote_share_"))
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        if !shares.iter().any(|s| s.sync && s.local_id == id) {
            fs::remove_file(item.path()).ok();
        }
    }
}

fn hash(file: &Path) -> io::Result<String> {
    let mut file = fs::File::open(file)?;
    let mut hasher = Sha256::new();
    let mut part = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut part)?;
        if n == 0 {
            break;
        }
        hasher.update(&part[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Everything the share holds. A folder that cannot be read whole gives no listing at all: the
/// provider would take what is missing from it as deleted.
fn scan(folder: &Folder, before: &Index, file_bytes: u64) -> ResultType<Index> {
    let mut found = Index::new();
    let mut entered = 0;
    // Each folder with the real places on the way to it, so that a link back up ends there.
    let mut folders = vec![(folder.0.clone(), String::new(), vec![folder.0.clone()])];
    while let Some((at, below, above)) = folders.pop() {
        entered += 1;
        if entered > MAX_FILES {
            bail!("the share holds more than {} folders", MAX_FILES);
        }
        let items = match fs::read_dir(&at) {
            Ok(items) => items,
            // One folder the service may not enter is as if it were not there.
            Err(err) if !below.is_empty() && err.kind() == io::ErrorKind::PermissionDenied => continue,
            Err(err) => return Err(anyhow!("a folder of the share cannot be read: {}", err)),
        };
        for item in items {
            let item = item?;
            let Some(name) = item.file_name().to_str().map(str::to_owned) else { continue };
            let path = if below.is_empty() { name } else { format!("{below}/{name}") };
            let place = item.path();
            if path.len() > MAX_PATH || !folder.holds(&place) {
                continue;
            }
            let Ok(meta) = fs::metadata(&place) else { continue };
            if meta.is_dir() {
                let Ok(real) = fs::canonicalize(&place) else { continue };
                if !above.contains(&real) {
                    let mut above = above.clone();
                    above.push(real);
                    folders.push((place, path, above));
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            if found.len() >= MAX_FILES {
                bail!("the share holds more than {} files", MAX_FILES);
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos() as u64);
            let size = meta.len();
            let known = before
                .get(&path)
                .filter(|seen| seen.size == size && seen.modified == modified)
                .and_then(|seen| seen.sha256.clone());
            let sha256 = known.or_else(|| if size > file_bytes { None } else { hash(&place).ok() });
            found.insert(path, Seen { size, modified, sha256 });
        }
    }
    Ok(found)
}

fn listing(index: &Index) -> serde_json::Value {
    let files: Vec<_> = index
        .iter()
        .map(|(path, seen)| {
            serde_json::json!({
                "path": path,
                "size": seen.size,
                "modified": seen.modified / 1_000_000_000,
                "sha256": seen.sha256,
            })
        })
        .collect();
    serde_json::json!({ "files": files })
}

fn still_copied(share: &Share) -> bool {
    super::find(&share.code, &share.local_id).map_or(false, |s| s.sync)
}

/// The limits and part size the provider last told, and the pace of the uploads.
struct Uploader {
    file_bytes: u64,
    next_upload: Instant,
}

/// The next part of a file that has `received` bytes at the provider: its first and last byte.
fn part_of(size: u64, received: u64, part_bytes: u64) -> Option<(u64, u64)> {
    (received < size).then(|| (received, size.min(received + part_bytes) - 1))
}

fn read_part(file: &Path, from: u64, length: u64) -> io::Result<Vec<u8>> {
    let mut file = fs::File::open(file)?;
    file.seek(SeekFrom::Start(from))?;
    let mut data = Vec::with_capacity(length as usize);
    file.take(length).read_to_end(&mut data)?;
    if data.len() as u64 != length {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file became shorter"));
    }
    Ok(data)
}

impl Uploader {
    /// Lists the share and sends what the provider needs. Unless `whatever`, only if the share
    /// is not as it was at the last look.
    async fn send(&mut self, provider: &Provider, share: &Share, whatever: bool) -> ResultType<()> {
        let folder = Folder::of(share).map_err(|_| anyhow!("the folder is not there"))?;
        let (file, file_bytes) = (index_file(share), self.file_bytes);
        let index = tokio::task::spawn_blocking(move || {
            let before = load_index(&file);
            let index = scan(&folder, &before, file_bytes)?;
            if index == before {
                return Ok(whatever.then_some(index));
            }
            store_index(&file, &index)?;
            Ok::<_, hbb_common::anyhow::Error>(Some(index))
        })
        .await??;
        let Some(index) = index else {
            return Ok(());
        };
        // Reading a large folder takes its time: the share may have been stopped meanwhile.
        if !still_copied(share) {
            return Ok(());
        }
        let request = provider
            .request(reqwest::Method::PUT, &format!("/{}/listing", share.code))
            .json(&listing(&index));
        let (status, told) = answer(request, LISTING_WITHIN).await?;
        if status != 200 {
            bail!("the listing was answered {} {}", status, told["error"]);
        }
        if let Some(bytes) = told["limits"]["file_bytes"].as_u64() {
            self.file_bytes = bytes;
        }
        let part_bytes = told["part_bytes"]
            .as_u64()
            .filter(|bytes| (1..=MAX_PART_BYTES).contains(bytes))
            .unwrap_or(DEFAULT_PART_BYTES);
        let places: HashMap<&str, &str> = index
            .iter()
            .filter_map(|(path, seen)| seen.sha256.as_deref().map(|sha| (sha, path.as_str())))
            .collect();
        let needed = told["needed"].as_array().cloned().unwrap_or_default();
        let (mut unsent, mut refused) = (0, 0);
        for need in &needed {
            let (Some(sha), Some(size)) = (need["sha256"].as_str(), need["size"].as_u64()) else {
                continue;
            };
            let Some(path) = places.get(sha) else { continue };
            // Stopped, or no longer to be copied, while the others were sent.
            if !still_copied(share) {
                return Ok(());
            }
            let place = Path::new(&share.path).join(path);
            match self.upload(provider, share, sha, size, &place, part_bytes).await {
                Ok(()) => refused = 0,
                Err(err) => {
                    log::debug!("a file of share {} not sent: {}", share.code, err);
                    (unsent, refused) = (unsent + 1, refused + 1);
                    if refused >= MAX_REFUSED {
                        return Err(err);
                    }
                }
            }
        }
        if unsent > 0 {
            bail!("{} of {} files not sent", unsent, needed.len());
        }
        Ok(())
    }

    async fn upload(
        &mut self,
        provider: &Provider,
        share: &Share,
        sha: &str,
        size: u64,
        place: &Path,
        part_bytes: u64,
    ) -> ResultType<()> {
        // The hash is looked at when the file is listed. One that changed since is refused by the
        // provider, and listed again.
        let mut received = 0;
        let mut told_otherwise = 0;
        loop {
            let whole = size <= part_bytes;
            let (from, to) = match part_of(size, received, part_bytes) {
                Some(part) => part,
                None if size == 0 => (0, 0),
                None => return Ok(()),
            };
            let length = if size == 0 { 0 } else { to - from + 1 };
            let file = place.to_owned();
            // The share's rule again: a folder may have become a link meanwhile.
            let folder = Folder::of(share).map_err(|_| anyhow!("the folder is not there"))?;
            let data = tokio::task::spawn_blocking(move || {
                if !folder.holds(&file) {
                    return Err(io::ErrorKind::NotFound.into());
                }
                read_part(&file, from, length)
            })
            .await??;

            sleep_until(self.next_upload).await;
            let started = Instant::now();
            let mut request = provider
                .request(reqwest::Method::PUT, &format!("/{}/blobs/{}", share.code, sha))
                .header("Content-Type", "application/octet-stream")
                .header("Content-Length", length)
                .body(Bytes::from(data));
            if !whole {
                request = request.header("Content-Range", format!("bytes {from}-{to}/{size}"));
            }
            let sent = answer(request, UPLOAD_WITHIN).await;
            let pace = Duration::from_millis(length * 1000 / BYTES_PER_SECOND).max(BETWEEN_UPLOADS);
            self.next_upload = started + pace;
            let (status, told) = sent?;
            match (status, told["error"].as_str()) {
                (200, _) if told["stored"] == true => return Ok(()),
                (200, _) if !whole => received = told["received"].as_u64().unwrap_or(to + 1),
                // The provider has part of it from before, or from a try whose answer was lost.
                (409, Some("out_of_order")) if told_otherwise < 3 => {
                    told_otherwise += 1;
                    received = told["received"].as_u64().unwrap_or(0);
                }
                // Another path has the same content, or the share changed since it was listed.
                (409, Some("not_needed")) => return Ok(()),
                (429, _) if told_otherwise < 3 => {
                    told_otherwise += 1;
                    self.next_upload = Instant::now() + Duration::from_secs(60);
                }
                (_, error) => bail!("the provider answered {} {}", status, error.unwrap_or_default()),
            }
        }
    }
}

/// The folders watched. Where the system watches no folder (a network drive, too many folders),
/// the hourly listing finds the changes.
struct Watched {
    watcher: Option<notify::RecommendedWatcher>,
    folders: Folders,
}

/// The codes and folders watched.
type Folders = Arc<Mutex<HashMap<String, PathBuf>>>;

lazy_static::lazy_static! {
    /// The shares something changed in since they were last looked at.
    static ref TOUCHED: Mutex<HashSet<String>> = Default::default();
    static ref TOUCH: Notify = Notify::new();
}

fn touched(folders: &Folders, event: notify::Event) {
    if event.kind.is_access() {
        return;
    }
    let folders = folders.lock().unwrap();
    for (code, folder) in folders.iter() {
        if event.need_rescan() || event.paths.iter().any(|path| path.starts_with(folder)) {
            TOUCHED.lock().unwrap().insert(code.clone());
            TOUCH.notify_one();
        }
    }
}

impl Watched {
    fn new() -> Self {
        let folders = Folders::default();
        let told = folders.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event {
                touched(&told, event);
            }
        });
        if let Err(err) = &watcher {
            log::warn!("shared folders are not watched: {}", err);
        }
        Self { watcher: watcher.ok(), folders }
    }

    /// Walks every folder on Linux, so it runs where waiting is allowed. The lock is not held
    /// meanwhile: the watcher's own thread takes it.
    fn set(&mut self, shares: &[Share]) {
        let Some(watcher) = self.watcher.as_mut() else { return };
        let before = self.folders.lock().unwrap().clone();
        for (code, folder) in &before {
            if !shares.iter().any(|s| s.code == *code) {
                watcher.unwatch(folder).ok();
                self.folders.lock().unwrap().remove(code);
            }
        }
        for share in shares.iter().filter(|s| !before.contains_key(&s.code)) {
            let folder = PathBuf::from(&share.path);
            match watcher.watch(&folder, notify::RecursiveMode::Recursive) {
                Ok(()) => {
                    self.folders.lock().unwrap().insert(share.code.clone(), folder);
                }
                Err(err) => log::info!("share {} is not watched: {}", share.code, err),
            }
        }
    }
}

/// When a share is looked at next.
struct Due {
    /// Listed then, changed or not.
    listed: Instant,
    /// Listed then if something changed.
    looked_at: Option<Instant>,
    done: Option<Instant>,
}

impl Due {
    fn next(&self) -> Instant {
        self.looked_at.map_or(self.listed, |at| at.min(self.listed))
    }

    fn touched(&mut self) {
        let quiet = Instant::now() + QUIET;
        let rested = self.done.map_or(quiet, |done| done + REST);
        self.looked_at.get_or_insert(quiet.max(rested));
    }
}

/// Runs for as long as the device service does.
pub(super) async fn run() {
    let mut watched = Some(Watched::new());
    let mut sender = Uploader { file_bytes: DEFAULT_FILE_BYTES, next_upload: Instant::now() };
    let mut due: HashMap<String, Due> = HashMap::new();
    loop {
        let shares: Vec<Share> = super::all().into_iter().filter(|s| s.sync).collect();
        let (kept, taken) = (shares.clone(), watched.take());
        let set = tokio::task::spawn_blocking(move || {
            forget_others(&kept);
            let mut watched = taken.unwrap_or_else(Watched::new);
            watched.set(&kept);
            watched
        });
        watched = set.await.ok();
        due.retain(|code, _| shares.iter().any(|s| s.code == *code));
        for share in &shares {
            due.entry(share.code.clone())
                .or_insert_with(|| Due { listed: Instant::now(), looked_at: None, done: None });
        }
        loop {
            let next = due.values().map(Due::next).min().unwrap_or_else(|| Instant::now() + EVERY);
            tokio::select! {
                _ = CHANGED.notified() => break,
                _ = TOUCH.notified() => {
                    for code in TOUCHED.lock().unwrap().drain() {
                        if let Some(due) = due.get_mut(&code) {
                            due.touched();
                        }
                    }
                }
                _ = sleep_until(next) => {
                    let now = Instant::now();
                    let Some(share) = shares.iter().find(|s| due.get(&s.code).map_or(false, |d| d.next() <= now)) else {
                        continue;
                    };
                    let Some(due) = due.get_mut(&share.code) else { continue };
                    let whatever = due.listed <= now;
                    due.looked_at = None;
                    let sent = match Provider::of_this_device().await {
                        Ok(Some(provider)) => sender.send(&provider, share, whatever).await,
                        Ok(None) => Ok(()),
                        Err(err) => Err(err),
                    };
                    due.done = Some(Instant::now());
                    match sent {
                        Ok(()) if !whatever => {}
                        Ok(()) => due.listed = Instant::now() + EVERY,
                        Err(err) => {
                            log::info!("share {} not copied: {}", share.code, err);
                            due.listed = Instant::now() + AGAIN;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Dir;
    use super::*;

    const LIMIT: u64 = 8;

    fn scanned(dir: &Dir, before: &Index) -> Index {
        scan(&Folder::of(&dir.share()).unwrap(), before, LIMIT).unwrap()
    }

    #[test]
    fn a_listing_names_what_the_share_holds() {
        let dir = Dir::new();
        dir.put("shared/a.txt", "abc");
        dir.put("shared/below/big", "123456789");
        dir.put("shared/.hidden", "x");
        let index = scanned(&dir, &Index::new());
        assert_eq!(index.keys().collect::<Vec<_>>(), ["a.txt", "below/big"]);
        let told = listing(&index);
        assert_eq!(told["files"][0]["path"], "a.txt");
        assert_eq!(told["files"][0]["size"], 3);
        assert_eq!(told["files"][0]["sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(told["files"][0]["modified"].as_u64().unwrap() > 1_700_000_000);
        // Over the limit: named, not hashed.
        assert_eq!(told["files"][1]["sha256"], serde_json::Value::Null);
    }

    #[test]
    fn an_unchanged_file_is_not_read_again() {
        let dir = Dir::new();
        dir.put("shared/a.txt", "abc");
        let mut before = scanned(&dir, &Index::new());
        before.get_mut("a.txt").unwrap().sha256 = Some("kept".to_owned());
        assert_eq!(scanned(&dir, &before), before);
        dir.put("shared/a.txt", "abcd");
        assert_ne!(scanned(&dir, &before)["a.txt"].sha256.as_deref(), Some("kept"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_back_up_ends() {
        let dir = Dir::new();
        dir.put("shared/below/a", "a");
        std::os::unix::fs::symlink(dir.0.join("shared"), dir.0.join("shared/below/up")).unwrap();
        assert_eq!(scanned(&dir, &Index::new()).len(), 1);
    }

    #[test]
    fn the_index_is_kept_between_runs() {
        let dir = Dir::new();
        dir.put("shared/a.txt", "abc");
        let index = scanned(&dir, &Index::new());
        let file = dir.0.join("index.json");
        store_index(&file, &index).unwrap();
        assert_eq!(load_index(&file), index);
        std::fs::write(&file, "broken").unwrap();
        assert_eq!(load_index(&file), Index::new());
    }

    #[test]
    fn a_file_goes_in_parts_of_one_size_and_a_last_one() {
        assert_eq!(part_of(10, 0, 4), Some((0, 3)));
        assert_eq!(part_of(10, 4, 4), Some((4, 7)));
        assert_eq!(part_of(10, 8, 4), Some((8, 9)));
        assert_eq!(part_of(10, 10, 4), None);
        assert_eq!(part_of(4, 0, 4), Some((0, 3)));
    }

    #[test]
    fn a_part_of_a_file_that_became_shorter_is_not_sent() {
        let dir = Dir::new();
        dir.put("shared/a", "abcdef");
        let file = dir.0.join("shared/a");
        assert_eq!(read_part(&file, 2, 3).unwrap(), b"cde");
        assert!(read_part(&file, 4, 3).is_err());
    }
}
