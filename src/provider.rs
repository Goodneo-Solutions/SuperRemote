//! SuperRemote: the device's and the controller's dealings with a sign-in provider — Superroute
//! (docs/DESIGN.md §4.2).
//!
//! A device registers with the provider (a pairing code claimed by a signed-in account, or the
//! SuperEdge on the same machine) and from then on is told two things it enforces by itself:
//! the key session grants are signed with, and whether it still takes a password from someone
//! who holds no grant. A controller that is signed in asks the provider for a grant and hands
//! it over in its login request; the device checks it here.
//!
//! What a device was told is kept in a file of its own beside the settings, not among the
//! options: an option can be set by whoever sits at the machine, and these are the owner's.

use hbb_common::{
    config::{self, Config},
    grant::{self, Claims},
    log,

    sodiumoxide::crypto::sign,
    tokio, ResultType,
};
use base::message_proto::{login_request, LoginRequest};
use serde_derive::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Mutex, RwLock},
    time::Duration,
};

/// The provider's API. An option, so that another provider or a test host can be named.
pub const OPTION_API: &str = "provider-api";
const DEFAULT_API: &str = "https://api.superroute.ca";
const STATE_FILE: &str = "SuperRemote_provider.toml";
const POLL_UNCLAIMED: Duration = Duration::from_secs(10);
const POLL_ACTIVE: Duration = Duration::from_secs(300);
const POLL_FAILED: Duration = Duration::from_secs(60);

pub const REFUSED_PASSWORD: &str =
    "This device is reached only by signed-in accounts its owner allows";

/// What the device keeps about its registration.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Minted once by this device: `srm-` and 32 lowercase letters or digits.
    #[serde(default)]
    pub device_uid: String,
    /// Handed over once by the provider after the device was bound.
    #[serde(default)]
    pub device_token: String,
    /// Bound to an owner at the provider.
    #[serde(default)]
    pub bound: bool,
    /// The owner lets the device take a password from someone without a grant.
    #[serde(default)]
    pub password_access: bool,
    /// The provider's ML-DSA-65 key for session grants, base64. Empty: no grant is accepted.
    #[serde(default)]
    pub grant_key: String,
    /// The provider's statement that the device is bound, which it shows the rendezvous server.
    /// Renewed with every poll.
    #[serde(default)]
    pub binding: String,
    /// The code to show while nobody has claimed the device. Not kept across restarts.
    #[serde(skip)]
    pub pairing_code: String,
}

lazy_static::lazy_static! {
    static ref STATE: RwLock<State> = RwLock::new(config::load_path(Config::path(STATE_FILE)));
    static ref USED: Mutex<grant::Used> = Default::default();
    /// Controller: the grants fetched for the devices about to be connected to, by device ID.
    static ref GRANTS: Mutex<HashMap<String, String>> = Default::default();
}

pub fn state() -> State {
    STATE.read().unwrap().clone()
}

/// Options the interface reads to show the device's registration. Shown only: nothing is
/// decided by them, so it does not matter that a person at the machine can change them.
pub const OPTION_SHOWN_PAIRING_CODE: &str = "provider-pairing-code";
pub const OPTION_SHOWN_BOUND: &str = "provider-bound";
/// Local options of the controller's interface: `provider-grant-<device id>` holds the grant it
/// fetched for the session it is about to open.
pub const LOCAL_OPTION_GRANT_PREFIX: &str = "provider-grant-";

fn show(new: &State) {
    for (key, value) in [
        (OPTION_SHOWN_PAIRING_CODE, new.pairing_code.clone()),
        (OPTION_SHOWN_BOUND, if new.bound { "Y".to_owned() } else { String::new() }),
    ] {
        if Config::get_option(key) != value {
            Config::set_option(key.to_owned(), value);
        }
    }
}

