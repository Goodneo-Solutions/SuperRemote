//! SuperRemote's update list signer (docs/DESIGN.md SRM42, §3.13). Runs on the release Mac only;
//! the seed never leaves it and its signing-keys store.
//!
//!   cargo run -p hbb_common --example update_signer -- keygen <seed-file> <public-dir>
//!   cargo run -p hbb_common --example update_signer -- public <seed-file> <public-dir>
//!   cargo run -p hbb_common --example update_signer -- sign <seed-file> <key-id> <update.json>
//!   cargo run -p hbb_common --example update_signer -- verify <public-dir> <key-id> <update.json>
//!
//! `sign` writes `<update.json>.sig`. The public directory holds `ed25519.pub` (32 bytes) and
//! `ml-dsa-65.pub` (1952 bytes), the files the app is built with (`res/update-keys/`).

use hbb_common::update_sign::{public_keys, sign_list, verify_list, TrustedKey};
use std::{convert::TryInto, fs, path::Path, process::exit};

fn read_seed(path: &str) -> [u8; 32] {
    let text = fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read the seed {path}: {e}")));
    let bytes = hex(text.trim()).unwrap_or_else(|| fail("the seed file must hold 64 hex digits"));
    bytes.try_into().unwrap_or_else(|_| fail("the seed file must hold 64 hex digits"))
}

fn hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

fn write_public(seed: &[u8; 32], dir: &str) {
    let (ed, pq) = public_keys(seed).unwrap_or_else(|| fail("cannot derive the public keys"));
    fs::create_dir_all(dir).unwrap_or_else(|e| fail(&e.to_string()));
    fs::write(Path::new(dir).join("ed25519.pub"), ed).unwrap_or_else(|e| fail(&e.to_string()));
    fs::write(Path::new(dir).join("ml-dsa-65.pub"), pq).unwrap_or_else(|e| fail(&e.to_string()));
    println!("public keys written to {dir}");
}

fn fail(message: &str) -> ! {
    eprintln!("update_signer: {message}");
    exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keygen", seed_file, public_dir] => {
            if Path::new(seed_file).exists() {
                fail("the seed file exists already; a key is made once");
            }
            let mut seed = [0u8; 32];
            getrandom(&mut seed);
            let text: String = seed.iter().map(|b| format!("{b:02x}")).collect();
            write_private(seed_file, &text);
            write_public(&seed, public_dir);
        }
        ["public", seed_file, public_dir] => write_public(&read_seed(seed_file), public_dir),
        ["sign", seed_file, key_id, list] => {
            let seed = read_seed(seed_file);
            let bytes = fs::read(list).unwrap_or_else(|e| fail(&e.to_string()));
            let sig = sign_list(&seed, key_id, &bytes).unwrap_or_else(|| fail("signing failed"));
            fs::write(format!("{list}.sig"), sig).unwrap_or_else(|e| fail(&e.to_string()));
            println!("{list}.sig written");
        }
        ["verify", public_dir, key_id, list] => {
            let ed: [u8; 32] = fs::read(Path::new(public_dir).join("ed25519.pub"))
                .ok()
                .and_then(|b| b.try_into().ok())
                .unwrap_or_else(|| fail("ed25519.pub missing or not 32 bytes"));
            let pq = fs::read(Path::new(public_dir).join("ml-dsa-65.pub")).unwrap_or_else(|e| fail(&e.to_string()));
            let key_id: &'static str = Box::leak(key_id.to_string().into_boxed_str());
            let keys = [TrustedKey { key_id, ed25519: ed, ml_dsa_65: Box::leak(pq.into_boxed_slice()) }];
            let bytes = fs::read(list).unwrap_or_else(|e| fail(&e.to_string()));
            let sig = fs::read(format!("{list}.sig")).unwrap_or_else(|e| fail(&e.to_string()));
            match verify_list(&bytes, &sig, &keys) {
                Ok(id) => println!("verified with key {id}: Ed25519 and ML-DSA-65"),
                Err(e) => fail(&e),
            }
        }
        _ => fail("usage: keygen <seed-file> <public-dir> | public <seed-file> <public-dir> | sign <seed-file> <key-id> <update.json> | verify <public-dir> <key-id> <update.json>"),
    }
}

fn getrandom(buf: &mut [u8]) {
    hbb_common::sodiumoxide::init().unwrap_or_else(|_| fail("sodiumoxide init failed"));
    hbb_common::sodiumoxide::randombytes::randombytes_into(buf);
}

#[cfg(unix)]
fn write_private(path: &str, text: &str) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap_or_else(|e| fail(&e.to_string()));
    file.write_all(text.as_bytes()).unwrap_or_else(|e| fail(&e.to_string()));
}

#[cfg(not(unix))]
fn write_private(_: &str, _: &str) {
    fail("keys are made on the release Mac")
}
