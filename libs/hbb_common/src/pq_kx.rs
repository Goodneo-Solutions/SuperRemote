//! SuperRemote: post-quantum part of the peer key exchange (docs/DESIGN.md SRM16).
//!
//! RustDesk's exchange seals a random session key to an ephemeral X25519 key. SuperRemote adds
//! ML-KEM-768 beside it: the controlled side puts a fresh encapsulation key into its signed
//! identity message, the controller answers with a ciphertext, and both mix the ML-KEM shared
//! secret into the session key. The session key is then secret while either X25519 or ML-KEM
//! holds, so a recording of today's traffic is not opened by a later quantum computer.
//!
//! The two fields ride in RustDesk's own messages under field numbers RustDesk does not use, so
//! a RustDesk peer ignores them:
//!
//! * a SuperRemote controller meeting a RustDesk device sees no encapsulation key and runs
//!   RustDesk's exchange unchanged (connecting out to RustDesk is allowed);
//! * a RustDesk controller meeting a SuperRemote device sends no ciphertext and is refused
//!   ([`INBOUND_REQUIRES_PQ`]): RustDesk has no post-quantum exchange, so it never controls a
//!   SuperRemote device.
//!
//! What this does not do yet: the identity that signs the exchange is still RustDesk's Ed25519
//! key. ML-DSA-65 device identities are SRM7.

use crate::{bail, ResultType};
use ml_kem::{
    kem::{Decapsulate, Encapsulate, Kem, KeyExport, TryKeyInit},
    ml_kem_768::{DecapsulationKey, EncapsulationKey},
    MlKem768,
};
use sodiumoxide::crypto::{generichash, secretbox};

/// A SuperRemote device accepts a session only after a post-quantum key exchange. Not a
/// setting: there is no build of SuperRemote that a RustDesk controller can take over.
pub const INBOUND_REQUIRES_PQ: bool = true;

/// Length of an ML-KEM-768 encapsulation key.
pub const ENCAPSULATION_KEY_LEN: usize = 1184;
/// Length of an ML-KEM-768 ciphertext.
pub const CIPHERTEXT_LEN: usize = 1088;

const COMBINE_CONTEXT: &[u8] = b"superremote-kx-mlkem768-v1";

/// The controlled side's half: holds the decapsulation key of one connection.
pub struct Responder {
    dk: DecapsulationKey,
    ek: Vec<u8>,
}

impl Responder {
    /// A fresh key pair for one connection.
    pub fn new() -> Self {
        let (dk, ek) = MlKem768::generate_keypair();
        Self {
            dk,
            ek: ek.to_bytes().to_vec(),
        }
    }

    /// The encapsulation key to put into the signed identity message.
    pub fn encapsulation_key(&self) -> &[u8] {
        &self.ek
    }

    /// The session key from the classic one and the controller's ciphertext.
    pub fn session_key(
        &self,
        classic: &secretbox::Key,
        ciphertext: &[u8],
    ) -> ResultType<secretbox::Key> {
        if ciphertext.len() != CIPHERTEXT_LEN {
            bail!(
                "post-quantum key exchange: ciphertext of {} bytes",
                ciphertext.len()
            );
        }
        let shared = self
            .dk
            .decapsulate_slice(ciphertext)
            .map_err(|_| anyhow::anyhow!("post-quantum key exchange: invalid ciphertext"))?;
        combine(classic, shared.as_slice(), &self.ek, ciphertext)
    }
}

impl Default for Responder {
    fn default() -> Self {
        Self::new()
    }
}

/// The controller's half: the ciphertext to send and the session key, from the classic key and
/// the encapsulation key the device signed.
pub fn initiate(
    classic: &secretbox::Key,
    encapsulation_key: &[u8],
) -> ResultType<(Vec<u8>, secretbox::Key)> {
    if encapsulation_key.len() != ENCAPSULATION_KEY_LEN {
        bail!(
            "post-quantum key exchange: encapsulation key of {} bytes",
            encapsulation_key.len()
        );
    }
    let ek = EncapsulationKey::new_from_slice(encapsulation_key)
        .map_err(|_| anyhow::anyhow!("post-quantum key exchange: invalid encapsulation key"))?;
    let (ciphertext, shared) = ek.encapsulate();
    let key = combine(
        classic,
        shared.as_slice(),
        encapsulation_key,
        ciphertext.as_slice(),
    )?;
    Ok((ciphertext.to_vec(), key))
}

/// Whether the device offered a post-quantum exchange: its signed identity carries a key.
pub fn offered(encapsulation_key: &[u8]) -> bool {
    !encapsulation_key.is_empty()
}

/// What a SuperRemote device does with a controller's answer. `Ok(true)`: run the post-quantum
/// exchange. `Ok(false)`: run RustDesk's exchange (only where [`INBOUND_REQUIRES_PQ`] is off).
/// `Err`: refuse the connection.
pub fn admit_inbound(ciphertext: &[u8], is_webrtc: bool) -> ResultType<bool> {
    admit_inbound_with(INBOUND_REQUIRES_PQ, ciphertext, is_webrtc)
}

