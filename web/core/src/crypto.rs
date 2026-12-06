//! The application's cryptography, again, in Rust that builds for a browser.
//!
//! The application does all of this with libsodium (`sodiumoxide`), which does not build for
//! `wasm32-unknown-unknown`. Here the same constructions come from pure-Rust crates. The tests
//! hold each of them against the application's own code.

use blake2::{
    digest::{consts::U32, FixedOutput, KeyInit as BlakeKeyInit, Mac, Update},
    Blake2b, Blake2bMac, Digest,
};
use crypto_box::{aead::Aead, PublicKey as BoxPublicKey, SalsaBox, SecretKey as BoxSecretKey};
use crypto_secretbox::XSalsa20Poly1305;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use ml_kem::{
    kem::{Encapsulate, TryKeyInit},
    ml_kem_768::EncapsulationKey,
};

pub type Key = [u8; 32];

pub const ENCAPSULATION_KEY_LEN: usize = 1184;
const COMBINE_CONTEXT: &[u8] = b"superremote-kx-mlkem768-v1";
const KX_SPLIT_CONTEXT: &[u8] = b"rdkx-spl";
const KX_SPLIT_INITIATOR: u8 = 1;
const KX_SPLIT_RESPONDER: u8 = 2;
pub const KX_VERSION_LATEST: u32 = 1;
pub const KX_PARAMS_DOMAIN: &[u8] = b"rdkx-params";

pub fn random<const N: usize>() -> [u8; N] {
    use rand_core::RngCore;
    let mut out = [0u8; N];
    rand_core::OsRng.fill_bytes(&mut out);
    out
}

/// libsodium's `crypto_sign_open`: 64 bytes of signature, then what was signed.
pub fn sign_open(signed: &[u8], pk: &[u8; 32]) -> Result<Vec<u8>, String> {
    if signed.len() < 64 {
        return Err("signature too short".into());
    }
    let key = VerifyingKey::from_bytes(pk).map_err(|_| "invalid signing key".to_string())?;
    let sig = Signature::from_slice(&signed[..64]).map_err(|_| "invalid signature".to_string())?;
    key.verify(&signed[64..], &sig)
        .map_err(|_| "signature mismatch".to_string())?;
    Ok(signed[64..].to_vec())
}

/// What a controller sends to open a session key to the other side: its own ephemeral public
/// key, a fresh symmetric key sealed to their public key (the all-zero nonce, as the
/// application does: the key pair is used once), and that key.
pub fn symmetric_key_msg(their_pk: &[u8; 32]) -> (Vec<u8>, Vec<u8>, Key) {
    let sk = BoxSecretKey::from_bytes(random::<32>());
    let pk = sk.public_key();
    let key: Key = random::<32>();
    let sealed = SalsaBox::new(&BoxPublicKey::from_bytes(*their_pk), &sk)
        .encrypt(&[0u8; 24].into(), &key[..])
        .expect("sealing 32 bytes");
    (pk.as_bytes().to_vec(), sealed, key)
}

fn generichash(key: Option<&Key>, parts: &[&[u8]]) -> Key {
    let mut out = [0u8; 32];
    match key {
        Some(key) => {
            let mut h = <Blake2bMac<U32> as BlakeKeyInit>::new_from_slice(key)
                .expect("a 32-byte BLAKE2b key");
            for part in parts {
                Mac::update(&mut h, part);
            }
            out.copy_from_slice(&h.finalize_fixed());
        }
        None => {
            let mut h = Blake2b::<U32>::new();
            for part in parts {
                Update::update(&mut h, part);
            }
            out.copy_from_slice(&h.finalize_fixed());
        }
    }
    out
}

/// The post-quantum half: encapsulate to the signed ML-KEM-768 key and mix the shared secret
/// into the classic key (`hbb_common::pq_kx::initiate`).
pub fn pq_initiate(classic: &Key, encapsulation_key: &[u8]) -> Result<(Vec<u8>, Key), String> {
    if encapsulation_key.len() != ENCAPSULATION_KEY_LEN {
        return Err(format!(
            "post-quantum key exchange: encapsulation key of {} bytes",
            encapsulation_key.len()
        ));
    }
    let ek = EncapsulationKey::new_from_slice(encapsulation_key)
        .map_err(|_| "post-quantum key exchange: invalid encapsulation key".to_string())?;
    let (ciphertext, shared) = ek.encapsulate();
    let key = generichash(
        None,
        &[
            COMBINE_CONTEXT,
            &classic[..],
            shared.as_slice(),
            encapsulation_key,
            ciphertext.as_slice(),
        ],
    );
    Ok((ciphertext.to_vec(), key))
}

pub struct Transcript<'a> {
    pub initiator_pk: &'a [u8],
    pub responder_pk: &'a [u8],
    pub advertised: u32,
    pub picked: u32,
}

fn subkey(key: &Key, direction: u8, t: &Transcript) -> Key {
    generichash(
        Some(key),
        &[
            KX_SPLIT_CONTEXT,
            &[direction],
            &t.advertised.to_le_bytes(),
            &t.picked.to_le_bytes(),
            t.initiator_pk,
            t.responder_pk,
        ],
    )
}

