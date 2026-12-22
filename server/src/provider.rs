//! SuperRemote: what the server enforces for a sign-in provider (docs/DESIGN.md §7.1).
//!
//! The server knows no accounts. It is told one provider's ML-DSA-65 public key and enforces
//! what that provider signs:
//!
//! * a device shows the provider's **binding** when it registers: it is bound to an owner;
//! * nobody finds a bound device, or is relayed to it, without a **grant** of the provider for
//!   that device and its key — unless the binding says the owner lets the device be opened
//!   with its ID and password: then it is found and relayed as a device of RustDesk's is;
//! * a device that shows no binding belongs to nobody: it is found as RustDesk's devices are,
//!   and connects directly — the relay carries a session to it only for a controller that
//!   shows the provider's **relay ticket** for it (someone signed in with the provider), or a
//!   **help grant** for it and its key (staff answering a help request the device claimed,
//!   docs/DESIGN.md §3.8).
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
    bound(provider_key, binding, id, pk, now).0
}

/// As [`bound_until`], with whether the binding lets the device be opened with ID and password.
pub fn bound(provider_key: Option<&[u8]>, binding: &str, id: &str, pk: &[u8], now: i64) -> (i64, bool) {
    let Some(provider_key) = provider_key else {
        return (0, false);
    };
    if binding.is_empty() {
        return (0, false);
    }
    match grant::verify_binding(binding, provider_key, now) {
        Ok(b) if b.remote_id == id && b.device_key == base64::encode(pk, Variant::Original) => {
            (b.expires_at, b.password_access)
        }
        Ok(_) => {
            log::warn!("binding shown by {} is for another device or key", id);
            (0, false)
        }
        Err(err) => {
            log::warn!("binding shown by {}: {}", id, err);
            (0, false)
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

/// Whether the relay carries a session to a device: to a bound device with a grant, to a
/// device that belongs to nobody with a relay ticket for it or a help grant for it.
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
        Some(key) if bound_until <= now => {
            ticketed(key, grant, id, now) || help_granted(key, grant, id, pk, now)
        }
        Some(_) => may_reach(provider_key, bound_until, grant, id, pk, now),
    }
}

/// Whether the text is the provider's grant of a help session on this device and its key. A
/// device that belongs to nobody takes one only while it runs a help session for the grant's
/// request; it checks that itself.
fn help_granted(provider_key: &[u8], grant_text: &str, id: &str, pk: &[u8], now: i64) -> bool {
    matches!(
        grant::verify(grant_text, provider_key, now),
        Ok(claims) if claims.purpose == grant::PURPOSE_HELP
            && claims.remote_id == id
            && claims.device_key == base64::encode(pk, Variant::Original)
    )
}

/// Whether the text is the provider's relay ticket for this device.
fn ticketed(provider_key: &[u8], ticket: &str, id: &str, now: i64) -> bool {
    matches!(grant::verify_ticket(ticket, provider_key, now), Ok(t) if t.remote_id == id)
}

/// A device the owner lets be opened with ID and password is, for finding and relaying, a
/// device of a server without a provider: the rules above are asked without a provider key.
pub fn key_for<'a>(provider_key: Option<&'a [u8]>, bound_until: i64, password_access: bool, now: i64) -> Option<&'a [u8]> {
    if bound_until > now && password_access {
        None
    } else {
        provider_key
    }
}

/// For how long the relay answer of a device that belongs to nobody is passed on after a
/// controller showed a ticket for it.
pub const TICKETED_SECS: i64 = 30;