fn store(new: State) {
    show(&new);
    let mut state = STATE.write().unwrap();
    // A device that became bound, or stopped being, shows the rendezvous server so at once: it
    // registers its key again; so does one whose owner turned access with ID and password on
    // or off, which the server reads from the binding. A renewed binding goes with the next
    // registration by itself.
    if state.binding.is_empty() != new.binding.is_empty() || state.password_access != new.password_access {
        Config::set_key_confirmed(false);
    }
    if *state != new {
        let pairing_only = State { pairing_code: state.pairing_code.clone(), ..new.clone() } == *state;
        *state = new;
        if !pairing_only {
            if let Err(err) = config::store_path(Config::path(STATE_FILE), state.clone()) {
                log::error!("provider state not stored: {}", err);
            }
        }
    }
}

/// What a device does with a login request.
#[derive(Debug, PartialEq)]
pub enum Admission {
    /// A valid grant: the session opens for this account without a password.
    Granted(Claims),
    /// A help grant for the help session the device runs (docs/DESIGN.md §3.8): the person at
    /// the device accepts the connection by hand.
    Help(Claims),
    /// Refused, with what the controller is told.
    Refused(String),
    /// No grant, and the device takes a password as RustDesk does.
    Password,
}

/// The kind of session a login request asks for, as grants name it. A grant for the desktop
/// covers what full control covers (the screen, files, the camera view, a tunnel); a terminal
/// has a grant of its own.
pub fn purpose_of(lr: &LoginRequest) -> &'static str {
    match lr.union {
        Some(login_request::Union::Terminal(_)) => grant::PURPOSE_TERMINAL,
        _ => grant::PURPOSE_DESKTOP,
    }
}

/// The rule, apart from where its inputs come from.
pub fn decide(
    state: &State,
    used: &mut grant::Used,
    grant: &str,
    purpose: &str,
    remote_id: &str,
    device_key: &str,
    now: i64,
) -> Admission {
    if grant.is_empty() {
        // An unbound device is RustDesk's kind of device: ID and password (SRM4).
        return if state.bound && !state.password_access {
            Admission::Refused(REFUSED_PASSWORD.to_owned())
        } else {
            Admission::Password
        };
    }
    // A grant is honoured only by a device that is bound and knows its provider's key. It never
    // falls back to the password: whoever sends a grant is judged by it.
    if !state.bound || state.grant_key.is_empty() {
        return Admission::Refused("grant refused: this device takes no grants".to_owned());
    }
    let Ok(key) = crate::decode64(&state.grant_key) else {
        return Admission::Refused("grant refused: this device takes no grants".to_owned());
    };
    match grant::admit(grant, &key, remote_id, device_key, purpose, now) {
        Ok(claims) => {
            if used.first_use(&claims, now) {
                Admission::Granted(claims)
            } else {
                Admission::Refused("grant refused: already used".to_owned())
            }
        }
        Err(err) => Admission::Refused(err.to_string()),
    }
}

/// The device's answer to a login request.
pub fn admit_login(lr: &LoginRequest) -> Admission {
    // A help session's own grants first; any other grant and any other login as before.
    if let Some(answer) = crate::help::admit_login(&lr.provider_grant, lr.union.is_none()) {
        return answer;
    }
    decide(
        &state(),
        &mut USED.lock().unwrap(),
        &lr.provider_grant,
        purpose_of(lr),
        &Config::get_id(),
        &crate::encode64(Config::get_key_pair().1),
        hbb_common::get_time() / 1000,
    )
}

/// The rule for a grant to read a shared folder. `None`: it is no such grant, and the login is
/// judged as any other. Otherwise the code and the local id of the share the connection is let
/// in for, or the refusal. `shares`: whether this device has the share.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn decide_share(
    state: &State,
    used: &mut grant::Used,
    grant: &str,
    remote_id: &str,
    device_key: &str,
    now: i64,
    shares: impl FnOnce(&str, &str) -> bool,
) -> Option<Result<(String, String), String>> {
    if grant.is_empty() || !state.bound || state.grant_key.is_empty() {
        return None;
    }
    let key = crate::decode64(&state.grant_key).ok()?;
    let claims = grant::verify(grant, &key, now).ok()?;
    if claims.purpose != grant::PURPOSE_SHARE_READ {
        return None;
    }
    Some(
        match grant::admit(grant, &key, remote_id, device_key, grant::PURPOSE_SHARE_READ, now) {
            Err(err) => Err(err.to_string()),
            Ok(claims) if !used.first_use(&claims, now) => Err("grant refused: already used".to_owned()),
            Ok(claims) if !shares(&claims.share, &claims.root) => Err("share_unknown".to_owned()),
            Ok(claims) => Ok((claims.share, claims.root)),
        },
    )
}

