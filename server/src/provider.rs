//! SuperRemote: what the server enforces for a sign-in provider (docs/DESIGN.md §7.1).
//!
//! The server knows no accounts. It is told one provider's ML-DSA-65 public key and enforces
//! what that provider signs:
//!
//! * a device shows the provider's **binding** when it registers: it is bound to an owner;
//! * nobody finds a bound device, or is relayed to it, without a **grant** of the provider for
//!   that device and its key;
//! * a device that shows no binding belongs to nobody: it is found as RustDesk's devices are,
//!   and connects directly only — the relay is for devices with an owner (SRP15).
//!
//! The device checks the grant again itself. Without a provider key the server is RustDesk's.

use hbb_common::{
    grant, log,
    sodiumoxide::base64::{self, Variant},
};
use std::sync::RwLock;

/// The provider's key: base64 of 1952 bytes, in the environment or after `--provider-key`.
pub const ENV_PROVIDER_KEY: &str = "SUPERREMOTE_PROVIDER_KEY";

lazy_static::lazy_static! {
    static ref PROVIDER_KEY: RwLock<Option<Vec<u8>>> = RwLock::new(None);
}

/// Reads the provider's key once at start. Says what the server will do.
pub fn init(arg: Option<&str>) {
    let text = arg
        .map(str::to_owned)
        .or_else(|| std::env::var(ENV_PROVIDER_KEY).ok())
        .unwrap_or_default();
    let key = base64::decode(text.trim(), Variant::Original)
        .ok()
        .filter(|k| !k.is_empty());
    match &key {
        Some(_) => log::info!(
            "provider key set: bound devices are reached only with a grant, unbound devices get no relay"
        ),
        None if text.trim().is_empty() => {
            log::info!("no provider key: every device is reached and relayed as on RustDesk's server")
        }
        None => log::error!("the provider key is not base64: it is ignored"),
    }
    *PROVIDER_KEY.write().unwrap() = key;
}

pub fn key() -> Option<Vec<u8>> {
    PROVIDER_KEY.read().unwrap().clone()
}

fn now() -> i64 {
    hbb_common::get_time() / 1000
}

/// Until when a registering device is bound: the expiry of a valid binding for this ID and
/// this public key, or 0.
pub fn bound_until(provider_key: Option<&[u8]>, binding: &str, id: &str, pk: &[u8], now: i64) -> i64 {
    let Some(provider_key) = provider_key else {
        return 0;
    };
    if binding.is_empty() {
        return 0;
    }
    match grant::verify_binding(binding, provider_key, now) {
        Ok(b) if b.remote_id == id && b.device_key == base64::encode(pk, Variant::Original) => {
            b.expires_at
        }
        Ok(_) => {
            log::warn!("binding shown by {} is for another device or key", id);
            0
        }
        Err(err) => {
            log::warn!("binding shown by {}: {}", id, err);
            0
        }
    }
}

/// Whether a controller is told where a device is.
pub fn may_reach(
    provider_key: Option<&[u8]>,
    bound_until: i64,
    grant: &str,
    id: &str,
    pk: &[u8],
    now: i64,
) -> bool {
    let Some(provider_key) = provider_key else {
        return true;
    };
    if bound_until <= now {
        return true;
    }
    // Any kind of session: what the grant is for is the device's to check.
    matches!(
        grant::verify(grant, provider_key, now),
        Ok(claims) if claims.remote_id == id
            && claims.device_key == base64::encode(pk, Variant::Original)
    )
}

/// Whether the relay carries a session to a device: only to a bound device, and then only
/// with a grant.
pub fn may_relay(
    provider_key: Option<&[u8]>,
    bound_until: i64,
    grant: &str,
    id: &str,
    pk: &[u8],
    now: i64,
) -> bool {
    match provider_key {
        None => true,
        Some(_) if bound_until <= now => false,
        Some(_) => may_reach(provider_key, bound_until, grant, id, pk, now),
    }
}

/// Whether a bound-or-not device may answer a relay at all (its own side of the pairing).
pub fn relays_at_all(provider_key: Option<&[u8]>, bound_until: i64, now: i64) -> bool {
    provider_key.is_none() || bound_until > now
}

// --- what the server tells the provider ---

