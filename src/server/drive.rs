//! The device's side of a mapped drive: its files read and written in place for a controller
//! that mounts them as a disk. The requests ride a file transfer session, so whoever may not
//! transfer files may not map a drive, and a device that only sends files gives a drive that
//! can only be read.
//!
//! Every request names its file by path and stands alone: nothing stays open between two of
//! them, so a session that ends leaves nothing behind.
//!
//! The same answers serve the other direction (SRM28): a controller that offers a folder of its
//! own to the device answers the device's requests from here, with that folder as the root.

use base::message_proto::*;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

#[cfg(target_os = "android")]
mod documents;

/// The most a read answers at once. The controller asks again for the rest.
pub const READ_LIMIT: u32 = 256 * 1024;

/// Where a request's path is inside an offered folder. A name that is no plain name is
/// refused, and so is a place that a link leads out of the folder.
fn within(root: &Path, path: &str) -> Result<PathBuf, &'static str> {
    let mut found = root.to_path_buf();
    for name in path.split('/').filter(|name| !name.is_empty()) {
        if name == "." || name == ".." || name.contains('\\') || (cfg!(windows) && name.contains(':')) {
            return Err("bad_path");
        }
        found.push(name);
    }
    // What is there already is looked at where it really is; of what is not there yet, the
    // nearest folder that is.
    let mut probe = found.as_path();
    loop {
        if let Ok(real) = fs::canonicalize(probe) {
            if !real.starts_with(root) {
                return Err("denied");
            }
            break;
        }
        match probe.parent() {
            Some(parent) => probe = parent,
            None => return Err("denied"),
        }
    }
    Ok(found)
}

/// Where a request's path is on this machine. `None` is the list of drives on Windows.
/// `root`: the folder the paths are inside, already resolved; without one they are the
/// machine's own.
fn local(root: Option<&Path>, path: &str) -> Result<Option<PathBuf>, &'static str> {
    if !path.starts_with('/') || path.contains('\0') {
        return Err("bad_path");
    }
    if path.split('/').any(|name| name == "..") {
        return Err("bad_path");
    }
    if let Some(root) = root {
        return within(root, path).map(Some);
    }
    #[cfg(windows)]
    {
        let rest = path.trim_start_matches('/');
        if rest.is_empty() {
            return Ok(None);
        }
        if rest.contains('\\') {
            return Err("bad_path");
        }
        let mut names = rest.split('/').filter(|name| !name.is_empty());
        let drive = names.next().unwrap_or_default();
        let letter = drive.as_bytes();
        if letter.len() != 2 || !letter[0].is_ascii_alphabetic() || letter[1] != b':' {
            return Err("bad_path");
        }
        let mut found = PathBuf::from(format!("{drive}\\"));
        for name in names {
            found.push(name);
        }
        Ok(Some(found))
    }
    #[cfg(not(windows))]
    {
        let found = PathBuf::from(path);
        if found.components().any(|part| matches!(part, Component::ParentDir)) {
            return Err("bad_path");
        }
        Ok(Some(found))
    }
}

fn named(root: Option<&Path>, path: &str) -> Result<PathBuf, String> {
    match local(root, path) {
        Ok(Some(found)) => Ok(found),
        // The list of drives is no file and no folder to change.
        Ok(None) => Err("denied".to_owned()),
        Err(err) => Err(err.to_owned()),
    }
}

fn told_err(err: io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => "not_found".to_owned(),
        io::ErrorKind::AlreadyExists => "exists".to_owned(),
        io::ErrorKind::PermissionDenied => "denied".to_owned(),
        io::ErrorKind::DirectoryNotEmpty => "not_empty".to_owned(),
        _ => err.to_string(),
    }
}

fn entry(name: String, meta: &fs::Metadata) -> FileEntry {
    FileEntry {
        name,
        entry_type: if meta.is_dir() { FileType::Dir } else { FileType::File }.into(),
        size: if meta.is_dir() { 0 } else { meta.len() },
        modified_time: meta
            .modified()
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map(|since| since.as_secs())
            .unwrap_or(0),
        ..Default::default()
    }
}

fn stat(root: Option<&Path>, path: &str) -> Result<FileEntry, String> {
    let Some(found) = local(root, path)? else {
        return Ok(FileEntry { entry_type: FileType::Dir.into(), ..Default::default() });
    };
    // A link is told as what it leads to; one that leads nowhere is not there.
    let meta = fs::metadata(&found).map_err(told_err)?;
    Ok(entry(base::fs::get_file_name(&found), &meta))
}