/// The device's answer to a login that may be the provider's share reader (SRM41).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn admit_share(grant: &str) -> Option<Result<(String, String), String>> {
    decide_share(
        &state(),
        &mut USED.lock().unwrap(),
        grant,
        &Config::get_id(),
        &crate::encode64(Config::get_key_pair().1),
        hbb_common::get_time() / 1000,
        |code, local_id| crate::shares::find(code, local_id).is_some(),
    )
}

// --- controller ---

/// Keeps the grant the provider gave for a device until the login request to it is made.
pub fn set_grant(remote_id: &str, grant: String) {
    GRANTS.lock().unwrap().insert(remote_id.to_owned(), grant);
}

/// The grant for a device, left where it is: the rendezvous server is shown it before the
/// device is.
pub fn peek_grant(remote_id: &str) -> String {
    if let Some(grant) = GRANTS.lock().unwrap().get(remote_id) {
        return grant.clone();
    }
    config::LocalConfig::get_option(&format!("{LOCAL_OPTION_GRANT_PREFIX}{remote_id}"))
}

/// The grant for a device, once: a grant opens one session. The interface leaves it in a local
/// option (it runs in another window, at times another process, than the session).
pub fn take_grant(remote_id: &str) -> String {
    if let Some(grant) = GRANTS.lock().unwrap().remove(remote_id) {
        return grant;
    }
    let key = format!("{LOCAL_OPTION_GRANT_PREFIX}{remote_id}");
    let grant = config::LocalConfig::get_option(&key);
    if !grant.is_empty() {
        config::LocalConfig::set_option(key, String::new());
    }
    grant
}

// --- the device's registration poll ---

pub fn api() -> String {
    let api = Config::get_option(OPTION_API);
    if api.is_empty() { DEFAULT_API.to_owned() } else { api.trim_end_matches('/').to_owned() }
}

fn new_uid() -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let bytes = hbb_common::sodiumoxide::randombytes::randombytes(32);
    let tail: String = bytes.iter().map(|b| CHARS[*b as usize % CHARS.len()] as char).collect();
    format!("srm-{tail}")
}

/// What the device says of itself, with the proof that it holds its key.
pub fn poll_body(uid: &str, remote_id: &str, key_pair: &(Vec<u8>, Vec<u8>), now: i64) -> String {
    let mut body = serde_json::json!({
        "id": remote_id,
        "public_key": crate::encode64(&key_pair.1),
        "version": crate::VERSION,
        "platform": std::env::consts::OS,
        "name": crate::common::hostname(),
    });
    if let Some(sk) = sign::SecretKey::from_slice(&key_pair.0) {
        let proof = sign::sign_detached(format!("superremote-register-v1\n{uid}\n{now}").as_bytes(), &sk);
        body["proof_ts"] = now.into();
        body["proof"] = crate::encode64(proof.as_ref()).into();
    }
    body.to_string()
}

