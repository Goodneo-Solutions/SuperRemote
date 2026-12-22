//! SuperRemote: session grants (docs/DESIGN.md §4.2).
//!
//! A grant is a provider's short-lived, signed statement that one signed-in account may open one
//! kind of session on one device. The controller gets it from the provider (Superroute) and
//! hands it to the device when it connects; the device checks it here, by itself: the
//! signature under the provider's ML-DSA-65 key, that the grant names this device and its key,
//! what it is for, that it has not expired and that it was not used before.
//!
//! Wire form: `srg1.<base64url payload>.<base64url signature>`, the signature over
//! `"superremote-grant-v1\n"` followed by the payload's bytes (pure ML-DSA-65, empty context).
//! The payload is JSON.

use crate::{bail, ResultType};
use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa65, Signature, VerifyingKey};
use sodiumoxide::base64;
use std::collections::HashMap;
use std::convert::TryFrom;

pub const PREFIX: &str = "srg1";
const DOMAIN: &[u8] = b"superremote-grant-v1\n";
/// A grant is a few hundred bytes of claims and a 3309-byte signature.
const MAX_LEN: usize = 8 * 1024;
/// How far the device's clock and the provider's may differ.
pub const CLOCK_SKEW_SECS: i64 = 60;
/// A provider never issues a grant that lives longer; one that claims to is refused.
pub const MAX_LIFETIME_SECS: i64 = 600;

pub const PURPOSE_DESKTOP: &str = "desktop";
pub const PURPOSE_TERMINAL: &str = "terminal";
/// A help session (docs/DESIGN.md §3.8): staff of a provider's client control a visitor's device
/// for one help request. The device takes it only while it runs a help session for that request.
pub const PURPOSE_HELP: &str = "help";
/// Reading one folder the device shares (docs/DESIGN.md §3.12). It opens no session: the device
/// answers what is in that folder and nothing else.
pub const PURPOSE_SHARE_READ: &str = "share_read";

/// What a grant says, after its signature was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claims {
    /// The grant's own id: one grant opens one session.
    pub id: String,
    /// The provider's id of the device.
    pub device_id: i64,
    /// The SuperRemote ID of the device the grant is for.
    pub remote_id: String,
    /// That device's public key, base64, as the provider knows it.
    pub device_key: String,
    /// The provider's id of the account, and its name for the device's screen and log.
    pub account_id: i64,
    pub account_name: String,
    pub purpose: String,
    pub issued_at: i64,
    pub expires_at: i64,
    /// The provider's id of the help request a `help` grant is for (claim `request`). Empty in
    /// every other grant.
    pub request: String,
    /// The provider's code of the shared folder a `share_read` grant is for, and the device's own
    /// name for it (claims `share` and `root`). Empty in every other grant.
    pub share: String,
    pub root: String,
}

/// Checks the form, the signature and the times of a grant. `now`: seconds since the epoch.
pub fn verify(grant: &str, provider_public_key: &[u8], now: i64) -> ResultType<Claims> {
    let v = open(grant, PREFIX, DOMAIN, provider_public_key)?;
    claims_of(&v, now)
}

/// The signed payload of a `<prefix>.<payload>.<signature>` statement of the provider, after its
/// signature under `domain` was checked.
fn open(
    grant: &str,
    wanted_prefix: &str,
    domain: &[u8],
    provider_public_key: &[u8],
) -> ResultType<serde_json::Value> {
    if grant.len() > MAX_LEN {
        bail!("grant refused: too long");
    }
    let mut parts = grant.split('.');
    let (Some(prefix), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        bail!("grant refused: not a grant");
    };
    if prefix != wanted_prefix {
        bail!("grant refused: unknown form");
    }
    let decode = |part: &str| base64::decode(part, base64::Variant::UrlSafeNoPadding);
    let (Ok(payload), Ok(signature)) = (decode(payload), decode(signature)) else {
        bail!("grant refused: not a grant");
    };

    // The signature first: nothing of an unsigned payload is read.
    let Ok(key) = EncodedVerifyingKey::<MlDsa65>::try_from(provider_public_key) else {
        bail!("grant refused: the provider's key is not an ML-DSA-65 key");
    };
    let Some(signature) = EncodedSignature::<MlDsa65>::try_from(&signature[..])
        .ok()
        .and_then(|s| Signature::<MlDsa65>::decode(&s))
    else {
        bail!("grant refused: invalid signature");
    };
    let mut signed = Vec::with_capacity(domain.len() + payload.len());
    signed.extend_from_slice(domain);
    signed.extend_from_slice(&payload);
    if !VerifyingKey::<MlDsa65>::decode(&key).verify_with_context(&signed, &[], &signature) {
        bail!("grant refused: invalid signature");
    }

    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&payload) else {
        bail!("grant refused: unreadable");
    };
    Ok(v)
}

