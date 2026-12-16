//! SuperRemote: the signatures of the update list (docs/DESIGN.md SRM42, §3.13).
//!
//! The Superroute download center serves `update.json` and beside it `update.json.sig`. The
//! list is signed twice, with Ed25519 and with ML-DSA-65, and an app installs nothing unless
//! both signatures verify under the keys it was built with. As for devices and servers
//! (`pq_sign`), the ML-DSA-65 key is derived from the seed of the Ed25519 key: the release Mac
//! keeps one secret, and a quantum computer that works out the Ed25519 private scalar from the
//! public key still does not have that seed.
//!
//! Signature file (schema 2):
//! `{"schema_version":2,"key_id":"…","signatures":[{"algorithm":"ed25519","signature":"<b64>"},
//! {"algorithm":"ml-dsa-65","signature":"<b64>"}]}`.

use crate::pq_sign;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_derive::{Deserialize, Serialize};
use sodiumoxide::crypto::sign;

/// Both signatures are over this line followed by the list's bytes, exactly as served.
pub const UPDATE_DOMAIN: &[u8] = b"superremote-update-v1\n";
pub const SIGNATURE_SCHEMA_VERSION: u32 = 2;
pub const ED25519: &str = "ed25519";
pub const ML_DSA_65: &str = "ml-dsa-65";

/// A key an app trusts: one id, the Ed25519 public key and the ML-DSA-65 public key derived
/// from the same seed.
pub struct TrustedKey {
    pub key_id: &'static str,
    pub ed25519: [u8; 32],
    pub ml_dsa_65: &'static [u8],
}

#[derive(Serialize, Deserialize)]
struct SignatureFile {
    schema_version: u32,
    key_id: String,
    signatures: Vec<OneSignature>,
}

#[derive(Serialize, Deserialize)]
struct OneSignature {
    algorithm: String,
    signature: String,
}

/// The two public keys of a 32-byte seed: (Ed25519, ML-DSA-65).
pub fn public_keys(seed: &[u8; 32]) -> Option<([u8; 32], Vec<u8>)> {
    sodiumoxide::init().ok()?;
    let (public, secret) = sign::keypair_from_seed(&sign::Seed(*seed));
    let identity = pq_sign::Identity::from_ed25519(&secret.0)?;
    Some((public.0, identity.public_key().to_vec()))
}

/// The signature file of `list` under the key of `seed`, named `key_id`.
pub fn sign_list(seed: &[u8; 32], key_id: &str, list: &[u8]) -> Option<Vec<u8>> {
    sodiumoxide::init().ok()?;
    let (_, secret) = sign::keypair_from_seed(&sign::Seed(*seed));
    let identity = pq_sign::Identity::from_ed25519(&secret.0)?;
    let mut signed = UPDATE_DOMAIN.to_vec();
    signed.extend_from_slice(list);
    let ed = sign::sign_detached(&signed, &secret);
    let pq = identity.sign(UPDATE_DOMAIN, list);
    if pq.is_empty() {
        return None;
    }
    serde_json::to_vec_pretty(&SignatureFile {
        schema_version: SIGNATURE_SCHEMA_VERSION,
        key_id: key_id.to_owned(),
        signatures: vec![
            OneSignature { algorithm: ED25519.to_owned(), signature: STANDARD.encode(ed.to_bytes()) },
            OneSignature { algorithm: ML_DSA_65.to_owned(), signature: STANDARD.encode(pq) },
        ],
    })
    .ok()
}