/// Where the provider takes the server's reports, and the token the server proves itself with.
/// Without both, nothing is reported.
pub const ENV_PROVIDER_API: &str = "SUPERREMOTE_PROVIDER_API";
pub const ENV_SERVER_TOKEN: &str = "SUPERREMOTE_SERVER_TOKEN";

/// How a session granted by the provider was set up through this server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// The controller was told where the device is.
    Direct,
    /// The session was handed to the relay.
    Relay,
}

impl Path {
    fn name(self) -> &'static str {
        match self {
            Path::Direct => "direct",
            Path::Relay => "relay",
        }
    }
}

/// The grant a request for a bound device was let through with: its id, for the report.
/// `None`: the device is not bound, or no provider is set.
pub fn grant_id(
    provider_key: Option<&[u8]>,
    bound_until: i64,
    grant_text: &str,
    now: i64,
) -> Option<String> {
    let provider_key = provider_key?;
    if bound_until <= now {
        return None;
    }
    grant::verify(grant_text, provider_key, now).ok().map(|c| c.id)
}

/// The body of one report. No address of anyone is in it: the provider knows who asked for the
/// grant, and the server keeps what it sees of the network to itself.
pub fn report_body(grant_id: &str, remote_id: &str, path: Path, at: i64) -> String {
    serde_json::json!({ "v": 1, "grant_id": grant_id, "remote_id": remote_id, "path": path.name(), "at": at })
        .to_string()
}

/// Tells the provider that a granted session was set up. Never waits and never fails a session:
/// a report that does not arrive is logged and dropped.
pub fn report(bound_until: i64, grant_text: &str, remote_id: &str, path: Path) {
    let Some(grant_id) = grant_id(key().as_deref(), bound_until, grant_text, now()) else {
        return;
    };
    let (Ok(api), Ok(token)) = (std::env::var(ENV_PROVIDER_API), std::env::var(ENV_SERVER_TOKEN)) else {
        return;
    };
    if api.is_empty() || token.is_empty() {
        return;
    }
    let body = report_body(&grant_id, remote_id, path, now());
    hbb_common::tokio::spawn(async move {
        let url = format!("{}/api/v1/remote-devices/sessions/report", api.trim_end_matches('/'));
        let sent = async {
            reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(8))
                .build()?
                .post(url)
                .header("Content-Type", "application/json")
                .header("X-SuperRemote-Server-Token", token)
                .body(body)
                .send()
                .await?
                .error_for_status()
        };
        if let Err(err) = sent.await {
            log::warn!("session report not delivered: {}", err);
        }
    });
}

pub fn reach_now(bound_until: i64, grant: &str, id: &str, pk: &[u8]) -> bool {
    may_reach(key().as_deref(), bound_until, grant, id, pk, now())
}

pub fn relay_now(bound_until: i64, grant: &str, id: &str, pk: &[u8]) -> bool {
    may_relay(key().as_deref(), bound_until, grant, id, pk, now())
}

pub fn relays_at_all_now(bound_until: i64) -> bool {
    relays_at_all(key().as_deref(), bound_until, now())
}