fn claims_of(v: &serde_json::Value, now: i64) -> ResultType<Claims> {
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let number = |k: &str| v.get(k).and_then(|x| x.as_i64());
    if number("v") != Some(1) {
        bail!("grant refused: unknown version");
    }
    let (
        Some(id),
        Some(device_id),
        Some(remote_id),
        Some(device_key),
        Some(account_id),
        Some(purpose),
        Some(issued_at),
        Some(expires_at),
    ) = (
        text("jti"),
        number("device_id"),
        text("remote_id"),
        text("device_key"),
        number("sub"),
        text("purpose"),
        number("iat"),
        number("exp"),
    )
    else {
        bail!("grant refused: incomplete");
    };
    if id.is_empty() || remote_id.is_empty() || device_key.is_empty() {
        bail!("grant refused: incomplete");
    }
    if expires_at <= issued_at || expires_at - issued_at > MAX_LIFETIME_SECS {
        bail!("grant refused: invalid lifetime");
    }
    if issued_at > now + CLOCK_SKEW_SECS {
        bail!("grant refused: not valid yet");
    }
    if now > expires_at + CLOCK_SKEW_SECS {
        bail!("grant refused: expired");
    }
    Ok(Claims {
        id,
        device_id,
        remote_id,
        device_key,
        account_id,
        account_name: text("name").unwrap_or_default(),
        purpose,
        issued_at,
        expires_at,
        request: text("request").unwrap_or_default(),
        share: text("share").unwrap_or_default(),
        root: text("root").unwrap_or_default(),
    })
}

// --- the binding of a device, for the server ---

pub const BINDING_PREFIX: &str = "srb1";
const BINDING_DOMAIN: &[u8] = b"superremote-binding-v1\n";
/// A binding is renewed with every poll of the device; one that claims to live longer than
/// this is refused.
pub const MAX_BINDING_LIFETIME_SECS: i64 = 7 * 24 * 3600;

/// The provider's statement that a device is bound to an owner, which the device shows the
/// rendezvous server: the server then lets nobody find or relay to the device without a grant.
/// Wire form as a grant's, with the prefix `srb1` and the line "superremote-binding-v1".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub remote_id: String,
    /// The device's public key, base64.
    pub device_key: String,
    pub expires_at: i64,
    /// The owner lets the device be opened with its ID and password (`pw` in the payload):
    /// the server then finds and relays the device without a grant too.
    pub password_access: bool,
}

pub fn verify_binding(binding: &str, provider_public_key: &[u8], now: i64) -> ResultType<Binding> {
    let v = open(binding, BINDING_PREFIX, BINDING_DOMAIN, provider_public_key)?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let number = |k: &str| v.get(k).and_then(|x| x.as_i64());
    let (Some(1), Some(remote_id), Some(device_key), Some(issued_at), Some(expires_at)) =
        (number("v"), text("remote_id"), text("device_key"), number("iat"), number("exp"))
    else {
        bail!("binding refused: incomplete");
    };
    if remote_id.is_empty()
        || device_key.is_empty()
        || expires_at <= issued_at
        || expires_at - issued_at > MAX_BINDING_LIFETIME_SECS
    {
        bail!("binding refused: invalid");
    }
    if issued_at > now + CLOCK_SKEW_SECS || now > expires_at + CLOCK_SKEW_SECS {
        bail!("binding refused: not in its time");
    }
    let password_access = v.get("pw").and_then(|x| x.as_bool()).unwrap_or(false);
    Ok(Binding { remote_id, device_key, expires_at, password_access })
}

