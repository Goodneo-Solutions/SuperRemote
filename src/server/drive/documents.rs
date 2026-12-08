//! An Android device's side of a mapped drive, where its shared folder is one the person chose
//! in the system's file picker: Android lets an app reach such a folder only as documents, not
//! by path. The drive shows that folder and nothing else.
//!
//! A file being read or written stays open between two requests for the same file, since
//! opening a document walks its folders one by one; anything else asked closes it.

use base::{fs::android, message_proto::*};
use serde_json::json;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    sync::Mutex,
};

use super::READ_LIMIT;

struct Held {
    path: String,
    writes: bool,
    file: std::fs::File,
    descriptor: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        // The provider hears of the close, and of nothing gone wrong.
        android::request(json!({"op": "close", "descriptor": self.descriptor, "error": ""})).ok();
    }
}

lazy_static::lazy_static! {
    static ref HELD: Mutex<Option<Held>> = Default::default();
}

/// The document's path for one of the drive's. `/` is the shared folder.
fn at(home: &str, path: &str) -> Result<String, String> {
    if !path.starts_with('/') {
        return Err("bad_path".to_owned());
    }
    let mut found = home.trim_end_matches('/').to_owned();
    for name in path.split('/').filter(|name| !name.is_empty()) {
        if name == "." || name == ".." || name.contains(['\\', '\0']) {
            return Err("bad_path".to_owned());
        }
        found.push('/');
        found.push_str(name);
    }
    Ok(found)
}

fn parent_and_name(document: &str) -> (&str, &str) {
    document.rsplit_once('/').unwrap_or(("", document))
}

fn said(err: hbb_common::anyhow::Error) -> String {
    let text = err.to_string();
    let lower = text.to_lowercase();
    if lower.contains("does not exist") || lower.contains("no longer exists") {
        "not_found".to_owned()
    } else if lower.contains("already exists") {
        "exists".to_owned()
    } else if lower.contains("not empty") {
        "not_empty".to_owned()
    } else if lower.contains("revoked") || lower.contains("shared root") {
        "denied".to_owned()
    } else {
        text
    }
}

fn stat(document: &str) -> Result<FileEntry, String> {
    android::stat(document).map_err(said)?.ok_or_else(|| "not_found".to_owned())
}

fn is_dir(entry: &FileEntry) -> bool {
    entry.entry_type.enum_value() != Ok(FileType::File)
}

/// The file, open: the one held from the request before when it is the same, else opened now.
fn with_file<T>(
    document: &str,
    writes: bool,
    work: impl FnOnce(&mut std::fs::File) -> std::io::Result<T>,
) -> Result<T, String> {
    let mut held = HELD.lock().unwrap();
    let fits = held.as_ref().map_or(false, |held| held.path == document && held.writes == writes);
    if !fits {
        *held = None;
        let op = if writes { "open_rw" } else { "open" };
        let token = android::request(json!({"op": op, "path": document})).map_err(said)?;
        let file = android::take_file(&token["fd"]).map_err(said)?;
        let descriptor = token["descriptor"].as_str().unwrap_or_default().to_owned();
        *held = Some(Held { path: document.to_owned(), writes, file, descriptor });
    }
    let Some(open) = held.as_mut() else { return Err("denied".to_owned()) };
    let done = work(&mut open.file);
    if done.is_err() {
        *held = None;
    }
    done.map_err(|err| err.to_string())
}

fn release() {
    *HELD.lock().unwrap() = None;
}

fn copy(from: &str, to: &str) -> Result<(), String> {
    let entry = stat(from)?;
    if is_dir(&entry) {
        android::operation("mkdir", to).map_err(said)?;
        for child in android::read_dir(from, true).map_err(said)?.entries {
            copy(&format!("{from}/{}", child.name), &format!("{to}/{}", child.name))?;
        }
        return Ok(());
    }
    android::request(json!({"op": "create", "path": to, "new_only": false, "truncate": true})).map_err(said)?;
    let mut offset = 0u64;
    loop {
        let part = with_file(from, false, |file| {
            file.seek(SeekFrom::Start(offset))?;
            let mut part = Vec::new();
            file.take(READ_LIMIT as u64).read_to_end(&mut part)?;
            Ok(part)
        })?;
        if part.is_empty() {
            break;
        }
        with_file(to, true, |file| {
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&part)
        })?;
        offset += part.len() as u64;
    }
    release();
    Ok(())
}

