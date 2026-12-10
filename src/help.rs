//! SuperRemote: help sessions in the app (docs/DESIGN.md §3.8, SRM35, phase 3).
//!
//! A visitor of a provider's client asks for full control: the provider's page hands them a
//! link `superremote://help/<request>?code=<code>&host=<host>`. The app reads it here, the
//! interface exchanges the one-time code with the provider at `host` for the provider's grant
//! key and a help grant naming this device, and the device then runs one attended help session:
//!
//! * the help session lives in memory only, in the process that answers connections; nothing of
//!   it is written anywhere, and it ends with its last connection, when the person at the device
//!   ends it, or when nobody came within [`WAIT_SECS`];
//! * it admits only a controller that shows a `help` grant of the same provider key for this
//!   device, its key and this request, once per grant, and only for the desktop;
//! * a device bound to an owner (SRM18) stays bound: its own rules go on as before for every
//!   other login;
//! * the person at the device still accepts the connection by hand (attended).
//!
//! Staff side: the remote ID a help grant is for, to connect to it.

use crate::provider::Admission;
use hbb_common::{
    grant::{self, Claims},
    log,
};
use std::sync::Mutex;

/// How long a claimed help session waits for staff to connect.
pub const WAIT_SECS: i64 = 600;
const MAX_ID: usize = 64;
const MAX_CODE: usize = 128;
const MAX_HOST: usize = 253;

/// A help link, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub request: String,
    pub code: String,
    /// The provider's host, as `name` or `name:port`, lower case. Its API is `https://<host>`.
    pub host: String,
}

impl Link {
    pub fn api(&self) -> String {
        format!("https://{}", self.host)
    }
}

fn token(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A host name with an optional port, nothing else: no user, path, query or scheme.
fn host_ok(host: &str) -> bool {
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    if let Some(port) = port {
        if !matches!(port.parse::<u16>(), Ok(p) if p > 0) || port.starts_with('0') {
            return false;
        }
    }
    !name.is_empty()
        && name.len() <= MAX_HOST
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Reads a help link. The refusal names what is wrong, for the log; the interface says only
/// that the link is not valid.
pub fn parse_link(link: &str) -> Result<Link, &'static str> {
    let link = link.trim();
    if link.len() > 2048 {
        return Err("too long");
    }
    let Ok(url) = url::Url::parse(link) else {
        return Err("not a link");
    };
    if !url.scheme().eq_ignore_ascii_case("superremote") || url.host_str() != Some("help") {
        return Err("not a help link");
    }
    if url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return Err("not a help link");
    }
    let request = url.path().strip_prefix('/').unwrap_or_default();
    if !token(request, 1, MAX_ID) {
        return Err("no request");
    }
    let (mut code, mut host) = (None, None);
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" if code.is_none() => code = Some(v.into_owned()),
            "host" if host.is_none() => host = Some(v.to_ascii_lowercase()),
            "code" | "host" => return Err("repeated parameter"),
            _ => {}
        }
    }
    let (Some(code), Some(host)) = (code, host) else {
        return Err("no code or host");
    };
    if !token(&code, 4, MAX_CODE) {
        return Err("no code");
    }
    if !host_ok(&host) {
        return Err("no host");
    }
    Ok(Link {
        request: request.to_owned(),
        code,
        host,
    })
}

/// The help session a device runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub request: String,
    pub host: String,
    /// The provider's ML-DSA-65 key the help grants are signed with.
    pub key: Vec<u8>,
    /// The staff the provider named, for the log.
    pub staff: Vec<String>,
    /// Until when the session waits for a connection while none is open.
    pub wait_until: i64,
    /// The help connections open now.
    pub connections: usize,
    /// A connection came: the session ends a while after the last one closed.
    pub connected: bool,
    /// After the last connection closed: until when the staff may connect again with a new grant.
    pub idle_until: i64,
}

/// How long a help session stays after its last connection closed, so a connection the staff's
/// browser lost can be opened again with a new one-time grant (2026-12-10).
pub const RECONNECT_GRACE_S: i64 = 120;

impl Session {
    fn alive(&self, now: i64) -> bool {
        self.connections > 0
            || (!self.connected && now <= self.wait_until)
            || (self.connected && now <= self.idle_until)
    }
}