/// The id of the trusted key whose two signatures of `list` the signature file carries, or why
/// not. Both signatures must be there, once each, and both must verify; nothing else may be in
/// the file.
pub fn verify_list(list: &[u8], signature_file: &[u8], trusted: &[TrustedKey]) -> Result<&'static str, String> {
    let file: SignatureFile =
        serde_json::from_slice(signature_file).map_err(|_| "invalid update signature JSON".to_owned())?;
    if file.schema_version != SIGNATURE_SCHEMA_VERSION {
        return Err("unsupported update signature schema version".to_owned());
    }
    let key = trusted
        .iter()
        .find(|k| k.key_id == file.key_id)
        .ok_or_else(|| "unsupported update signature key".to_owned())?;
    if file.signatures.len() != 2 {
        return Err("the update list needs exactly an Ed25519 and an ML-DSA-65 signature".to_owned());
    }
    let one = |algorithm: &str| -> Result<Vec<u8>, String> {
        let mut found = file.signatures.iter().filter(|s| s.algorithm == algorithm);
        let s = found.next().ok_or_else(|| format!("no {algorithm} signature"))?;
        if found.next().is_some() {
            return Err(format!("more than one {algorithm} signature"));
        }
        let bytes = STANDARD
            .decode(&s.signature)
            .map_err(|_| format!("invalid {algorithm} signature encoding"))?;
        if STANDARD.encode(&bytes) != s.signature {
            return Err(format!("invalid {algorithm} signature encoding"));
        }
        Ok(bytes)
    };
    let ed = one(ED25519)?;
    let pq = one(ML_DSA_65)?;

    sodiumoxide::init().map_err(|_| "failed to initialize sodiumoxide".to_owned())?;
    let ed = sign::Signature::from_bytes(&ed).map_err(|_| "invalid ed25519 signature".to_owned())?;
    let mut signed = UPDATE_DOMAIN.to_vec();
    signed.extend_from_slice(list);
    if !sign::verify_detached(&ed, &signed, &sign::PublicKey(key.ed25519)) {
        return Err("invalid ed25519 signature of the update list".to_owned());
    }
    if !pq_sign::verify(key.ml_dsa_65, UPDATE_DOMAIN, list, &pq) {
        return Err("invalid ml-dsa-65 signature of the update list".to_owned());
    }
    Ok(key.key_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted(seed: &[u8; 32], id: &'static str) -> TrustedKey {
        let (ed, pq) = public_keys(seed).unwrap();
        TrustedKey { key_id: id, ed25519: ed, ml_dsa_65: Box::leak(pq.into_boxed_slice()) }
    }

    #[test]
    fn a_list_signed_by_the_trusted_key_verifies() {
        let seed = [7u8; 32];
        let sig = sign_list(&seed, "k1", b"{\"version\":\"1.0.0\"}").unwrap();
        assert_eq!(verify_list(b"{\"version\":\"1.0.0\"}", &sig, &[trusted(&seed, "k1")]), Ok("k1"));
    }

    #[test]
    fn a_changed_list_another_key_or_a_missing_signature_is_refused() {
        let seed = [7u8; 32];
        let list = b"{\"version\":\"1.0.0\"}";
        let sig = sign_list(&seed, "k1", list).unwrap();
        let keys = [trusted(&seed, "k1")];
        assert!(verify_list(b"{\"version\":\"9.0.0\"}", &sig, &keys).is_err());
        assert!(verify_list(list, &sig, &[trusted(&[8u8; 32], "k1")]).is_err());
        assert!(verify_list(list, &sign_list(&seed, "k2", list).unwrap(), &keys).is_err());

        // One signature only, either one.
        let mut file: serde_json::Value = serde_json::from_slice(&sig).unwrap();
        for keep in [ED25519, ML_DSA_65] {
            let mut one = file.clone();
            one["signatures"].as_array_mut().unwrap().retain(|s| s["algorithm"] == keep);
            assert!(verify_list(list, &serde_json::to_vec(&one).unwrap(), &keys).is_err(), "{keep} alone");
        }
        // An ML-DSA signature of another key under the right id.
        let other = sign_list(&[8u8; 32], "k1", list).unwrap();
        let other: serde_json::Value = serde_json::from_slice(&other).unwrap();
        file["signatures"][1] = other["signatures"][1].clone();
        assert!(verify_list(list, &serde_json::to_vec(&file).unwrap(), &keys).is_err());
        // The schema of RustDesk's single signature.
        assert!(verify_list(list, br#"{"schema_version":1,"algorithm":"ed25519","key_id":"k1","signature":"AA=="}"#, &keys).is_err());
    }
}