fn rename(from: &str, to: &str) -> Result<(), String> {
    let (from_parent, _) = parent_and_name(from);
    let (to_parent, to_name) = parent_and_name(to);
    stat(from)?;
    // As a rename by path does: a file that is there gives way.
    if let Ok(there) = stat(to) {
        if is_dir(&there) {
            return Err("exists".to_owned());
        }
        android::operation("delete", to).map_err(said)?;
    }
    if from_parent == to_parent {
        android::rename(from, to_name).map_err(said)
    } else {
        android::request(json!({"op": "move", "path": from, "parent": to_parent, "name": to_name}))
            .map(|_| ())
            .map_err(said)
    }
}

/// Answers one request about the shared folder `home`, a document tree.
pub fn told(request: &DriveRequest, read_only: bool, home: &str) -> DriveResponse {
    use drive_request::Union as Asked;
    use drive_response::Union as Told;
    let told_done = |done: Result<(), String>| done.map(|_| Told::Done(true));
    // Only reading and writing go on with the file that is open.
    if !matches!(&request.union, Some(Asked::Read(_)) | Some(Asked::Write(_))) {
        release();
    }
    let answer = match &request.union {
        Some(asked) if read_only && super::changes(asked) => Err("read_only".to_owned()),
        Some(Asked::Stat(path)) => at(home, path).and_then(|document| stat(&document)).map(Told::Entry),
        Some(Asked::List(path)) => at(home, path).and_then(|document| {
            android::read_dir(&document, true)
                .map(|listed| Told::Entries(DriveEntries { entries: listed.entries, ..Default::default() }))
                .map_err(said)
        }),
        Some(Asked::Read(asked)) => at(home, &asked.path).and_then(|document| {
            with_file(&document, false, |file| {
                file.seek(SeekFrom::Start(asked.offset))?;
                let mut data = Vec::new();
                file.take(asked.length.min(READ_LIMIT) as u64).read_to_end(&mut data)?;
                Ok(Told::Data(data.into()))
            })
        }),
        Some(Asked::Write(asked)) => told_done(at(home, &asked.path).and_then(|document| {
            with_file(&document, true, |file| {
                file.seek(SeekFrom::Start(asked.offset))?;
                file.write_all(&asked.data)
            })
        })),
        Some(Asked::Create(asked)) => told_done(at(home, &asked.path).and_then(|document| {
            android::request(json!({
                "op": "create", "path": document, "new_only": asked.new_only, "truncate": asked.truncate
            }))
            .map(|_| ())
            .map_err(said)
        })),
        Some(Asked::CreateDir(path)) => told_done(at(home, path).and_then(|document| {
            if stat(&document).is_ok() {
                return Err("exists".to_owned());
            }
            android::operation("mkdir", &document).map_err(said)
        })),
        Some(Asked::RemoveFile(path)) => {
            told_done(at(home, path).and_then(|document| android::remove_file(&document).map_err(said)))
        }
        Some(Asked::RemoveDir(path)) => told_done(at(home, path).and_then(|document| {
            if document == home.trim_end_matches('/') {
                return Err("denied".to_owned());
            }
            android::remove_empty_dir(&document).map_err(said)
        })),
        Some(Asked::Rename(moved)) => told_done(
            at(home, &moved.from).and_then(|from| at(home, &moved.to).and_then(|to| rename(&from, &to))),
        ),
        Some(Asked::Copy(moved)) => told_done(
            at(home, &moved.from).and_then(|from| at(home, &moved.to).and_then(|to| copy(&from, &to))),
        ),
        Some(Asked::SetLen(asked)) => told_done(at(home, &asked.path).and_then(|document| {
            with_file(&document, true, |file| file.set_len(asked.length))
        })),
        // A document folder does not say how much room it has.
        Some(Asked::Space(_)) => Err("unsupported".to_owned()),
        _ => Err("bad_request".to_owned()),
    };
    DriveResponse {
        id: request.id,
        union: Some(answer.unwrap_or_else(Told::Error)),
        ..Default::default()
    }
}