// --- a relay ticket, for a device that belongs to nobody ---

pub const TICKET_PREFIX: &str = "srt1";
const TICKET_DOMAIN: &[u8] = b"superremote-relay-ticket-v1\n";

/// The provider's statement that someone signed in with it may be relayed to a device that
/// belongs to nobody. It opens nothing on the device, which admits by its password or the
/// person at it: it only keeps the relay from carrying sessions of people nobody knows.
/// Wire form as a grant's, with the prefix `srt1` and the line "superremote-relay-ticket-v1".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub id: String,
    pub remote_id: String,
    pub expires_at: i64,
}

pub fn verify_ticket(ticket: &str, provider_public_key: &[u8], now: i64) -> ResultType<Ticket> {
    let v = open(ticket, TICKET_PREFIX, TICKET_DOMAIN, provider_public_key)?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let number = |k: &str| v.get(k).and_then(|x| x.as_i64());
    let (Some(1), Some(id), Some(remote_id), Some(issued_at), Some(expires_at)) =
        (number("v"), text("id"), text("remote_id"), number("iat"), number("exp"))
    else {
        bail!("ticket refused: incomplete");
    };
    if id.is_empty()
        || remote_id.is_empty()
        || expires_at <= issued_at
        || expires_at - issued_at > MAX_LIFETIME_SECS
    {
        bail!("ticket refused: invalid");
    }
    if issued_at > now + CLOCK_SKEW_SECS || now > expires_at + CLOCK_SKEW_SECS {
        bail!("ticket refused: not in its time");
    }
    Ok(Ticket { id, remote_id, expires_at })
}

/// Statements signed with a key made from a seed, for the tests of this crate and of the
/// server: a provider signs with its own code, nothing of the app or the server signs any.
#[doc(hidden)]
pub mod testing {
    use super::*;
    use ml_dsa::{Seed, SigningKey};

    fn key(seed: &[u8; 32]) -> SigningKey<MlDsa65> {
        SigningKey::<MlDsa65>::from_seed(&Seed::try_from(&seed[..]).unwrap())
    }

    pub fn public_key(seed: &[u8; 32]) -> Vec<u8> {
        key(seed).expanded_key().verifying_key().encode().to_vec()
    }

    fn statement(seed: &[u8; 32], prefix: &str, domain: &[u8], payload: &serde_json::Value) -> String {
        let payload = payload.to_string().into_bytes();
        let mut signed = domain.to_vec();
        signed.extend_from_slice(&payload);
        let signature = key(seed).expanded_key().sign_deterministic(&signed, &[]).unwrap().encode();
        let encode = |bytes: &[u8]| base64::encode(bytes, base64::Variant::UrlSafeNoPadding);
        format!("{}.{}.{}", prefix, encode(&payload), encode(&signature[..]))
    }

    pub fn binding(seed: &[u8; 32], payload: &serde_json::Value) -> String {
        statement(seed, BINDING_PREFIX, BINDING_DOMAIN, payload)
    }

    pub fn ticket(seed: &[u8; 32], payload: &serde_json::Value) -> String {
        statement(seed, TICKET_PREFIX, TICKET_DOMAIN, payload)
    }

    pub fn grant(seed: &[u8; 32], payload: &serde_json::Value) -> String {
        statement(seed, PREFIX, DOMAIN, payload)
    }
}

/// What a device asks of a grant before it opens a session: a valid grant, for this device and
/// its key, and for this kind of session. `device_key`: the device's public key, base64.
pub fn admit(
    grant: &str,
    provider_public_key: &[u8],
    remote_id: &str,
    device_key: &str,
    purpose: &str,
    now: i64,
) -> ResultType<Claims> {
    let claims = verify(grant, provider_public_key, now)?;
    if claims.remote_id != remote_id {
        bail!("grant refused: for another device");
    }
    // A device that has a new key since the provider last heard of it is not the device granted.
    if claims.device_key != device_key {
        bail!("grant refused: for another key of this device");
    }
    if claims.purpose != purpose {
        bail!(
            "grant refused: it is for a {} session, not a {} session",
            claims.purpose,
            purpose
        );
    }
    Ok(claims)
}