/// The state after one answer of the provider. `None`: the answer changes nothing.
pub fn apply_answer(old: &State, answer: &str) -> Option<State> {
    let v: serde_json::Value = serde_json::from_str(answer).ok()?;
    let mut new = old.clone();
    match v.get("status")?.as_str()? {
        "unclaimed" => {
            new.bound = false;
            new.password_access = false;
            new.device_token.clear();
            new.binding.clear();
            new.pairing_code = v.get("pairing_code")?.as_str()?.to_owned();
        }
        "active" => {
            new.bound = true;
            new.pairing_code.clear();
            new.password_access = v.get("password_access_allowed").and_then(|x| x.as_bool()).unwrap_or(false);
            if let Some(token) = v.get("device_token").and_then(|x| x.as_str()) {
                new.device_token = token.to_owned();
            }
            new.binding = v.get("binding").and_then(|x| x.as_str()).unwrap_or_default().to_owned();
            // A provider without a grant key says null: grants stop being accepted.
            new.grant_key = v
                .get("grant_key")
                .and_then(|k| k.get("public_key"))
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_owned();
        }
        // Bound at the provider, and this device does not hold the token (it lost its state, or
        // someone else asks with its uid): it stays as it is and is told nothing.
        _ => return None,
    }
    Some(new)
}

async fn poll_once() -> ResultType<()> {
    let mut current = state();
    if current.device_uid.is_empty() {
        current.device_uid = new_uid();
        store(current.clone());
    }
    let remote_id = Config::get_id();
    let body = poll_body(&current.device_uid, &remote_id, &Config::get_key_pair(), hbb_common::get_time() / 1000);
    let url = format!("{}/api/v1/remote-devices/register/{}", api(), current.device_uid);
    let header = if current.device_token.is_empty() {
        String::new()
    } else {
        format!("X-Device-Token: {}", current.device_token)
    };
    let answer = crate::post_request(url, body, &header).await?;
    if let Some(new) = apply_answer(&current, &answer) {
        if new.bound != current.bound {
            log::info!("provider: this device is {}", if new.bound { "bound" } else { "not bound" });
        }
        store(new);
    }
    Ok(())
}

