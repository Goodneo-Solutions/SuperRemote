//! SuperRemote: ML-DSA-65 identities of devices and servers (docs/DESIGN.md SRM7, §5.4).
//!
//! The key exchanges keep a session secret from a later quantum computer (`pq_kx`), but what
//! says *whose* keys were exchanged was an Ed25519 signature alone: the server's on its offer
//! and on its word for a device's key, the device's on its identity message. Someone who can
//! forge Ed25519 could stand between the two ends. Each of those signatures now has an
//! ML-DSA-65 one beside it.
//!
//! The ML-DSA-65 key is not a second key to keep: its seed is derived from the seed of the
//! Ed25519 key the device or server already has. A quantum computer that works the Ed25519
//! private scalar out of the public key does not get that seed (the scalar is a hash of it), so
//! the derived key is as unknown to it as a key made apart; and a device or server gets its
//! post-quantum identity without a new file, a new setting or a registration of its own.
//!
//! Signatures are pure ML-DSA-65 with an empty context over a domain line followed by the
//! message, as the provider's grants are (`grant`).

use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa65, Seed, Signature, SigningKey, VerifyingKey};
use sodiumoxide::crypto::{generichash, sign};
use std::convert::TryFrom;
use std::sync::{Arc, Mutex};

/// Length of an ML-DSA-65 public key.
pub const PUBLIC_KEY_LEN: usize = 1952;
/// Length of an ML-DSA-65 signature.
pub const SIGNATURE_LEN: usize = 3309;
/// Length of a pin: the hash of a public key, by which a client knows a server's.
pub const PIN_LEN: usize = 32;

/// A device signs its identity message of one connection.
pub const DEVICE_IDENTITY_DOMAIN: &[u8] = b"superremote-device-identity-v1\n";
/// A server signs its key exchange offer of one connection.
pub const SERVER_KX_DOMAIN: &[u8] = b"superremote-server-kx-v1\n";

const SEED_CONTEXT: &[u8] = b"superremote-mldsa65-from-ed25519-v1";
const PIN_CONTEXT: &[u8] = b"superremote-mldsa65-pin-v1";

/// The ML-DSA-65 identity that belongs to an Ed25519 key.
pub struct Identity {
    key: SigningKey<MlDsa65>,
    public: Vec<u8>,
}

impl Identity {
    /// From an Ed25519 secret key as libsodium keeps it: the seed, then the public key.
    pub fn from_ed25519(secret_key: &[u8]) -> Option<Self> {
        if secret_key.len() != sign::SECRETKEYBYTES {
            return None;
        }
        let derived =
            generichash::hash(&secret_key[..sign::SEEDBYTES], Some(32), Some(SEED_CONTEXT)).ok()?;
        let seed = Seed::try_from(derived.as_ref()).ok()?;
        let key = SigningKey::<MlDsa65>::from_seed(&seed);
        let public = key.expanded_key().verifying_key().encode().to_vec();
        Some(Self { key, public })
    }

    /// As [`Identity::from_ed25519`], kept: a device signs with one key for as long as it runs,
    /// a server with one key on every connection.
    pub fn cached(secret_key: &[u8]) -> Option<Arc<Self>> {
        static LAST: Mutex<Option<(Vec<u8>, Arc<Identity>)>> = Mutex::new(None);
        let mut last = LAST.lock().ok()?;
        if let Some((of, identity)) = last.as_ref() {
            if of[..] == secret_key[..] {
                return Some(identity.clone());
            }
        }
        let identity = Arc::new(Self::from_ed25519(secret_key)?);
        *last = Some((secret_key.to_vec(), identity.clone()));
        Some(identity)
    }

    pub fn public_key(&self) -> &[u8] {
        &self.public
    }

    /// The signature of `message` under `domain`. Empty only if the signer fails, which a
    /// verifier takes as no signature.
    pub fn sign(&self, domain: &[u8], message: &[u8]) -> Vec<u8> {
        self.key
            .expanded_key()
            .sign_deterministic(&signed_bytes(domain, message), &[])
            .map(|s| s.encode().to_vec())
            .unwrap_or_default()
    }
}

/// Whether `signature` is `public_key`'s signature of `message` under `domain`.
pub fn verify(public_key: &[u8], domain: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = EncodedVerifyingKey::<MlDsa65>::try_from(public_key) else {
        return false;
    };
    let Some(signature) = EncodedSignature::<MlDsa65>::try_from(signature)
        .ok()
        .and_then(|s| Signature::<MlDsa65>::decode(&s))
    else {
        return false;
    };
    VerifyingKey::<MlDsa65>::decode(&key).verify_with_context(
        &signed_bytes(domain, message),
        &[],
        &signature,
    )
}

/// Whether the bytes can be an ML-DSA-65 public key.
pub fn is_public_key(bytes: &[u8]) -> bool {
    bytes.len() == PUBLIC_KEY_LEN
}