/// Whether a device may answer a relay at all (its own side of the pairing): a bound one, or
/// one a ticket was just shown for.
pub fn relays_at_all(provider_key: Option<&[u8]>, bound_until: i64, ticketed_until: i64, now: i64) -> bool {
    provider_key.is_none() || bound_until > now || ticketed_until >= now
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
/// For a device that belongs to nobody, only a help grant is reported. `None`: no grant to
/// report, or no provider is set.
pub fn grant_id(
    provider_key: Option<&[u8]>,
    bound_until: i64,
    grant_text: &str,
    now: i64,
) -> Option<String> {
    let provider_key = provider_key?;
    let claims = grant::verify(grant_text, provider_key, now).ok()?;
    // Reading a shared folder is no session; the provider keeps its own log of what was read.
    if claims.purpose == grant::PURPOSE_SHARE_READ {
        return None;
    }
    if bound_until <= now && claims.purpose != grant::PURPOSE_HELP {
        return None;
    }
    Some(claims.id)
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

pub fn reach_now(bound_until: i64, password_access: bool, grant: &str, id: &str, pk: &[u8]) -> bool {
    let key = key();
    may_reach(key_for(key.as_deref(), bound_until, password_access, now()), bound_until, grant, id, pk, now())
}

pub fn relay_now(bound_until: i64, password_access: bool, grant: &str, id: &str, pk: &[u8]) -> bool {
    let key = key();
    may_relay(key_for(key.as_deref(), bound_until, password_access, now()), bound_until, grant, id, pk, now())
}

/// Until when the relay answer of a device that belongs to nobody is passed on: set when a
/// controller is let through to it with a ticket. 0 for any other device.
pub fn ticketed_until_now(bound_until: i64) -> i64 {
    if key().is_some() && bound_until <= now() {
        now() + TICKETED_SECS
    } else {
        0
    }
}

pub fn relays_at_all_now(bound_until: i64, ticketed_until: i64) -> bool {
    relays_at_all(key().as_deref(), bound_until, ticketed_until, now())
}

pub fn bound_now(binding: &str, id: &str, pk: &[u8]) -> (i64, bool) {
    bound(key().as_deref(), binding, id, pk, now())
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
            assert!(!relays_at_all(Some(&key), unbound, 0, NOW));
            // Its relay answer is passed on only shortly after a ticket was shown for it.
            assert!(relays_at_all(Some(&key), unbound, NOW + TICKETED_SECS, NOW));
            assert!(!relays_at_all(Some(&key), unbound, NOW - 1, NOW));
        }
    }

    #[test]
    fn the_relay_carries_a_bound_device_only_with_a_grant() {
        let (key, grant) = (provider(), text(VECTOR, "grant"));
        let bound = NOW + 1000;
        assert!(may_relay(Some(&key), bound, &grant, ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), bound, "", ID, &pk(), NOW));
        assert!(relays_at_all(Some(&key), bound, 0, NOW));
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
            assert!(relays_at_all(None, bound, 0, NOW));
        }
    }

    const SEED: [u8; 32] = [7u8; 32];

    fn ticket_for(id: &str) -> String {
        grant::testing::ticket(&SEED, &serde_json::json!({"v": 1, "id": "t-1", "remote_id": id, "iat": NOW - 5, "exp": NOW + 115}))
    }

    #[test]
    fn a_device_that_belongs_to_nobody_is_relayed_with_a_ticket_for_it() {
        let key = provider();
        assert_eq!(grant::testing::public_key(&SEED), key);
        assert!(may_relay(Some(&key), 0, &ticket_for(ID), ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), 0, &ticket_for("555000112"), ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), 0, &ticket_for(ID), ID, &pk(), NOW + 3600), "an expired ticket");
        // A ticket opens nothing of a bound device: not where it is, not the relay.
        let bound = NOW + 1000;
        assert!(!may_reach(Some(&key), bound, &ticket_for(ID), ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), bound, &ticket_for(ID), ID, &pk(), NOW));
    }

    fn help_grant_for(id: &str, pk: &[u8]) -> String {
        grant::testing::grant(&SEED, &serde_json::json!({
            "v": 1, "jti": "h-1", "device_id": 0, "remote_id": id,
            "device_key": base64::encode(pk, Variant::Original), "sub": 9, "name": "Ana",
            "purpose": "help", "request": "rh_abc", "iat": NOW - 5, "exp": NOW + 115}))
    }

    #[test]
    fn a_device_that_belongs_to_nobody_is_relayed_with_a_help_grant_for_it() {
        let key = provider();
        let help = help_grant_for(ID, &pk());
        assert!(may_relay(Some(&key), 0, &help, ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), 0, &help_grant_for("555000112", &pk()), ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), 0, &help_grant_for(ID, b"another-key"), ID, &pk(), NOW));
        assert!(!may_relay(Some(&key), 0, &help, ID, &pk(), NOW + 3600), "an expired help grant");
        assert!(!may_relay(Some(&key), 0, &help.replace("srg1.", "srg1.x"), ID, &pk(), NOW));
        // Only a help grant: a desktop grant still carries nothing to a device of nobody.
        assert!(!may_relay(Some(&key), 0, &text(VECTOR, "grant"), ID, &pk(), NOW));
        // A bound device in a help session is reached with the help grant as with any grant.
        assert!(may_reach(Some(&key), NOW + 1000, &help, ID, &pk(), NOW));
        assert!(may_relay(Some(&key), NOW + 1000, &help, ID, &pk(), NOW));
        // Reported, for a device of nobody as for a bound one.
        assert_eq!(grant_id(Some(&key), 0, &help, NOW).as_deref(), Some("h-1"));
        assert_eq!(grant_id(Some(&key), 0, &ticket_for(ID), NOW), None);
    }

    #[test]
    fn a_share_read_grant_reaches_its_device_and_is_not_reported_as_a_session() {
        let key = provider();
        let share = grant::testing::grant(&SEED, &serde_json::json!({
            "v": 1, "jti": "s-1", "device_id": 15, "remote_id": ID,
            "device_key": base64::encode(pk(), Variant::Original), "sub": 9, "name": "Ana",
            "purpose": "share_read", "share": "rfs_abc", "root": "r1", "iat": NOW - 5, "exp": NOW + 115}));
        assert!(may_reach(Some(&key), NOW + 1000, &share, ID, &pk(), NOW));
        assert!(may_relay(Some(&key), NOW + 1000, &share, ID, &pk(), NOW));
        assert_eq!(grant_id(Some(&key), NOW + 1000, &share, NOW), None);
        // A device that belongs to nobody shares nothing.
        assert!(!may_relay(Some(&key), 0, &share, ID, &pk(), NOW));
    }

    #[test]
    fn a_bound_device_whose_owner_lets_the_password_in_is_found_and_relayed_without_a_grant() {
        let key = provider();
        let binding = |pw: bool| grant::testing::binding(&SEED, &serde_json::json!({
            "v": 1, "remote_id": ID, "device_key": base64::encode(pk(), Variant::Original), "iat": NOW - 5, "exp": NOW + 86400, "pw": pw}));
        let (until, password) = bound(Some(&key), &binding(true), ID, &pk(), NOW);
        assert!(until > NOW && password);
        let rules = key_for(Some(&key), until, password, NOW);
        assert!(may_reach(rules, until, "", ID, &pk(), NOW));
        assert!(may_relay(rules, until, "", ID, &pk(), NOW));
        // The owner's switch off, as every binding was before: a grant only.
        let (until, password) = bound(Some(&key), &binding(false), ID, &pk(), NOW);
        assert!(until > NOW && !password);
        let rules = key_for(Some(&key), until, password, NOW);
        assert!(!may_reach(rules, until, "", ID, &pk(), NOW));
        assert!(!may_relay(rules, until, "", ID, &pk(), NOW));
        // The switch says nothing once the binding has run out: the device is nobody's again.
        assert!(key_for(Some(&key), NOW - 1, true, NOW).is_some());
        assert_eq!(bound(None, &binding(true), ID, &pk(), NOW), (0, false));
    }
}