fn list(root: Option<&Path>, path: &str) -> Result<Vec<FileEntry>, String> {
    let Some(found) = local(root, path)? else {
        // Windows: the drives.
        return Ok(base::fs::read_dir(Path::new("/"), true)
            .map_err(|err| err.to_string())?
            .entries
            .into_iter()
            .map(|mut drive| {
                drive.entry_type = FileType::Dir.into();
                drive
            })
            .collect());
    };
    let mut entries = Vec::new();
    for item in fs::read_dir(&found).map_err(told_err)? {
        let Ok(item) = item else { continue };
        let Some(name) = item.file_name().to_str().map(str::to_owned) else { continue };
        // A link that leads nowhere is left out, and in an offered folder one that leads out
        // of it.
        let Ok(meta) = fs::metadata(item.path()) else { continue };
        if let Some(root) = root {
            if !fs::canonicalize(item.path()).map_or(false, |real| real.starts_with(root)) {
                continue;
            }
        }
        entries.push(entry(name, &meta));
    }
    Ok(entries)
}

fn read(root: Option<&Path>, read: &DriveRead) -> Result<Vec<u8>, String> {
    let mut file = fs::File::open(named(root, &read.path)?).map_err(told_err)?;
    file.seek(SeekFrom::Start(read.offset)).map_err(told_err)?;
    let mut data = Vec::new();
    file.take(read.length.min(READ_LIMIT) as u64).read_to_end(&mut data).map_err(told_err)?;
    Ok(data)
}

fn write(root: Option<&Path>, write: &DriveWrite) -> Result<(), String> {
    let mut file = fs::OpenOptions::new().write(true).open(named(root, &write.path)?).map_err(told_err)?;
    file.seek(SeekFrom::Start(write.offset)).map_err(told_err)?;
    file.write_all(&write.data).map_err(told_err)
}