/// Runs for as long as the device service does.
pub async fn run() {
    loop {
        let wait = match poll_once().await {
            Ok(()) if state().bound => POLL_ACTIVE,
            Ok(()) => POLL_UNCLAIMED,
            Err(err) => {
                log::debug!("provider poll failed: {}", err);
                POLL_FAILED
            }
        };
        tokio::time::sleep(wait).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::sodiumoxide::base64;

    const VECTOR: &str = include_str!("../libs/hbb_common/src/testdata/superroute_grant.json");
    const NOW: i64 = 1796414400 + 5;
    const ID: &str = "555000111";
    const KEY: &str = "ZGV2aWNlLXB1YmxpYy1rZXk=";

    fn vector() -> (String, String) {
        let v: serde_json::Value = serde_json::from_str(VECTOR).unwrap();
        (v["public_key"].as_str().unwrap().to_owned(), v["grant"].as_str().unwrap().to_owned())
    }

    fn bound(password_access: bool) -> State {
        State { bound: true, password_access, grant_key: vector().0, ..Default::default() }
    }

    fn ask(state: &State, grant: &str, purpose: &str) -> Admission {
        decide(state, &mut grant::Used::default(), grant, purpose, ID, KEY, NOW)
    }

    #[test]
    fn an_unbound_device_takes_a_password_as_rustdesk_does() {
        assert_eq!(ask(&State::default(), "", grant::PURPOSE_DESKTOP), Admission::Password);
    }

    #[test]
    fn a_bound_device_takes_a_password_only_where_its_owner_allows() {
        assert_eq!(
            ask(&bound(false), "", grant::PURPOSE_DESKTOP),
            Admission::Refused(REFUSED_PASSWORD.to_owned())
        );
        assert_eq!(ask(&bound(true), "", grant::PURPOSE_DESKTOP), Admission::Password);
    }

    #[test]
    fn a_grant_opens_the_session_it_names_once() {
        let grant = vector().1;
        let mut used = grant::Used::default();
        let state = bound(false);
        let first = decide(&state, &mut used, &grant, grant::PURPOSE_DESKTOP, ID, KEY, NOW);
        let Admission::Granted(claims) = first else { panic!("{first:?}") };
        assert_eq!((claims.account_id, claims.account_name.as_str()), (2, "Dana Müller"));
        assert_eq!(
            decide(&state, &mut used, &grant, grant::PURPOSE_DESKTOP, ID, KEY, NOW + 1),
            Admission::Refused("grant refused: already used".to_owned())
        );
    }

    #[test]
    fn a_grant_that_does_not_fit_is_refused_and_never_falls_back_to_the_password() {
        let grant = vector().1;
        // Also where a password would be taken: whoever sends a grant is judged by it.
        for state in [bound(false), bound(true)] {
            for (id, key, purpose, now) in [
                ("555000112", KEY, grant::PURPOSE_DESKTOP, NOW),
                (ID, "b3RoZXI=", grant::PURPOSE_DESKTOP, NOW),
                (ID, KEY, grant::PURPOSE_TERMINAL, NOW),
                (ID, KEY, grant::PURPOSE_DESKTOP, NOW + 3600),
            ] {
                let answer = decide(&state, &mut grant::Used::default(), &grant, purpose, id, key, now);
                assert!(matches!(&answer, Admission::Refused(m) if m.starts_with("grant refused")), "{answer:?}");
            }
            assert!(matches!(ask(&state, "srg1.x.y", grant::PURPOSE_DESKTOP), Admission::Refused(_)));
        }
    }

    #[test]
    fn a_share_read_grant_is_for_one_share_once_and_for_no_session() {
        const SEED: [u8; 32] = [7u8; 32];
        let grant_for = |purpose: &str, share: &str, id: &str| {
            grant::testing::grant(&SEED, &serde_json::json!({
                "v": 1, "jti": "s-1", "device_id": 15, "remote_id": id, "device_key": KEY, "sub": 9,
                "name": "Ana", "purpose": purpose, "share": share, "root": "r1", "iat": NOW - 5, "exp": NOW + 115}))
        };
        let ours = |code: &str, local_id: &str| (code, local_id) == ("rfs_a", "r1");
        let ask_share = |state: &State, used: &mut grant::Used, grant: &str| decide_share(state, used, grant, ID, KEY, NOW, ours);
        let state = bound(false);
        let grant = grant_for("share_read", "rfs_a", ID);
        let mut used = grant::Used::default();
        assert_eq!(ask_share(&state, &mut used, &grant), Some(Ok(("rfs_a".to_owned(), "r1".to_owned()))));
        assert_eq!(ask_share(&state, &mut used, &grant), Some(Err("grant refused: already used".to_owned())));
        // Another share, another device.
        let fresh = || grant::Used::default();
        assert_eq!(ask_share(&state, &mut fresh(), &grant_for("share_read", "rfs_b", ID)), Some(Err("share_unknown".to_owned())));
        assert!(matches!(ask_share(&state, &mut fresh(), &grant_for("share_read", "rfs_a", "555000112")), Some(Err(_))));
        // It opens no session, and a session's grant opens no share.
        for purpose in [grant::PURPOSE_DESKTOP, grant::PURPOSE_TERMINAL] {
            assert!(matches!(ask(&state, &grant, purpose), Admission::Refused(_)));
            assert_eq!(ask_share(&state, &mut fresh(), &grant_for(purpose, "rfs_a", ID)), None);
        }
        assert_eq!(ask_share(&State::default(), &mut fresh(), &grant), None);
        assert_eq!(ask_share(&state, &mut fresh(), ""), None);
    }

    #[test]
    fn a_device_without_a_provider_key_takes_no_grant() {
        let grant = vector().1;
        for state in [
            State::default(),
            State { bound: true, ..Default::default() },
            State { bound: false, grant_key: vector().0, ..Default::default() },
            State { bound: true, grant_key: "not base64 !".to_owned(), ..Default::default() },
        ] {
            assert_eq!(
                ask(&state, &grant, grant::PURPOSE_DESKTOP),
                Admission::Refused("grant refused: this device takes no grants".to_owned())
            );
        }
    }

    #[test]
    fn a_terminal_login_asks_for_a_terminal_grant() {
        let mut lr = LoginRequest::new();
        assert_eq!(purpose_of(&lr), grant::PURPOSE_DESKTOP);
        lr.set_file_transfer(Default::default());
        assert_eq!(purpose_of(&lr), grant::PURPOSE_DESKTOP);
        lr.set_terminal(Default::default());
        assert_eq!(purpose_of(&lr), grant::PURPOSE_TERMINAL);
    }

    #[test]
    fn the_provider_s_answers_set_what_the_device_enforces() {
        let fresh = State { device_uid: "srm-x".to_owned(), ..Default::default() };
        let unclaimed = apply_answer(&fresh, r#"{"result":true,"status":"unclaimed","pairing_code":"K7M2QX9D","expires_in":900}"#).unwrap();
        assert_eq!((unclaimed.bound, unclaimed.pairing_code.as_str()), (false, "K7M2QX9D"));

        let active = apply_answer(&unclaimed, r#"{"result":true,"status":"active","device_id":15,"device_token":"tok","password_access_allowed":false,"binding":"srb1.a.b","grant_key":{"alg":"ML-DSA-65","key_id":"k","public_key":"cHVi"}}"#).unwrap();
        assert!(active.bound && !active.password_access);
        assert_eq!((active.device_token.as_str(), active.grant_key.as_str(), active.pairing_code.as_str()), ("tok", "cHVi", ""));
        assert_eq!(active.binding, "srb1.a.b");

        // Later answers carry no token: it is kept. The owner turned password access on; the key is gone.
        let later = apply_answer(&active, r#"{"result":true,"status":"active","device_token":null,"password_access_allowed":true,"grant_key":null}"#).unwrap();
        assert_eq!(later.device_token, "tok");
        assert!(later.password_access && later.grant_key.is_empty());

        // Unbound by its owner: a new code, the token worth nothing, and a password is taken again.
        let again = apply_answer(&later, r#"{"result":true,"status":"unclaimed","pairing_code":"NEWCODE2"}"#).unwrap();
        assert!(!again.bound && again.device_token.is_empty() && again.binding.is_empty());
        assert_eq!(ask(&again, "", grant::PURPOSE_DESKTOP), Admission::Password);

        // Told nothing: nothing changes.
        for answer in [r#"{"result":true,"status":"registered_elsewhere"}"#, "", "not json", r#"{"status":"unclaimed"}"#] {
            assert_eq!(apply_answer(&active, answer), None, "{answer}");
        }
    }

    #[test]
    fn the_poll_proves_the_device_holds_its_key() {
        let (pk, sk) = sign::gen_keypair();
        let body: serde_json::Value =
            serde_json::from_str(&poll_body("srm-abc", ID, &(sk.0.to_vec(), pk.0.to_vec()), 1796414400)).unwrap();
        assert_eq!(body["id"], ID);
        assert_eq!(body["public_key"], crate::encode64(pk.0));
        assert_eq!(body["proof_ts"], 1796414400);
        let proof = base64::decode(body["proof"].as_str().unwrap(), base64::Variant::Original).unwrap();
        let proof = sign::Signature::from_bytes(&proof).unwrap();
        assert!(sign::verify_detached(&proof, b"superremote-register-v1\nsrm-abc\n1796414400", &pk));
        assert!(!sign::verify_detached(&proof, b"superremote-register-v1\nsrm-abd\n1796414400", &pk));
    }

    #[test]
    fn a_device_uid_has_the_form_the_provider_takes() {
        let uid = new_uid();
        assert_eq!(uid.len(), 36);
        assert!(uid.starts_with("srm-"));
        assert!(uid[4..].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        assert_ne!(uid, new_uid());
    }

    #[test]
    fn a_grant_is_handed_to_one_login() {
        set_grant("987", "srg1.a.b".to_owned());
        // The rendezvous server is shown it first, without using it up.
        assert_eq!(peek_grant("987"), "srg1.a.b");
        assert_eq!(take_grant("987"), "srg1.a.b");
        assert_eq!(take_grant("987"), "");
    }
}