/// What the interface hands the device after the provider answered the claim:
/// `{request, host, grant_key, grant, staff: [name]}`. The device checks the grant itself: it is
/// signed with that key, and names this device, its key and the request.
pub fn session_from(
    answer: &str,
    remote_id: &str,
    device_key: &str,
    now: i64,
) -> Result<Session, String> {
    let v: serde_json::Value =
        serde_json::from_str(answer).map_err(|_| "help: unreadable".to_owned())?;
    let text = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let (request, host, grant_key, grant_text) = (
        text("request"),
        text("host"),
        text("grant_key"),
        text("grant"),
    );
    if !token(&request, 1, MAX_ID) || !host_ok(&host) {
        return Err("help: no request or host".to_owned());
    }
    let key = crate::decode64(grant_key.trim()).map_err(|_| "help: no provider key".to_owned())?;
    grant::admit_help(&grant_text, &key, remote_id, device_key, &request, now)
        .map_err(|e| e.to_string())?;
    let staff = v
        .get("staff")
        .and_then(|s| s.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.as_str()
                        .or_else(|| x.get("name").and_then(|n| n.as_str()))
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(Session {
        request,
        host,
        key,
        staff,
        wait_until: now + WAIT_SECS,
        connections: 0,
        connected: false,
        idle_until: 0,
    })
}

/// The device's answer to a login request while a help session may be running. `None`: the
/// grant is no help grant of the session's provider, and the device's own rules decide.
pub fn decide(
    session: Option<&Session>,
    used: &mut grant::Used,
    grant_text: &str,
    desktop: bool,
    remote_id: &str,
    device_key: &str,
    now: i64,
) -> Option<Admission> {
    let session = session.filter(|s| s.alive(now))?;
    if grant_text.is_empty() {
        return None;
    }
    // A grant of another provider, or one of this provider for another purpose, is not ours.
    match grant::verify(grant_text, &session.key, now) {
        Ok(claims) if claims.purpose == grant::PURPOSE_HELP => {}
        _ => return None,
    }
    if !desktop {
        return Some(Admission::Refused(
            "grant refused: a help session opens the desktop only".to_owned(),
        ));
    }
    Some(
        match grant::admit_help(
            grant_text,
            &session.key,
            remote_id,
            device_key,
            &session.request,
            now,
        ) {
            Ok(claims) if used.first_use(&claims, now) => Admission::Help(claims),
            Ok(_) => Admission::Refused("grant refused: already used".to_owned()),
            Err(err) => Admission::Refused(err.to_string()),
        },
    )
}

lazy_static::lazy_static! {
    static ref SESSION: Mutex<Option<Session>> = Default::default();
    static ref USED: Mutex<grant::Used> = Default::default();
}

fn now() -> i64 {
    hbb_common::get_time() / 1000
}

fn this_device() -> (String, String) {
    (
        hbb_common::config::Config::get_id(),
        crate::encode64(hbb_common::config::Config::get_key_pair().1),
    )
}

/// Starts the help session the interface claimed, in the process that answers connections.
/// "" when it runs, else why not.
pub fn start(answer: &str) -> String {
    let (id, key) = this_device();
    match session_from(answer, &id, &key, now()) {
        Ok(session) => {
            log::info!(
                "help session for request {} of {} started, staff: {}",
                session.request,
                session.host,
                session.staff.join(", ")
            );
            *SESSION.lock().unwrap() = Some(session);
            String::new()
        }
        Err(err) => {
            log::warn!("help session not started: {}", err);
            err
        }
    }
}

/// Ends the help session, if one runs. Connections already in stay until they are closed.
pub fn end() {
    if let Some(s) = SESSION.lock().unwrap().take() {
        log::info!("help session for request {} ended", s.request);
    }
}

/// The device's help answer to a login request. `None`: not a help login.
pub fn admit_login(grant_text: &str, desktop: bool) -> Option<Admission> {
    let (id, key) = this_device();
    let mut session = SESSION.lock().unwrap();
    let answer = decide(
        session.as_ref(),
        &mut USED.lock().unwrap(),
        grant_text,
        desktop,
        &id,
        &key,
        now(),
    );
    if let (Some(Admission::Help(_)), Some(s)) = (&answer, session.as_mut()) {
        s.connections += 1;
        s.connected = true;
    }
    answer
}

/// The provider's host of the help session a connection was admitted to.
pub fn host_of(claims: &Claims) -> String {
    SESSION
        .lock()
        .unwrap()
        .as_ref()
        .filter(|s| s.request == claims.request)
        .map(|s| s.host.clone())
        .unwrap_or_default()
}

/// A help connection closed. With its last one the session waits [`RECONNECT_GRACE_S`] for the
/// staff to connect again (each time with a new one-time grant), then nothing reaches the device
/// through it.
pub fn disconnected(request: &str) {
    let mut session = SESSION.lock().unwrap();
    if let Some(s) = session.as_mut().filter(|s| s.request == request) {
        s.connections = s.connections.saturating_sub(1);
        if s.connections == 0 {
            s.idle_until = now() + RECONNECT_GRACE_S;
            log::info!(
                "help session for request {}: last connection closed, open for {} s more",
                request,
                RECONNECT_GRACE_S
            );
        }
    }
}

/// The remote ID a help grant names, read without checking it: the controller only needs to
/// know where to connect; the device checks the grant.
pub fn remote_id_of(grant_text: &str) -> String {
    let Some(payload) = grant_text.split('.').nth(1) else {
        return String::new();
    };
    hbb_common::sodiumoxide::base64::decode(
        payload,
        hbb_common::sodiumoxide::base64::Variant::UrlSafeNoPadding,
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    .and_then(|v| {
        v.get("remote_id")
            .and_then(|x| x.as_str())
            .map(str::to_owned)
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::grant::testing;

    const SEED: [u8; 32] = [7u8; 32];
    const ID: &str = "555000111";
    const KEY: &str = "ZGV2aWNlLXB1YmxpYy1rZXk=";
    const NOW: i64 = 1_800_000_000;

    fn help_grant(jti: &str, request: &str, purpose: &str) -> String {
        testing::grant(
            &SEED,
            &serde_json::json!({
            "v": 1, "jti": jti, "device_id": 0, "remote_id": ID, "device_key": KEY,
            "sub": 9, "name": "Ana", "purpose": purpose, "request": request,
            "iat": NOW - 5, "exp": NOW + 300}),
        )
    }

    fn answer(grant: &str) -> String {
        serde_json::json!({
            "request": "rh_abc", "host": "api.example.com",
            "grant_key": crate::encode64(testing::public_key(&SEED)),
            "grant": grant, "staff": [{"name": "Ana"}, "Bo"]})
        .to_string()
    }

    #[test]
    fn a_help_link_is_read_and_nothing_else_is() {
        let link =
            parse_link("superremote://help/rh_abc?code=K7Q2-9x&host=Api.Example.com").unwrap();
        assert_eq!(
            link,
            Link {
                request: "rh_abc".into(),
                code: "K7Q2-9x".into(),
                host: "api.example.com".into()
            }
        );
        assert_eq!(link.api(), "https://api.example.com");
        assert_eq!(
            parse_link("SUPERREMOTE://help/rh_1?host=h.example:8443&code=abcd")
                .unwrap()
                .host,
            "h.example:8443"
        );
        for bad in [
            "",
            "https://help/rh_abc?code=abcd&host=a.example",
            "superremote://connect/rh_abc?code=abcd&host=a.example",
            "superremote://help/?code=abcd&host=a.example",
            "superremote://help/rh_abc?host=a.example",
            "superremote://help/rh_abc?code=abcd",
            "superremote://help/rh_abc?code=ab&host=a.example",
            "superremote://help/rh/abc?code=abcd&host=a.example",
            "superremote://help/rh_abc?code=ab%20cd&host=a.example",
            "superremote://help/rh_abc?code=abcd&host=user@a.example",
            "superremote://help/rh_abc?code=abcd&host=a.example/path",
            "superremote://help/rh_abc?code=abcd&host=https://a.example",
            "superremote://help/rh_abc?code=abcd&host=a.example:0",
            "superremote://help/rh_abc?code=abcd&host=a.example:99999",
            "superremote://help/rh_abc?code=abcd&host=.example",
            "superremote://help/rh_abc?code=abcd&host=a.example&host=b.example",
            "superremote://help:80/rh_abc?code=abcd&host=a.example",
        ] {
            assert!(parse_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_claim_starts_a_session_only_with_a_help_grant_for_this_device_and_request() {
        let s = session_from(&answer(&help_grant("h-1", "rh_abc", "help")), ID, KEY, NOW).unwrap();
        assert_eq!(
            (s.request.as_str(), s.host.as_str()),
            ("rh_abc", "api.example.com")
        );
        assert_eq!(s.staff, vec!["Ana".to_owned(), "Bo".to_owned()]);
        assert_eq!(s.wait_until, NOW + WAIT_SECS);
        // Another request, another device, another key, a desktop grant, another provider key.
        assert!(session_from(
            &answer(&help_grant("h-1", "rh_other", "help")),
            ID,
            KEY,
            NOW
        )
        .is_err());
        assert!(session_from(
            &answer(&help_grant("h-1", "rh_abc", "help")),
            "555000112",
            KEY,
            NOW
        )
        .is_err());
        assert!(session_from(
            &answer(&help_grant("h-1", "rh_abc", "help")),
            ID,
            "b3RoZXI=",
            NOW
        )
        .is_err());
        assert!(session_from(
            &answer(&help_grant("h-1", "rh_abc", "desktop")),
            ID,
            KEY,
            NOW
        )
        .is_err());
        let mut other = serde_json::from_str::<serde_json::Value>(&answer(&help_grant(
            "h-1", "rh_abc", "help",
        )))
        .unwrap();
        other["grant_key"] = crate::encode64(testing::public_key(&[8u8; 32])).into();
        assert!(session_from(&other.to_string(), ID, KEY, NOW).is_err());
        other["grant_key"] = "".into();
        assert!(session_from(&other.to_string(), ID, KEY, NOW).is_err());
        let mut bad_host = serde_json::from_str::<serde_json::Value>(&answer(&help_grant(
            "h-1", "rh_abc", "help",
        )))
        .unwrap();
        bad_host["host"] = "a.example/x".into();
        assert!(session_from(&bad_host.to_string(), ID, KEY, NOW).is_err());
    }

    #[test]
    fn a_running_session_admits_its_help_grants_once_and_leaves_other_grants_alone() {
        let s = session_from(&answer(&help_grant("h-0", "rh_abc", "help")), ID, KEY, NOW).unwrap();
        let mut used = grant::Used::default();
        let grant = help_grant("h-1", "rh_abc", "help");
        assert!(
            matches!(decide(Some(&s), &mut used, &grant, true, ID, KEY, NOW), Some(Admission::Help(c)) if c.account_name == "Ana")
        );
        assert_eq!(
            decide(Some(&s), &mut used, &grant, true, ID, KEY, NOW),
            Some(Admission::Refused("grant refused: already used".into()))
        );
        // Only the desktop.
        assert!(
            matches!(decide(Some(&s), &mut used, &help_grant("h-2", "rh_abc", "help"), false, ID, KEY, NOW), Some(Admission::Refused(r)) if r.contains("desktop only"))
        );
        // A help grant of the same provider for another request is refused, not passed on.
        assert!(
            matches!(decide(Some(&s), &mut used, &help_grant("h-3", "rh_other", "help"), true, ID, KEY, NOW), Some(Admission::Refused(r)) if r.contains("another help request"))
        );
        // A desktop grant, an unsigned text, no grant: the device's own rules.
        assert_eq!(
            decide(
                Some(&s),
                &mut used,
                &help_grant("h-4", "rh_abc", "desktop"),
                true,
                ID,
                KEY,
                NOW
            ),
            None
        );
        assert_eq!(
            decide(Some(&s), &mut used, "srg1.x.y", true, ID, KEY, NOW),
            None
        );
        assert_eq!(decide(Some(&s), &mut used, "", true, ID, KEY, NOW), None);
        // No session, or one nobody came to in time: nothing is a help login.
        assert_eq!(
            decide(
                None,
                &mut used,
                &help_grant("h-5", "rh_abc", "help"),
                true,
                ID,
                KEY,
                NOW
            ),
            None
        );
        assert_eq!(
            decide(
                Some(&s),
                &mut used,
                &help_grant("h-6", "rh_abc", "help"),
                true,
                ID,
                KEY,
                NOW + WAIT_SECS + 1
            ),
            None
        );
        // A connection that came and left: the staff may connect again with a new grant until the
        // grace after the last one is over (2026-12-10).
        let lost = Session {
            connected: true,
            idle_until: NOW + RECONNECT_GRACE_S,
            connections: 0,
            wait_until: NOW - 1,
            ..s.clone()
        };
        assert!(matches!(
            decide(
                Some(&lost),
                &mut used,
                &help_grant("h-9", "rh_abc", "help"),
                true,
                ID,
                KEY,
                NOW
            ),
            Some(Admission::Help(_))
        ));
        // Past the grace the session is over, even within the first wait.
        let over = Session {
            connected: true,
            idle_until: NOW - 1,
            connections: 0,
            ..s.clone()
        };
        assert_eq!(
            decide(
                Some(&over),
                &mut used,
                &help_grant("h-7", "rh_abc", "help"),
                true,
                ID,
                KEY,
                NOW
            ),
            None
        );
        // A connection open past the wait keeps the session for a second staff member.
        let open = Session {
            connected: true,
            idle_until: 0,
            connections: 1,
            wait_until: NOW - 1,
            ..s
        };
        assert!(matches!(
            decide(
                Some(&open),
                &mut used,
                &help_grant("h-8", "rh_abc", "help"),
                true,
                ID,
                KEY,
                NOW
            ),
            Some(Admission::Help(_))
        ));
    }

    #[test]
    fn the_controller_reads_where_a_help_grant_points() {
        assert_eq!(remote_id_of(&help_grant("h-1", "rh_abc", "help")), ID);
        assert_eq!(remote_id_of("srg1"), "");
        assert_eq!(remote_id_of("srg1.***.x"), "");
    }
}