/// The pin of a public key: what an app is built with, or a person sets, to know a server's
/// post-quantum identity without carrying the whole key.
pub fn pin(public_key: &[u8]) -> Vec<u8> {
    generichash::hash(public_key, Some(PIN_LEN), Some(PIN_CONTEXT))
        .map(|d| d.as_ref().to_vec())
        .unwrap_or_default()
}

/// Whether `public_key` is the key a pin names.
pub fn pinned(wanted_pin: &[u8], public_key: &[u8]) -> bool {
    wanted_pin.len() == PIN_LEN
        && is_public_key(public_key)
        && sodiumoxide::utils::memcmp(wanted_pin, &pin(public_key))
}

fn signed_bytes(domain: &[u8], message: &[u8]) -> Vec<u8> {
    let mut signed = Vec::with_capacity(domain.len() + message.len());
    signed.extend_from_slice(domain);
    signed.extend_from_slice(message);
    signed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed25519() -> Vec<u8> {
        sign::gen_keypair().1 .0.to_vec()
    }

    #[test]
    fn a_signature_verifies_under_its_key_domain_and_message_only() {
        let identity = Identity::from_ed25519(&ed25519()).unwrap();
        assert_eq!(identity.public_key().len(), PUBLIC_KEY_LEN);
        let signature = identity.sign(DEVICE_IDENTITY_DOMAIN, b"message");
        assert_eq!(signature.len(), SIGNATURE_LEN);
        assert!(verify(identity.public_key(), DEVICE_IDENTITY_DOMAIN, b"message", &signature));
        assert!(!verify(identity.public_key(), DEVICE_IDENTITY_DOMAIN, b"massage", &signature));
        assert!(!verify(identity.public_key(), SERVER_KX_DOMAIN, b"message", &signature));
        let other = Identity::from_ed25519(&ed25519()).unwrap();
        assert!(!verify(other.public_key(), DEVICE_IDENTITY_DOMAIN, b"message", &signature));
        let mut changed = signature.clone();
        changed[100] ^= 1;
        assert!(!verify(identity.public_key(), DEVICE_IDENTITY_DOMAIN, b"message", &changed));
    }

    #[test]
    fn what_is_not_a_key_or_a_signature_verifies_nothing() {
        let identity = Identity::from_ed25519(&ed25519()).unwrap();
        let signature = identity.sign(SERVER_KX_DOMAIN, b"m");
        assert!(!verify(&[], SERVER_KX_DOMAIN, b"m", &signature));
        assert!(!verify(&identity.public_key()[..100], SERVER_KX_DOMAIN, b"m", &signature));
        assert!(!verify(identity.public_key(), SERVER_KX_DOMAIN, b"m", &[]));
        assert!(!verify(identity.public_key(), SERVER_KX_DOMAIN, b"m", &signature[..64]));
    }

    #[test]
    fn the_identity_follows_the_ed25519_key() {
        let sk = ed25519();
        let a = Identity::from_ed25519(&sk).unwrap();
        let b = Identity::from_ed25519(&sk).unwrap();
        assert_eq!(a.public_key(), b.public_key());
        assert_ne!(a.public_key(), Identity::from_ed25519(&ed25519()).unwrap().public_key());
        // The seed alone decides: the public half of the Ed25519 key is not read.
        let mut other_public_half = sk.clone();
        other_public_half[40] ^= 1;
        assert_eq!(
            a.public_key(),
            Identity::from_ed25519(&other_public_half).unwrap().public_key()
        );
        assert!(Identity::from_ed25519(&sk[..32]).is_none());
        assert!(Identity::from_ed25519(&[]).is_none());
    }

    #[test]
    fn the_kept_identity_is_the_one_of_the_key_asked_for() {
        let (first, second) = (ed25519(), ed25519());
        let a = Identity::cached(&first).unwrap();
        assert_eq!(a.public_key(), Identity::from_ed25519(&first).unwrap().public_key());
        let b = Identity::cached(&second).unwrap();
        assert_eq!(b.public_key(), Identity::from_ed25519(&second).unwrap().public_key());
        assert!(Identity::cached(&[1, 2, 3]).is_none());
    }

    #[test]
    fn a_pin_names_one_key() {
        let a = Identity::from_ed25519(&ed25519()).unwrap();
        let b = Identity::from_ed25519(&ed25519()).unwrap();
        let p = pin(a.public_key());
        assert_eq!(p.len(), PIN_LEN);
        assert!(pinned(&p, a.public_key()));
        assert!(!pinned(&p, b.public_key()));
        assert!(!pinned(&p[..16], a.public_key()));
        assert!(!pinned(&[], a.public_key()));
        assert!(!pinned(&p, &[]));
    }
}