pub fn bound_until_now(binding: &str, id: &str, pk: &[u8]) -> i64 {
    bound_until(key().as_deref(), binding, id, pk, now())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Statements made by Superroute's own signer with a test key (the seed of 32 bytes 0x07):
    // the grant of hbb_common's tests, and a binding for the same device.
    const VECTOR: &str = include_str!("../../libs/hbb_common/src/testdata/superroute_grant.json");
    const BINDING: &str = include_str!("../../libs/hbb_common/src/testdata/superroute_binding.json");
    const ID: &str = "555000111";
    const NOW: i64 = 1796414400 + 5;

    fn text(json: &str, key: &str) -> String {
        serde_json::from_str::<serde_json::Value>(json).unwrap()[key].as_str().unwrap().to_owned()
    }

    fn provider() -> Vec<u8> {
        base64::decode(text(VECTOR, "public_key"), Variant::Original).unwrap()
    }

    /// The device's public key, as the grant and the binding name it.
    fn pk() -> Vec<u8> {
        b"device-public-key".to_vec()
    }

    #[test]
    fn a_device_that_shows_its_binding_is_bound_until_it_expires() {
        let (key, binding) = (provider(), text(BINDING, "binding"));
        let until = bound_until(Some(&key), &binding, ID, &pk(), NOW);
        assert_eq!(until, 1796414400 + 86400);
        // Another device's ID or key, no binding, a changed one, an expired one: not bound.
        assert_eq!(bound_until(Some(&key), &binding, "555000112", &pk(), NOW), 0);
        assert_eq!(bound_until(Some(&key), &binding, ID, b"another-key", NOW), 0);
        assert_eq!(bound_until(Some(&key), "", ID, &pk(), NOW), 0);
        assert_eq!(bound_until(Some(&key), &binding.replace("srb1.", "srb1.x"), ID, &pk(), NOW), 0);
        assert_eq!(bound_until(Some(&key), &binding, ID, &pk(), NOW + 86400 + 3600), 0);
        // A grant is not a binding.
        assert_eq!(bound_until(Some(&key), &text(VECTOR, "grant"), ID, &pk(), NOW), 0);
        // A server without a provider binds nothing.
        assert_eq!(bound_until(None, &binding, ID, &pk(), NOW), 0);
    }

    #[test]
    fn a_bound_device_is_found_only_with_a_grant_for_it() {
        let (key, grant) = (provider(), text(VECTOR, "grant"));
        let bound = NOW + 1000;
        assert!(may_reach(Some(&key), bound, &grant, ID, &pk(), NOW));
        assert!(!may_reach(Some(&key), bound, "", ID, &pk(), NOW));
        assert!(!may_reach(Some(&key), bound, &grant, "555000112", &pk(), NOW));
        assert!(!may_reach(Some(&key), bound, &grant, ID, b"another-key", NOW));
        assert!(!may_reach(Some(&key), NOW + 7200, &grant, ID, &pk(), NOW + 3600), "an expired grant");
        assert!(!may_reach(Some(&key), bound, &text(BINDING, "binding"), ID, &pk(), NOW), "a binding is not a grant");
    }

    #[test]
    fn a_device_that_belongs_to_nobody_is_found_and_never_relayed() {
        let key = provider();
        for unbound in [0, NOW - 1] {
            assert!(may_reach(Some(&key), unbound, "", ID, &pk(), NOW));
            assert!(!may_relay(Some(&key), unbound, "", ID, &pk(), NOW));
            assert!(!may_relay(Some(&key), unbound, &text(VECTOR, "grant"), ID, &pk(), NOW));
            assert!(!relays_at_all(Some(&key), unbound, NOW));
        }
    }

    #[test]
    fn the_relay_carries_a_bound_device_only_with_a_grant() {
        let (key, grant) = (provider(), text(VECTOR, "grant"));
        let bound = NOW + 1000;
        assert!(may_relay(Some(&key), bound, &grant, ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), bound, "", ID, &pk(), NOW));
        assert!(relays_at_all(Some(&key), bound, NOW));
    }

    #[test]
    fn a_report_names_the_grant_the_device_and_the_path_and_nobody_s_address() {
        let (key, grant) = (provider(), text(VECTOR, "grant"));
        let id = grant_id(Some(&key), NOW + 1000, &grant, NOW).unwrap();
        assert_eq!(id, "0b0e2d6e-3c1c-4d3e-9b62-5a0d6f0f2a11");
        let body: serde_json::Value =
            serde_json::from_str(&report_body(&id, ID, Path::Relay, NOW)).unwrap();
        assert_eq!(body, serde_json::json!({"v": 1, "grant_id": id, "remote_id": ID, "path": "relay", "at": NOW}));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&report_body(&id, ID, Path::Direct, NOW)).unwrap()["path"], "direct");
        // Nothing to report for a device that belongs to nobody, without a provider, or without a valid grant.
        assert_eq!(grant_id(Some(&key), 0, &grant, NOW), None);
        assert_eq!(grant_id(None, NOW + 1000, &grant, NOW), None);
        assert_eq!(grant_id(Some(&key), NOW + 1000, "", NOW), None);
    }

    #[test]
    fn without_a_provider_the_server_is_as_rustdesk_s() {
        for bound in [0, NOW + 1000] {
            assert!(may_reach(None, bound, "", ID, &pk(), NOW));
            assert!(may_relay(None, bound, "", ID, &pk(), NOW));
            assert!(relays_at_all(None, bound, NOW));
        }
    }
}