fn create(root: Option<&Path>, create: &DriveCreate) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    if create.new_only {
        options.create_new(true);
    } else {
        options.create(true).truncate(create.truncate);
    }
    options.open(named(root, &create.path)?).map(|_| ()).map_err(told_err)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if fs::metadata(from)?.is_dir() {
        fs::create_dir(to)?;
        for item in fs::read_dir(from)? {
            let item = item?;
            copy(&item.path(), &to.join(item.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

#[cfg(unix)]
fn space(path: &Path) -> Result<DriveSpace, String> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| "bad_path")?;
    let mut found: hbb_common::libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { hbb_common::libc::statvfs(name.as_ptr(), &mut found) } != 0 {
        return Err(told_err(io::Error::last_os_error()));
    }
    let block = found.f_frsize as u64;
    Ok(DriveSpace {
        free: found.f_bavail as u64 * block,
        total: found.f_blocks as u64 * block,
        ..Default::default()
    })
}

#[cfg(windows)]
fn space(path: &Path) -> Result<DriveSpace, String> {
    use std::os::windows::ffi::OsStrExt;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    let done = unsafe {
        winapi::um::fileapi::GetDiskFreeSpaceExW(
            name.as_ptr(),
            &mut free as *mut u64 as _,
            &mut total as *mut u64 as _,
            std::ptr::null_mut(),
        )
    };
    if done == 0 {
        return Err(told_err(io::Error::last_os_error()));
    }
    Ok(DriveSpace { free, total, ..Default::default() })
}

fn changes(request: &drive_request::Union) -> bool {
    use drive_request::Union::*;
    !matches!(request, Stat(_) | List(_) | Read(_) | Space(_))
}

/// Answers one request. It may wait on the disk: call it off the session's own thread.
/// `read_only`: nothing is changed. `root`: the folder the paths are inside (resolved, see
/// [`offered`]); without one they are the machine's own.
pub fn told(request: &DriveRequest, read_only: bool, root: Option<&Path>) -> DriveResponse {
    use drive_request::Union as Asked;
    use drive_response::Union as Told;
    let told_done = |done: Result<(), String>| done.map(|_| Told::Done(true));
    let answer = match &request.union {
        Some(asked) if read_only && changes(asked) => Err("read_only".to_owned()),
        Some(Asked::Stat(path)) => stat(root, path).map(Told::Entry),
        Some(Asked::List(path)) => {
            list(root, path).map(|entries| Told::Entries(DriveEntries { entries, ..Default::default() }))
        }
        Some(Asked::Read(asked)) => read(root, asked).map(|data| Told::Data(data.into())),
        Some(Asked::Write(asked)) => told_done(write(root, asked)),
        Some(Asked::Create(asked)) => told_done(create(root, asked)),
        Some(Asked::CreateDir(path)) => {
            told_done(named(root, path).and_then(|found| fs::create_dir(found).map_err(told_err)))
        }
        Some(Asked::RemoveFile(path)) => {
            told_done(named(root, path).and_then(|found| fs::remove_file(found).map_err(told_err)))
        }
        Some(Asked::RemoveDir(path)) => told_done(named(root, path).and_then(|found| {
            // The offered folder itself stays.
            if root == Some(found.as_path()) {
                return Err("denied".to_owned());
            }
            fs::remove_dir(found).map_err(told_err)
        })),
        Some(Asked::Rename(moved)) => told_done(named(root, &moved.from).and_then(|from| {
            named(root, &moved.to).and_then(|to| fs::rename(from, to).map_err(told_err))
        })),
        Some(Asked::Copy(moved)) => told_done(named(root, &moved.from).and_then(|from| {
            named(root, &moved.to).and_then(|to| copy(&from, &to).map_err(told_err))
        })),
        Some(Asked::SetLen(asked)) => told_done(named(root, &asked.path).and_then(|found| {
            fs::OpenOptions::new()
                .write(true)
                .open(found)
                .and_then(|file| file.set_len(asked.length))
                .map_err(told_err)
        })),
        Some(Asked::Space(path)) => {
            named(root, path).and_then(|found| space(&found)).map(Told::Space)
        }
        _ => Err("bad_request".to_owned()),
    };
    DriveResponse {
        id: request.id,
        union: Some(answer.unwrap_or_else(Told::Error)),
        ..Default::default()
    }
}

/// What this device shows as its drive. A computer shows all of its files. An Android device
/// shows its shared folder (the one of "Transfer file" in its permissions), which is all of the
/// device an app is let into.
fn told_here(request: &DriveRequest, read_only: bool) -> DriveResponse {
    #[cfg(target_os = "android")]
    {
        let home = base::fs::get_home_as_string();
        return match offered(&home) {
            Ok(root) => root.told(request, read_only),
            Err(err) => DriveResponse {
                id: request.id,
                union: Some(drive_response::Union::Error(err)),
                ..Default::default()
            },
        };
    }
    #[cfg(not(target_os = "android"))]
    told(request, read_only, None)
}

/// Answers one request about this device's own files, as the device of a mapped drive does.
pub fn answer(request: DriveRequest, read_only: bool) -> Message {
    let mut response = FileResponse::new();
    response.set_drive(told_here(&request, read_only));
    let mut msg = Message::new();
    msg.set_file_response(response);
    msg
}

/// A folder to offer, resolved. On Android it may be one the person chose in the system's file
/// picker, reached as documents and not by path.
pub enum Offered {
    Folder(PathBuf),
    #[cfg(target_os = "android")]
    Documents(String),
}

impl Offered {
    /// Answers one request about the folder, its paths kept inside it.
    pub fn told(&self, request: &DriveRequest, read_only: bool) -> DriveResponse {
        match self {
            Offered::Folder(root) => told(request, read_only, Some(root)),
            #[cfg(target_os = "android")]
            Offered::Documents(home) => documents::told(request, read_only, home),
        }
    }
}

/// An answer that names why nothing else is answered.
pub fn told_error(id: i32, why: &str) -> DriveResponse {
    DriveResponse {
        id,
        union: Some(drive_response::Union::Error(why.to_owned())),
        ..Default::default()
    }
}

pub fn offered(folder: &str) -> Result<Offered, String> {
    #[cfg(target_os = "android")]
    if base::fs::android::is_path(Path::new(folder)) {
        return match base::fs::android::stat(folder) {
            Ok(Some(_)) => Ok(Offered::Documents(folder.to_owned())),
            Ok(None) => Err("not_found".to_owned()),
            Err(err) => Err(err.to_string()),
        };
    }
    let root = fs::canonicalize(folder).map_err(told_err)?;
    if !fs::metadata(&root).map_err(told_err)?.is_dir() {
        return Err("not_a_folder".to_owned());
    }
    Ok(Offered::Folder(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(asked: drive_request::Union, read_only: bool) -> drive_response::Union {
        let request = DriveRequest { id: 7, union: Some(asked), ..Default::default() };
        let Some(message::Union::FileResponse(response)) = answer(request, read_only).union else {
            panic!("no file response");
        };
        let Some(file_response::Union::Drive(told)) = response.union else {
            panic!("no drive response");
        };
        assert_eq!(told.id, 7);
        told.union.expect("an answer")
    }

    fn done(told: drive_response::Union) {
        assert!(matches!(told, drive_response::Union::Done(true)), "{told:?}");
    }

    fn refused(told: drive_response::Union, why: &str) {
        match told {
            drive_response::Union::Error(err) => assert_eq!(err, why),
            other => panic!("{other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_is_made_written_read_in_parts_moved_and_removed() {
        use drive_request::Union as Asked;
        let folder = std::env::temp_dir().join(format!("sr-drive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let at = |name: &str| format!("{}/{name}", folder.to_str().unwrap());

        done(ask(Asked::CreateDir(at("")), false));
        done(ask(
            Asked::Create(DriveCreate { path: at("a.txt"), new_only: true, ..Default::default() }),
            false,
        ));
        refused(
            ask(
                Asked::Create(DriveCreate { path: at("a.txt"), new_only: true, ..Default::default() }),
                false,
            ),
            "exists",
        );
        done(ask(
            Asked::Write(DriveWrite { path: at("a.txt"), offset: 0, data: b"hello world"[..].into(), ..Default::default() }),
            false,
        ));
        done(ask(
            Asked::Write(DriveWrite { path: at("a.txt"), offset: 6, data: b"drive"[..].into(), ..Default::default() }),
            false,
        ));
        match ask(Asked::Read(DriveRead { path: at("a.txt"), offset: 6, length: 3, ..Default::default() }), false) {
            drive_response::Union::Data(data) => assert_eq!(&data[..], b"dri"),
            other => panic!("{other:?}"),
        }
        match ask(Asked::Stat(at("a.txt")), false) {
            drive_response::Union::Entry(entry) => {
                assert_eq!((entry.name.as_str(), entry.size), ("a.txt", 11));
                assert!(entry.modified_time > 0);
            }
            other => panic!("{other:?}"),
        }
        done(ask(Asked::SetLen(DriveSetLen { path: at("a.txt"), length: 5, ..Default::default() }), false));
        done(ask(Asked::Copy(DriveMove { from: at("a.txt"), to: at("b.txt"), ..Default::default() }), false));
        done(ask(Asked::Rename(DriveMove { from: at("b.txt"), to: at("c.txt"), ..Default::default() }), false));
        match ask(Asked::List(at("")), false) {
            drive_response::Union::Entries(listed) => {
                let mut names: Vec<_> = listed.entries.iter().map(|e| (e.name.clone(), e.size)).collect();
                names.sort();
                assert_eq!(names, vec![("a.txt".to_owned(), 5), ("c.txt".to_owned(), 5)]);
            }
            other => panic!("{other:?}"),
        }
        match ask(Asked::Space(at("")), false) {
            drive_response::Union::Space(space) => assert!(space.total >= space.free && space.total > 0),
            other => panic!("{other:?}"),
        }
        refused(ask(Asked::RemoveDir(at("")), false), "not_empty");
        done(ask(Asked::RemoveFile(at("a.txt")), false));
        done(ask(Asked::RemoveFile(at("c.txt")), false));
        refused(ask(Asked::Stat(at("a.txt")), false), "not_found");
        done(ask(Asked::RemoveDir(at("")), false));
    }

    #[cfg(unix)]
    #[test]
    fn a_device_that_only_sends_files_is_read_and_never_changed() {
        use drive_request::Union as Asked;
        let folder = std::env::temp_dir().join(format!("sr-drive-ro-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("kept.txt"), b"kept").unwrap();
        let at = |name: &str| format!("{}/{name}", folder.to_str().unwrap());

        for asked in [
            Asked::Write(DriveWrite { path: at("kept.txt"), data: b"x"[..].into(), ..Default::default() }),
            Asked::Create(DriveCreate { path: at("new.txt"), ..Default::default() }),
            Asked::CreateDir(at("new")),
            Asked::RemoveFile(at("kept.txt")),
            Asked::RemoveDir(at("")),
            Asked::Rename(DriveMove { from: at("kept.txt"), to: at("gone.txt"), ..Default::default() }),
            Asked::Copy(DriveMove { from: at("kept.txt"), to: at("twice.txt"), ..Default::default() }),
            Asked::SetLen(DriveSetLen { path: at("kept.txt"), length: 0, ..Default::default() }),
        ] {
            refused(ask(asked, true), "read_only");
        }
        match ask(Asked::Read(DriveRead { path: at("kept.txt"), offset: 0, length: 100, ..Default::default() }), true) {
            drive_response::Union::Data(data) => assert_eq!(&data[..], b"kept"),
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_path_that_climbs_or_is_not_whole_is_refused() {
        use drive_request::Union as Asked;
        for path in ["", "relative/file", "/a/../b", "/..", "/a/..", "/a\0b"] {
            refused(ask(Asked::Stat(path.to_owned()), false), "bad_path");
            refused(ask(Asked::List(path.to_owned()), false), "bad_path");
            refused(ask(Asked::RemoveFile(path.to_owned()), false), "bad_path");
        }
    }

    #[test]
    fn a_read_answers_no_more_than_the_limit() {
        use drive_request::Union as Asked;
        let file = std::env::temp_dir().join(format!("sr-drive-big-{}", std::process::id()));
        fs::write(&file, vec![1u8; READ_LIMIT as usize + 10]).unwrap();
        #[cfg(unix)]
        let path = file.to_str().unwrap().to_owned();
        #[cfg(windows)]
        let path = format!("/{}", file.to_str().unwrap().replace('\\', "/"));
        match ask(Asked::Read(DriveRead { path, offset: 0, length: u32::MAX, ..Default::default() }), false) {
            drive_response::Union::Data(data) => assert_eq!(data.len(), READ_LIMIT as usize),
            other => panic!("{other:?}"),
        }
        fs::remove_file(&file).unwrap();
    }
    fn ask_in(root: &Path, asked: drive_request::Union, read_only: bool) -> drive_response::Union {
        let request = DriveRequest { id: 9, union: Some(asked), ..Default::default() };
        let told = told(&request, read_only, Some(root));
        assert_eq!(told.id, 9);
        told.union.expect("an answer")
    }

    #[cfg(unix)]
    #[test]
    fn an_offered_folder_is_the_root_and_nothing_outside_it_is_reached() {
        use drive_request::Union as Asked;
        let base = std::env::temp_dir().join(format!("sr-offer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("shared/inner")).unwrap();
        fs::write(base.join("secret.txt"), b"outside").unwrap();
        fs::write(base.join("shared/inner/a.txt"), b"inside").unwrap();
        std::os::unix::fs::symlink(base.join("secret.txt"), base.join("shared/link.txt")).unwrap();
        std::os::unix::fs::symlink(&base, base.join("shared/up")).unwrap();
        let Ok(Offered::Folder(root)) = offered(base.join("shared").to_str().unwrap()) else {
            panic!("no folder");
        };

        // `/` is the folder itself.
        match ask_in(&root, Asked::List("/".to_owned()), false) {
            drive_response::Union::Entries(listed) => {
                let mut names: Vec<_> = listed.entries.iter().map(|e| e.name.clone()).collect();
                names.sort();
                // The links that lead out of the folder are not shown.
                assert_eq!(names, ["inner"]);
            }
            other => panic!("{other:?}"),
        }
        match ask_in(
            &root,
            Asked::Read(DriveRead { path: "/inner/a.txt".to_owned(), offset: 2, length: 3, ..Default::default() }),
            false,
        ) {
            drive_response::Union::Data(data) => assert_eq!(&data[..], b"sid"),
            other => panic!("{other:?}"),
        }
        // Names that climb, and links that lead out, are refused.
        refused(ask_in(&root, Asked::Stat("/../secret.txt".to_owned()), false), "bad_path");
        refused(ask_in(&root, Asked::Stat("/inner/./a.txt".to_owned()), false), "bad_path");
        let read_link = Asked::Read(DriveRead { path: "/link.txt".to_owned(), length: 10, ..Default::default() });
        refused(ask_in(&root, read_link, false), "denied");
        refused(ask_in(&root, Asked::List("/up".to_owned()), false), "denied");
        let through = DriveCreate { path: "/up/made.txt".to_owned(), ..Default::default() };
        refused(ask_in(&root, Asked::Create(through), false), "denied");
        assert!(!base.join("made.txt").exists());
        // What is made is made inside, and the folder itself stays.
        done(ask_in(&root, Asked::Create(DriveCreate { path: "/new.txt".to_owned(), ..Default::default() }), false));
        assert!(base.join("shared/new.txt").exists());
        refused(ask_in(&root, Asked::RemoveDir("/".to_owned()), false), "denied");
        // Offered to be read only, nothing is changed.
        refused(ask_in(&root, Asked::RemoveFile("/new.txt".to_owned()), true), "read_only");
        assert!(base.join("shared/new.txt").exists());

        assert_eq!(offered(base.join("secret.txt").to_str().unwrap()).err().unwrap(), "not_a_folder");
        fs::remove_dir_all(&base).unwrap();
    }
}