fn admit_inbound_with(required: bool, ciphertext: &[u8], is_webrtc: bool) -> ResultType<bool> {
    if is_webrtc {
        // A WebRTC channel is keyed by DTLS alone, which has no post-quantum exchange here.
        if required {
            bail!("refused: a WebRTC session has no post-quantum key exchange");
        }
        return Ok(false);
    }
    if ciphertext.is_empty() {
        if required {
            bail!(
                "refused: the controller offered no post-quantum key exchange \
                 (RustDesk and other clients without it cannot control this device)"
            );
        }
        return Ok(false);
    }
    Ok(true)
}

/// Both secrets, and what was exchanged to get the second, hashed into one key. Either secret
/// alone keeps the result unknown to someone who has the other.
fn combine(
    classic: &secretbox::Key,
    shared: &[u8],
    encapsulation_key: &[u8],
    ciphertext: &[u8],
) -> ResultType<secretbox::Key> {
    let failed = |_| anyhow::anyhow!("post-quantum key exchange: key derivation failed");
    let mut h = generichash::State::new(Some(secretbox::KEYBYTES), None).map_err(failed)?;
    for part in [
        COMBINE_CONTEXT,
        &classic.0[..],
        shared,
        encapsulation_key,
        ciphertext,
    ] {
        // Every part has a fixed length, so no two inputs hash the same stream.
        h.update(part).map_err(failed)?;
    }
    let mut key = [0u8; secretbox::KEYBYTES];
    key.copy_from_slice(h.finalize().map_err(failed)?.as_ref());
    Ok(secretbox::Key(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_reach_the_same_key_and_it_is_not_the_classic_one() {
        let classic = secretbox::gen_key();
        let device = Responder::new();
        assert_eq!(device.encapsulation_key().len(), ENCAPSULATION_KEY_LEN);
        let (ciphertext, controller_key) = initiate(&classic, device.encapsulation_key()).unwrap();
        assert_eq!(ciphertext.len(), CIPHERTEXT_LEN);
        let device_key = device.session_key(&classic, &ciphertext).unwrap();
        assert_eq!(controller_key, device_key);
        assert_ne!(controller_key, classic);
    }

    #[test]
    fn the_key_depends_on_both_secrets() {
        let classic = secretbox::gen_key();
        let device = Responder::new();
        let (ciphertext, key) = initiate(&classic, device.encapsulation_key()).unwrap();
        // Another classic key with the same ciphertext.
        let other = device.session_key(&secretbox::gen_key(), &ciphertext).unwrap();
        assert_ne!(key, other);
        // The same classic key with another encapsulation.
        let (_, again) = initiate(&classic, device.encapsulation_key()).unwrap();
        assert_ne!(key, again);
    }

    #[test]
    fn a_changed_ciphertext_gives_another_key() {
        let classic = secretbox::gen_key();
        let device = Responder::new();
        let (mut ciphertext, key) = initiate(&classic, device.encapsulation_key()).unwrap();
        ciphertext[0] ^= 1;
        // ML-KEM rejects implicitly: a key comes back, never the right one.
        let wrong = device.session_key(&classic, &ciphertext).unwrap();
        assert_ne!(key, wrong);
    }

    #[test]
    fn wrong_lengths_are_refused() {
        let classic = secretbox::gen_key();
        let device = Responder::new();
        assert!(initiate(&classic, &[0u8; 32]).is_err());
        assert!(device.session_key(&classic, &[0u8; 32]).is_err());
        assert!(device.session_key(&classic, &[]).is_err());
    }

    #[test]
    fn a_controller_without_post_quantum_exchange_is_refused() {
        // What a RustDesk controller sends: no ciphertext.
        assert!(admit_inbound(&[], false).is_err());
        // WebRTC has no post-quantum exchange, with or without a ciphertext.
        assert!(admit_inbound(&[], true).is_err());
        assert!(admit_inbound(&[0u8; CIPHERTEXT_LEN], true).is_err());
        // A SuperRemote controller.
        assert!(admit_inbound(&[0u8; CIPHERTEXT_LEN], false).unwrap());
        assert!(INBOUND_REQUIRES_PQ);
    }

    #[test]
    fn with_the_requirement_off_a_classic_controller_runs_the_classic_exchange() {
        assert!(!admit_inbound_with(false, &[], false).unwrap());
        assert!(!admit_inbound_with(false, &[], true).unwrap());
        assert!(admit_inbound_with(false, &[0u8; CIPHERTEXT_LEN], false).unwrap());
    }

    #[test]
    fn a_device_without_a_key_offered_nothing() {
        assert!(!offered(&[]));
        assert!(offered(Responder::new().encapsulation_key()));
    }
}