/// A stream's keys and counters, from the controller's side (the initiator's).
pub struct Seal {
    send: XSalsa20Poly1305,
    recv: XSalsa20Poly1305,
    sent: u64,
    received: u64,
}

fn nonce(seq: u64) -> [u8; 24] {
    let mut n = [0u8; 24];
    n[..8].copy_from_slice(&seq.to_le_bytes());
    n
}

impl Seal {
    /// Version 0 is one key both ways; version 1 a key per direction, bound to the transcript.
    pub fn new(key: Key, t: &Transcript) -> Result<Self, String> {
        let (send, recv) = match t.picked {
            0 => (key, key),
            1 => (
                subkey(&key, KX_SPLIT_INITIATOR, t),
                subkey(&key, KX_SPLIT_RESPONDER, t),
            ),
            v => return Err(format!("unsupported key exchange version {v}")),
        };
        Ok(Self {
            send: XSalsa20Poly1305::new(&send.into()),
            recv: XSalsa20Poly1305::new(&recv.into()),
            sent: 0,
            received: 0,
        })
    }

    pub fn seal(&mut self, data: &[u8]) -> Vec<u8> {
        self.sent += 1;
        self.send
            .encrypt(&nonce(self.sent).into(), data)
            .expect("sealing a frame")
    }

    /// A frame of one byte or none is not sealed (a heartbeat), as the application reads it.
    pub fn open(&mut self, data: &[u8]) -> Result<Vec<u8>, String> {
        if data.len() <= 1 {
            return Ok(data.to_vec());
        }
        self.received += 1;
        self.recv
            .decrypt(&nonce(self.received).into(), data)
            .map_err(|_| "decryption error".to_string())
    }
}

/// What a RustDesk device takes for its password: SHA-256 of (SHA-256 of the password and the
/// device's salt) and the connection's challenge.
pub fn password_proof(password: &str, salt: &str, challenge: &str) -> Vec<u8> {
    use sha2::{Digest as _, Sha256};
    let mut h = Sha256::new();
    sha2::Digest::update(&mut h, password.as_bytes());
    sha2::Digest::update(&mut h, salt.as_bytes());
    let salted = h.finalize();
    let mut h = Sha256::new();
    sha2::Digest::update(&mut h, &salted[..]);
    sha2::Digest::update(&mut h, challenge.as_bytes());
    h.finalize().to_vec()
}

/// A random UUID (version 4), as text: the name of a relay session this controller asks for.
pub fn uuid_v4() -> String {
    let mut b = random::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

// --- ML-DSA-65 identities (docs/DESIGN.md SRM7, §5.4), as hbb_common::pq_sign ---

/// A device signs its identity message of one connection.
pub const DEVICE_IDENTITY_DOMAIN: &[u8] = b"superremote-device-identity-v1\n";
/// A server signs its key exchange offer of one connection.
pub const SERVER_KX_DOMAIN: &[u8] = b"superremote-server-kx-v1\n";
const PQ_PIN_CONTEXT: &[u8] = b"superremote-mldsa65-pin-v1";
pub const PQ_PIN_LEN: usize = 32;
const PQ_PUBLIC_KEY_LEN: usize = 1952;

/// Whether `signature` is the ML-DSA-65 key's signature of `message` under `domain`: pure
/// ML-DSA-65, empty context, over the domain line followed by the message.
pub fn pq_verify(public_key: &[u8], domain: &[u8], message: &[u8], signature: &[u8]) -> bool {
    use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa65, Signature, VerifyingKey};
    let Ok(key) = EncodedVerifyingKey::<MlDsa65>::try_from(public_key) else {
        return false;
    };
    let Some(signature) = EncodedSignature::<MlDsa65>::try_from(signature)
        .ok()
        .and_then(|s| Signature::<MlDsa65>::decode(&s))
    else {
        return false;
    };
    let mut signed = Vec::with_capacity(domain.len() + message.len());
    signed.extend_from_slice(domain);
    signed.extend_from_slice(message);
    VerifyingKey::<MlDsa65>::decode(&key).verify_with_context(&signed, &[], &signature)
}

/// Whether `public_key` is the ML-DSA-65 key a pin names: the pin is the keyed BLAKE2b-256 of
/// the key, as the application and the server make it.
pub fn pq_pinned(pin: &[u8], public_key: &[u8]) -> bool {
    use blake2::digest::{consts::U32, KeyInit, Mac};
    if pin.len() != PQ_PIN_LEN || public_key.len() != PQ_PUBLIC_KEY_LEN {
        return false;
    }
    let Ok(mut mac) = <blake2::Blake2bMac<U32> as KeyInit>::new_from_slice(PQ_PIN_CONTEXT) else {
        return false;
    };
    Mac::update(&mut mac, public_key);
    // Constant time: `verify_slice` compares so.
    mac.verify_slice(pin).is_ok()
}