/// What a device running a help session asks of a grant: a valid `help` grant for this device
/// and its key, and for the help request the device claimed (`request`, never empty).
pub fn admit_help(
    grant: &str,
    provider_public_key: &[u8],
    remote_id: &str,
    device_key: &str,
    request: &str,
    now: i64,
) -> ResultType<Claims> {
    let claims = admit(grant, provider_public_key, remote_id, device_key, PURPOSE_HELP, now)?;
    if request.is_empty() || claims.request != request {
        bail!("grant refused: for another help request");
    }
    Ok(claims)
}

/// The grants a device has already opened a session with. One grant opens one session.
#[derive(Default)]
pub struct Used {
    until: HashMap<String, i64>,
}

impl Used {
    /// Records the grant as used. False when it was used before.
    pub fn first_use(&mut self, claims: &Claims, now: i64) -> bool {
        // A grant past its time is refused by `verify`, so it need not be remembered.
        self.until
            .retain(|_, expires_at| *expires_at + CLOCK_SKEW_SECS >= now);
        self.until
            .insert(claims.id.clone(), claims.expires_at)
            .is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A grant made by Superroute's own signer (PHP, OpenSSL) with a test key: what the two
    // sides agree on is checked against the other side's bytes, not against ourselves.
    const VECTOR: &str = include_str!("testdata/superroute_grant.json");
    const ISSUED: i64 = 1796414400;
    const DEVICE_KEY: &str = "ZGV2aWNlLXB1YmxpYy1rZXk=";

    fn vector() -> (Vec<u8>, String) {
        let v: serde_json::Value = serde_json::from_str(VECTOR).unwrap();
        let key = base64::decode(v["public_key"].as_str().unwrap(), base64::Variant::Original)
            .unwrap();
        (key, v["grant"].as_str().unwrap().to_owned())
    }

    fn refusal(r: ResultType<Claims>) -> String {
        r.unwrap_err().to_string()
    }

    #[test]
    fn a_grant_signed_by_superroute_is_read() {
        let (key, grant) = vector();
        let claims = verify(&grant, &key, ISSUED + 10).unwrap();
        assert_eq!(claims.id, "0b0e2d6e-3c1c-4d3e-9b62-5a0d6f0f2a11");
        assert_eq!(claims.device_id, 15);
        assert_eq!(claims.remote_id, "555000111");
        assert_eq!(claims.device_key, DEVICE_KEY);
        assert_eq!(claims.account_id, 2);
        assert_eq!(claims.account_name, "Dana Müller");
        assert_eq!(claims.purpose, PURPOSE_DESKTOP);
        assert_eq!((claims.issued_at, claims.expires_at), (ISSUED, ISSUED + 120));
    }

    #[test]
    fn a_grant_is_valid_only_in_its_time() {
        let (key, grant) = vector();
        assert!(verify(&grant, &key, ISSUED - CLOCK_SKEW_SECS).is_ok());
        assert!(refusal(verify(&grant, &key, ISSUED - CLOCK_SKEW_SECS - 1)).contains("not valid yet"));
        assert!(verify(&grant, &key, ISSUED + 120 + CLOCK_SKEW_SECS).is_ok());
        assert!(refusal(verify(&grant, &key, ISSUED + 120 + CLOCK_SKEW_SECS + 1)).contains("expired"));
    }

    #[test]
    fn a_changed_grant_is_refused() {
        let (key, grant) = vector();
        let parts: Vec<&str> = grant.split('.').collect();
        // Another payload under the same signature: an account that gives itself another device.
        let payload = base64::decode(parts[1], base64::Variant::UrlSafeNoPadding).unwrap();
        let forged = String::from_utf8(payload).unwrap().replace("555000111", "555000112");
        let forged = base64::encode(forged, base64::Variant::UrlSafeNoPadding);
        let changed = format!("{}.{}.{}", parts[0], forged, parts[2]);
        assert!(refusal(verify(&changed, &key, ISSUED)).contains("invalid signature"));
        // A changed signature.
        let mut signature = base64::decode(parts[2], base64::Variant::UrlSafeNoPadding).unwrap();
        signature[100] ^= 1;
        let signature = base64::encode(signature, base64::Variant::UrlSafeNoPadding);
        let changed = format!("{}.{}.{}", parts[0], parts[1], signature);
        assert!(refusal(verify(&changed, &key, ISSUED)).contains("invalid signature"));
        // Another provider's key.
        let mut other = key.clone();
        other[40] ^= 1;
        assert!(refusal(verify(&grant, &other, ISSUED)).contains("invalid signature"));
    }

    #[test]
    fn what_is_not_a_grant_is_refused() {
        let (key, grant) = vector();
        let parts: Vec<&str> = grant.split('.').collect();
        for bad in [
            String::new(),
            "srg1".to_owned(),
            "srg1.a".to_owned(),
            format!("srg2.{}.{}", parts[1], parts[2]),
            format!("{}.{}.{}.x", parts[0], parts[1], parts[2]),
            format!("{}.{}.{}", parts[0], parts[1], "AAAA"),
            format!("{}.{}.{}", parts[0], "***", parts[2]),
            "x".repeat(MAX_LEN + 1),
        ] {
            assert!(verify(&bad, &key, ISSUED).is_err(), "{}", &bad[..bad.len().min(40)]);
        }
        assert!(refusal(verify(&grant, &key[..100], ISSUED)).contains("not an ML-DSA-65 key"));
        assert!(refusal(verify(&grant, &[], ISSUED)).contains("not an ML-DSA-65 key"));
    }

    #[test]
    fn a_device_admits_only_a_grant_for_itself_its_key_and_the_session_asked() {
        let (key, grant) = vector();
        let now = ISSUED + 5;
        assert!(admit(&grant, &key, "555000111", DEVICE_KEY, PURPOSE_DESKTOP, now).is_ok());
        assert!(refusal(admit(&grant, &key, "555000112", DEVICE_KEY, PURPOSE_DESKTOP, now))
            .contains("another device"));
        assert!(refusal(admit(&grant, &key, "555000111", "b3RoZXI=", PURPOSE_DESKTOP, now))
            .contains("another key"));
        // A grant for the desktop opens no terminal, and the other way round.
        assert!(refusal(admit(&grant, &key, "555000111", DEVICE_KEY, PURPOSE_TERMINAL, now))
            .contains("desktop session, not a terminal session"));
    }

    #[test]
    fn a_grant_opens_one_session() {
        let (key, grant) = vector();
        let claims = verify(&grant, &key, ISSUED).unwrap();
        let mut used = Used::default();
        assert!(used.first_use(&claims, ISSUED));
        assert!(!used.first_use(&claims, ISSUED + 1));
        assert!(!used.first_use(&claims, ISSUED + 120 + CLOCK_SKEW_SECS));
        // Past its time it is forgotten: `verify` refuses it from then on.
        let other = Claims { id: "another".to_owned(), expires_at: ISSUED + 900, ..claims.clone() };
        assert!(used.first_use(&other, ISSUED + 120 + CLOCK_SKEW_SECS + 1));
        assert_eq!(used.until.len(), 1);
    }

    const SEED: [u8; 32] = [7u8; 32];

    #[test]
    fn a_binding_says_whether_the_owner_lets_the_password_in() {
        let (key, _) = vector();
        assert_eq!(testing::public_key(&SEED), key, "the test key is the vector's");
        let payload = |pw: Option<bool>| {
            let mut v = serde_json::json!({"v": 1, "remote_id": "555000111", "device_key": "a2V5", "iat": 1000, "exp": 2000});
            if let Some(pw) = pw {
                v["pw"] = pw.into();
            }
            testing::binding(&SEED, &v)
        };
        assert!(verify_binding(&payload(Some(true)), &key, 1500).unwrap().password_access);
        assert!(!verify_binding(&payload(Some(false)), &key, 1500).unwrap().password_access);
        // A binding of a provider that says nothing of it: the password is not let in.
        assert!(!verify_binding(&payload(None), &key, 1500).unwrap().password_access);
    }

    fn help_grant(request: &str, remote_id: &str, key: &str) -> String {
        testing::grant(&SEED, &serde_json::json!({
            "v": 1, "jti": "h-1", "device_id": 0, "remote_id": remote_id, "device_key": key,
            "sub": 9, "name": "Ana", "purpose": "help", "request": request, "iat": 1000, "exp": 1300}))
    }

    #[test]
    fn a_help_grant_opens_only_the_help_request_it_names_on_its_device() {
        let (key, desktop) = vector();
        let grant = help_grant("rh_abc", "555000111", DEVICE_KEY);
        let claims = admit_help(&grant, &key, "555000111", DEVICE_KEY, "rh_abc", 1100).unwrap();
        assert_eq!((claims.purpose.as_str(), claims.request.as_str(), claims.account_name.as_str()), ("help", "rh_abc", "Ana"));
        assert!(refusal(admit_help(&grant, &key, "555000111", DEVICE_KEY, "rh_other", 1100)).contains("another help request"));
        assert!(refusal(admit_help(&grant, &key, "555000111", DEVICE_KEY, "", 1100)).contains("another help request"));
        assert!(refusal(admit_help(&grant, &key, "555000112", DEVICE_KEY, "rh_abc", 1100)).contains("another device"));
        assert!(refusal(admit_help(&grant, &key, "555000111", "b3RoZXI=", "rh_abc", 1100)).contains("another key"));
        assert!(admit_help(&grant, &key, "555000111", DEVICE_KEY, "rh_abc", 1300 + CLOCK_SKEW_SECS + 1).is_err());
        assert!(admit_help(&grant, &testing::public_key(&[8u8; 32]), "555000111", DEVICE_KEY, "rh_abc", 1100).is_err());
        // A help grant opens no desktop or terminal session, and a desktop grant is no help grant.
        assert!(refusal(admit(&grant, &key, "555000111", DEVICE_KEY, PURPOSE_DESKTOP, 1100)).contains("help session"));
        assert!(refusal(admit_help(&desktop, &key, "555000111", DEVICE_KEY, "rh_abc", ISSUED + 5)).contains("desktop session"));
        // A grant without the claim names no request.
        assert_eq!(verify(&desktop, &key, ISSUED + 5).unwrap().request, "");
    }

    #[test]
    fn a_relay_ticket_is_read_in_its_time_and_is_nothing_else() {
        let (key, grant) = vector();
        let payload = serde_json::json!({"v": 1, "id": "t-1", "remote_id": "555000111", "iat": 1000, "exp": 1120});
        let ticket = testing::ticket(&SEED, &payload);
        let read = verify_ticket(&ticket, &key, 1060).unwrap();
        assert_eq!((read.id.as_str(), read.remote_id.as_str(), read.expires_at), ("t-1", "555000111", 1120));
        assert!(verify_ticket(&ticket, &key, 1120 + CLOCK_SKEW_SECS + 1).is_err());
        assert!(verify_ticket(&ticket, &key, 1000 - CLOCK_SKEW_SECS - 1).is_err());
        // A ticket is not a grant or a binding, and neither is a ticket.
        assert!(verify(&ticket, &key, 1060).is_err());
        assert!(verify_binding(&ticket, &key, 1060).is_err());
        assert!(verify_ticket(&grant, &key, 1796414400 + 5).is_err());
        assert!(verify_ticket(&testing::binding(&SEED, &payload), &key, 1060).is_err());
        // One that lives longer than a grant may, one without a device, a changed one.
        let long = serde_json::json!({"v": 1, "id": "t-1", "remote_id": "555000111", "iat": 1000, "exp": 1000 + MAX_LIFETIME_SECS + 1});
        assert!(verify_ticket(&testing::ticket(&SEED, &long), &key, 1060).is_err());
        let nobody = serde_json::json!({"v": 1, "id": "t-1", "remote_id": "", "iat": 1000, "exp": 1120});
        assert!(verify_ticket(&testing::ticket(&SEED, &nobody), &key, 1060).is_err());
        assert!(verify_ticket(&ticket.replace("srt1.", "srt1.x"), &key, 1060).is_err());
        assert!(verify_ticket(&ticket, &testing::public_key(&[8u8; 32]), 1060).is_err());
    }
}
