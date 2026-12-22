//! SuperRemote: reads the folders devices share, for the sign-in provider (docs/DESIGN.md §3.12).
//!
//! A third program of the server, apart from the rendezvous server and the relay so that nothing
//! it does touches a connection. It keeps nothing. The provider asks it over HTTP with the
//! server's token and a `share_read` grant; it reaches the device as any controller does, through
//! the rendezvous server and the relay with a post-quantum session, and answers what the device
//! answers. The device decides: it checks the grant again and shows only the granted folder.
//!
//!   POST /v1/shares/list {grant, remote_id, path}
//!   POST /v1/shares/read {grant, remote_id, path, from?, to?}   (`to` is the last byte wanted)
//!
//! It is on once the server has a provider and a token, on `SUPERREMOTE_SHARE_READER_PORT`
//! (default 21120, 0 = off). A TLS front on the host is what the outside reaches.

mod provider;
#[allow(clippy::all)]
mod messages {
    include!(concat!(env!("OUT_DIR"), "/protos/mod.rs"));
}
mod version;

use axum::{
    body::{Body, HttpBody, StreamBody},
    http::{header, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Extension, Json, Router,
};
use flexi_logger::*;
use hbb_common::{
    anyhow::{anyhow, Error},
    bail,
    bytes::Bytes,
    futures, grant, log, pq_kx, pq_sign,
    protobuf::Message as _,
    rendezvous_kx,
    rendezvous_proto::{
        rendezvous_message, ConnType, IdPk, KeyExchange, KxParams, NatType, PunchHoleRequest,
        RendezvousMessage, RequestRelay,
    },
    sodiumoxide::{
        base64::{self, Variant},
        crypto::{box_, secretbox, sign},
        utils::memcmp,
    },
    tcp::{self, FramedStream, KxTranscript},
    timeout,
    tokio::{
        self,
        sync::{mpsc, OwnedSemaphorePermit, Semaphore},
        time::{sleep_until, Duration, Instant},
    },
    ResultType, Stream,
};
use messages::message::{
    drive_request, drive_response, file_action, file_response, login_response, message, DriveRead,
    DriveRequest, DriveResponse, FileAction, FileType, LoginRequest, Message, PublicKey,
};
use std::{collections::VecDeque, io, net::SocketAddr, sync::Arc};

const ENV_PORT: &str = "SUPERREMOTE_SHARE_READER_PORT";
const ENV_HOST: &str = "SUPERREMOTE_HOST";
const DEFAULT_PORT: u16 = 21120;
const RENDEZVOUS_PORT: u16 = 21116;
const RELAY_PORT: u16 = 21117;
/// How many shares are read at once. One more is told to come again.
const MAX_READERS: usize = 32;
const MAX_REQUEST: usize = 64 * 1024;
const CONNECT_MS: u64 = 10_000;
/// The device's answer to being called: a device that is away is told as such in good time.
const ANSWER_MS: u64 = 12_000;
/// Neither the device nor the reader moved a byte for this long: the read is given up.
const STALLED: Duration = Duration::from_secs(60);
/// What a device answers a read with at most (the app's `drive::READ_LIMIT`), and how many reads
/// are under way at once.
const CHUNK: u64 = 256 * 1024;
const WINDOW: usize = 8;

/// Why nothing is answered, in the words the provider knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    BadRequest,
    Unauthorized,
    NotFound,
    Range,
    Offline,
    Busy,
    ShareUnknown,
    Refused,
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            Refusal::BadRequest => (StatusCode::UNPROCESSABLE_ENTITY, "bad_request"),
            Refusal::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Refusal::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Refusal::Range => (StatusCode::RANGE_NOT_SATISFIABLE, "range"),
            Refusal::Offline => (StatusCode::SERVICE_UNAVAILABLE, "device_offline"),
            Refusal::Busy => (StatusCode::SERVICE_UNAVAILABLE, "busy"),
            Refusal::ShareUnknown => (StatusCode::CONFLICT, "share_unknown"),
            Refusal::Refused => (StatusCode::FORBIDDEN, "refused"),
        };
        (status, Json(serde_json::json!({ "error": error }))).into_response()
    }
}

struct Reader {
    token: String,
    provider_key: Vec<u8>,
    host: String,
    /// The server's Ed25519 key as clients name it (base64), and the pin of its ML-DSA-65 key.
    server_key: String,
    server_pin: Vec<u8>,
    slots: Arc<Semaphore>,
}

/// What the provider asks for.
struct Asked {
    grant: String,
    remote_id: String,
    path: String,
    from: Option<u64>,
    to: Option<u64>,
}

fn asked(body: &[u8]) -> Option<Asked> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let number = |k: &str| match v.get(k) {
        None | Some(serde_json::Value::Null) => Some(None),
        Some(x) => x.as_u64().map(Some),
    };
    let asked = Asked {
        grant: text("grant")?,
        remote_id: text("remote_id")?,
        path: text("path")?,
        from: number("from")?,
        to: number("to")?,
    };
    if asked.from.is_none() && asked.to.is_some() {
        return None;
    }
    Some(asked)
}

/// The bytes of a file of `size` that a request names, as `start..end`.
fn span(size: u64, from: Option<u64>, to: Option<u64>) -> Option<(u64, u64)> {
    let Some(from) = from else {
        return Some((0, size));
    };
    let end = to.map_or(size, |to| to.saturating_add(1).min(size));
    (from < end).then_some((from, end))
}

/// Why a device let the reader not in.
fn login_refusal(error: &str) -> Refusal {
    match error {
        "share_unknown" => Refusal::ShareUnknown,
        _ => Refusal::Refused,
    }
}

fn drive_refusal(error: &str) -> Refusal {
    match error {
        "not_found" | "bad_path" | "denied" => Refusal::NotFound,
        "share_unknown" => Refusal::ShareUnknown,
        _ => Refusal::Refused,
    }
}

// --- the way to a device ---

/// A sealed key for the holder of `their_pk`: our public key, the sealed key, the key.
fn sealed_key(their_pk: [u8; 32]) -> (Bytes, Bytes, secretbox::Key) {
    let (our_pk, our_sk) = box_::gen_keypair();
    let key = secretbox::gen_key();
    let nonce = box_::Nonce([0u8; box_::NONCEBYTES]);
    let sealed = box_::seal(&key.0, &nonce, &box_::PublicKey(their_pk), &our_sk);
    (our_pk.0.to_vec().into(), sealed.into(), key)
}

/// The client's side of the key exchange with the rendezvous server or the relay. Only the
/// post-quantum exchange, and only with the server that holds the pinned identity.
async fn key_exchange(conn: &mut Stream, server_pk: &sign::PublicKey, pin: &[u8]) -> ResultType<()> {
    let bytes = conn
        .next_timeout(CONNECT_MS)
        .await
        .ok_or_else(|| anyhow!("no key exchange"))??;
    let Some(rendezvous_message::Union::KeyExchange(offer)) =
        RendezvousMessage::parse_from_bytes(&bytes)?.union
    else {
        bail!("the server made no key exchange");
    };
    if offer.keys.len() != 1 {
        bail!("invalid key exchange");
    }
    let pk = sign::verify(&offer.keys[0], server_pk).map_err(|_| anyhow!("signature mismatch"))?;
    let params = sign::verify(&offer.signed_params, server_pk)
        .map_err(|_| anyhow!("signature mismatch"))?;
    let params = params
        .strip_prefix(tcp::KX_PARAMS_DOMAIN)
        .ok_or_else(|| anyhow!("invalid key exchange"))?;
    let params = KxParams::parse_from_bytes(params)?;
    if params.pk[..] != pk[..] || params.version != offer.version {
        bail!("the key exchange does not match its signature");
    }
    rendezvous_kx::check_offer_identity(&offer, Some(pin))?;
    let their_pk: [u8; 32] = pk.try_into().map_err(|_| anyhow!("invalid key"))?;
    let (our_pk, sealed, key) = sealed_key(their_pk);
    if !pq_kx::offered(&params.pq_kem_pk) {
        bail!("the server offers no post-quantum key exchange");
    }
    let (ciphertext, key) = pq_kx::initiate(&key, &params.pq_kem_pk)?;
    let picked = tcp::kx_version_for(offer.version);
    let mut answer = RendezvousMessage::new();
    answer.set_key_exchange(KeyExchange {
        keys: vec![our_pk.clone(), sealed],
        version: picked,
        pq_ciphertext: ciphertext.into(),
        ..Default::default()
    });
    conn.send(&answer).await?;
    conn.set_post_quantum_key(
        key,
        true,
        &KxTranscript {
            initiator_pk: &our_pk,
            responder_pk: &their_pk,
            advertised: offer.version,
            picked,
        },
    )
}

/// The device's keys in the server's word for it: Ed25519, and ML-DSA-65 when it has one.
fn device_keys(
    signed: &[u8],
    server_pk: &sign::PublicKey,
    remote_id: &str,
) -> ResultType<(sign::PublicKey, Bytes)> {
    let told = sign::verify(signed, server_pk).map_err(|_| anyhow!("signature mismatch"))?;
    let told = IdPk::parse_from_bytes(&told)?;
    if told.id != remote_id {
        bail!("the server answered for another device");
    }
    let pk = sign::PublicKey::from_slice(&told.pk).ok_or_else(|| anyhow!("invalid device key"))?;
    Ok((pk, told.pq_sign_pk))
}

/// The session's own key exchange, between the reader and the device. Unlike the app, which may
/// also control RustDesk's devices, nothing but a proven, post-quantum session goes on.
async fn secure_session(
    conn: &mut Stream,
    remote_id: &str,
    device_pk: &sign::PublicKey,
    device_pq_pk: &[u8],
) -> ResultType<()> {
    let bytes = conn
        .next_timeout(ANSWER_MS)
        .await
        .ok_or_else(|| anyhow!("the device did not come to the relay"))??;
    let Some(message::Union::SignedId(signed)) = Message::parse_from_bytes(&bytes)?.union else {
        bail!("the device did not identify itself");
    };
    let id = sign::verify(&signed.id, device_pk).map_err(|_| anyhow!("not that device"))?;
    let id = IdPk::parse_from_bytes(&id)?;
    if id.id != remote_id {
        bail!("not that device");
    }
    if !device_pq_pk.is_empty()
        && !pq_sign::verify(
            device_pq_pk,
            pq_sign::DEVICE_IDENTITY_DOMAIN,
            &signed.id,
            &signed.pq_signature,
        )
    {
        bail!("the device did not prove its post-quantum identity key");
    }
    if !pq_kx::offered(&id.pq_kem_pk) {
        bail!("the device offers no post-quantum key exchange");
    }
    let their_pk: [u8; 32] = id.pk[..].try_into().map_err(|_| anyhow!("invalid key"))?;
    let (our_pk, sealed, key) = sealed_key(their_pk);
    let (ciphertext, key) = pq_kx::initiate(&key, &id.pq_kem_pk)?;
    let picked = tcp::kx_version_for(id.kx_version);
    let mut answer = Message::new();
    answer.set_public_key(PublicKey {
        asymmetric_value: our_pk.clone(),
        symmetric_value: sealed,
        kx_version: picked,
        pq_ciphertext: ciphertext.into(),
        ..Default::default()
    });
    conn.send(&answer).await?;
    conn.set_post_quantum_key(
        key,
        true,
        &KxTranscript {
            initiator_pk: &our_pk,
            responder_pk: &their_pk,
            advertised: id.kx_version,
            picked,
        },
    )
}

/// Where a call to a device got to.
enum Called {
    /// The device comes to the relay under this number.
    Relay { uuid: String, signed_pk: Bytes },
    /// The server knows the device's address only: it is asked to come to the relay.
    Known { signed_pk: Bytes },
    Away,
}

impl Reader {
    fn server_pk(&self) -> ResultType<sign::PublicKey> {
        base64::decode(&self.server_key, Variant::Original)
            .ok()
            .and_then(|k| sign::PublicKey::from_slice(&k))
            .ok_or_else(|| anyhow!("the server's public key is unreadable"))
    }

    async fn connect(&self, port: u16) -> ResultType<Stream> {
        let conn = FramedStream::new(format!("{}:{}", self.host, port), None, CONNECT_MS).await?;
        // The servers keep the loopback interface for their own console.
        if hbb_common::try_into_v4(conn.local_addr()).ip().is_loopback() {
            bail!("{} is the loopback interface on this host: it has to be the server's own address", self.host);
        }
        let mut conn = Stream::Tcp(conn);
        key_exchange(&mut conn, &self.server_pk()?, &self.server_pin).await?;
        Ok(conn)
    }

    async fn call(&self, remote_id: &str, grant: &str) -> ResultType<Called> {
        let mut conn = self.connect(RENDEZVOUS_PORT).await?;
        let mut msg = RendezvousMessage::new();
        msg.set_punch_hole_request(PunchHoleRequest {
            id: remote_id.to_owned(),
            // Asks the device to come to the relay at once.
            nat_type: NatType::SYMMETRIC.into(),
            force_relay: true,
            licence_key: self.server_key.clone(),
            conn_type: ConnType::FILE_TRANSFER.into(),
            version: version::VERSION.to_owned(),
            provider_grant: grant.to_owned(),
            ..Default::default()
        });
        conn.send(&msg).await?;
        let Some(answer) = conn.next_timeout(ANSWER_MS).await else {
            return Ok(Called::Away);
        };
        match RendezvousMessage::parse_from_bytes(&answer?)?.union {
            Some(rendezvous_message::Union::RelayResponse(rr)) => {
                if !rr.refuse_reason.is_empty() {
                    bail!("the device refused the relay: {}", rr.refuse_reason);
                }
                let signed_pk = rr.pk().to_vec().into();
                Ok(Called::Relay { uuid: rr.uuid, signed_pk })
            }
            Some(rendezvous_message::Union::PunchHoleResponse(ph)) if ph.socket_addr.is_empty() => {
                log::debug!("{} is not reached: {:?} {}", remote_id, ph.failure, ph.other_failure);
                Ok(Called::Away)
            }
            Some(rendezvous_message::Union::PunchHoleResponse(ph)) => {
                Ok(Called::Known { signed_pk: ph.pk })
            }
            _ => bail!("unexpected answer of the rendezvous server"),
        }
    }

    /// Asks a device whose address the server knows to come to the relay.
    async fn ask_to_relay(&self, remote_id: &str, grant: &str) -> ResultType<String> {
        let uuid = hbb_common::uuid::Uuid::new_v4().to_string();
        let mut conn = self.connect(RENDEZVOUS_PORT).await?;
        let mut msg = RendezvousMessage::new();
        msg.set_request_relay(RequestRelay {
            id: remote_id.to_owned(),
            uuid: uuid.clone(),
            relay_server: format!("{}:{}", self.host, RELAY_PORT),
            secure: true,
            provider_grant: grant.to_owned(),
            ..Default::default()
        });
        conn.send(&msg).await?;
        let answer = conn
            .next_timeout(ANSWER_MS)
            .await
            .ok_or_else(|| anyhow!("the device did not answer"))??;
        match RendezvousMessage::parse_from_bytes(&answer)?.union {
            Some(rendezvous_message::Union::RelayResponse(rr)) if rr.refuse_reason.is_empty() => {
                Ok(uuid)
            }
            _ => bail!("the device refused the relay"),
        }
    }

    /// A session with the device that is let in with the grant.
    async fn open(&self, remote_id: &str, grant: &str) -> Result<Stream, Refusal> {
        let away = |err: Error| {
            log::info!("{} not reached: {}", remote_id, err);
            Refusal::Offline
        };
        let (uuid, signed_pk) = match self.call(remote_id, grant).await.map_err(away)? {
            Called::Away => return Err(Refusal::Offline),
            Called::Relay { uuid, signed_pk } => (uuid, signed_pk),
            Called::Known { signed_pk } => {
                (self.ask_to_relay(remote_id, grant).await.map_err(away)?, signed_pk)
            }
        };
        let mut conn = self.meet(remote_id, uuid, &signed_pk).await.map_err(away)?;
        log_in(&mut conn, remote_id, grant).await?;
        Ok(conn)
    }

    async fn meet(&self, remote_id: &str, uuid: String, signed_pk: &[u8]) -> ResultType<Stream> {
        let (device_pk, device_pq_pk) = device_keys(signed_pk, &self.server_pk()?, remote_id)?;
        let mut conn = self.connect(RELAY_PORT).await?;
        let mut msg = RendezvousMessage::new();
        msg.set_request_relay(RequestRelay {
            licence_key: self.server_key.clone(),
            id: remote_id.to_owned(),
            uuid,
            conn_type: ConnType::FILE_TRANSFER.into(),
            ..Default::default()
        });
        conn.send(&msg).await?;
        // What follows is the session's, under its own keys.
        conn.clear_key();
        secure_session(&mut conn, remote_id, &device_pk, &device_pq_pk).await?;
        Ok(conn)
    }
}

// --- the session ---

/// The next message that is not the device asking whether the reader is still there.
async fn told(conn: &mut Stream) -> ResultType<Message> {
    loop {
        let bytes = conn
            .next_timeout(STALLED.as_millis() as u64)
            .await
            .ok_or_else(|| anyhow!("the device closed the session"))??;
        let msg = Message::parse_from_bytes(&bytes)?;
        if !still_here(conn, &msg).await? {
            return Ok(msg);
        }
    }
}

async fn still_here(conn: &mut Stream, msg: &Message) -> ResultType<bool> {
    if !matches!(msg.union, Some(message::Union::TestDelay(_))) {
        return Ok(false);
    }
    conn.send(msg).await?;
    Ok(true)
}

async fn log_in(conn: &mut Stream, remote_id: &str, grant: &str) -> Result<(), Refusal> {
    let mut lr = LoginRequest {
        username: remote_id.to_owned(),
        my_id: "share-reader".to_owned(),
        version: version::VERSION.to_owned(),
        provider_grant: grant.to_owned(),
        ..Default::default()
    };
    lr.set_file_transfer(Default::default());
    let mut msg = Message::new();
    msg.set_login_request(lr);
    let answer = async {
        conn.send(&msg).await?;
        loop {
            if let Some(message::Union::LoginResponse(answer)) = told(conn).await?.union {
                return Ok::<_, Error>(answer.union);
            }
        }
    };
    match timeout(ANSWER_MS, answer).await {
        Ok(Ok(Some(login_response::Union::PeerInfo(_)))) => Ok(()),
        Ok(Ok(Some(login_response::Union::Error(err)))) => {
            log::info!("{} refused: {}", remote_id, err);
            Err(login_refusal(&err))
        }
        Ok(Ok(_)) => Err(Refusal::Refused),
        Ok(Err(err)) => {
            log::info!("{} not reached: {}", remote_id, err);
            Err(Refusal::Offline)
        }
        Err(_) => Err(Refusal::Offline),
    }
}

fn request(id: i32, asked: drive_request::Union) -> Message {
    let mut action = FileAction::new();
    action.set_drive(DriveRequest { id, union: Some(asked), ..Default::default() });
    let mut msg = Message::new();
    msg.set_file_action(action);
    msg
}

fn drive_answer(msg: Message) -> Option<DriveResponse> {
    match msg.union {
        Some(message::Union::FileResponse(response)) => match response.union {
            Some(file_response::Union::Drive(answer)) => Some(answer),
            _ => None,
        },
        _ => None,
    }
}

/// One request and its answer.
async fn ask(conn: &mut Stream, asked: drive_request::Union) -> Result<drive_response::Union, Refusal> {
    let answer = async {
        conn.send(&request(1, asked)).await?;
        loop {
            if let Some(answer) = drive_answer(told(conn).await?) {
                return Ok::<_, Error>(answer.union);
            }
        }
    };
    match answer.await {
        Ok(Some(drive_response::Union::Error(err))) => Err(drive_refusal(&err)),
        Ok(Some(answer)) => Ok(answer),
        Ok(None) => Err(Refusal::Refused),
        Err(err) => {
            log::info!("share not read: {}", err);
            Err(Refusal::Offline)
        }
    }
}

/// Paths of the provider are `a/b`, empty for the share itself; a drive's begin with `/`.
fn drive_path(path: &str) -> String {
    format!("/{path}")
}

type Piece = Result<Bytes, io::Error>;

/// Carries `start..end` of a file to the reader. A few reads are under way at once, so the way to
/// the device does not set the speed; what the reader does not take is not asked for.
async fn carry(mut conn: Stream, path: String, start: u64, end: u64, tx: mpsc::Sender<Piece>) {
    if let Err(err) = carried(&mut conn, &path, start, end, &tx).await {
        log::info!("share read ended early: {}", err);
        // An answer cut short is seen as such: the reader was told the length.
        tx.try_send(Err(io::Error::new(io::ErrorKind::Other, "the read ended early"))).ok();
    }
}

async fn carried(
    conn: &mut Stream,
    path: &str,
    start: u64,
    end: u64,
    tx: &mpsc::Sender<Piece>,
) -> ResultType<()> {
    let mut next = start;
    let mut id = 1;
    let mut under_way: VecDeque<(i32, u64)> = VecDeque::new();
    let mut ready: VecDeque<Bytes> = VecDeque::new();
    let mut moved = Instant::now();
    loop {
        while next < end && under_way.len() + ready.len() < WINDOW {
            let length = CHUNK.min(end - next);
            id += 1;
            let read = DriveRead {
                path: path.to_owned(),
                offset: next,
                length: length as u32,
                ..Default::default()
            };
            conn.send(&request(id, drive_request::Union::Read(read))).await?;
            under_way.push_back((id, length));
            next += length;
        }
        if under_way.is_empty() && ready.is_empty() {
            return Ok(());
        }
        tokio::select! {
            place = tx.reserve(), if !ready.is_empty() => {
                let Ok(place) = place else { bail!("the reader left") };
                if let Some(piece) = ready.pop_front() {
                    place.send(Ok(piece));
                }
                moved = Instant::now();
            }
            _ = tx.closed() => bail!("the reader left"),
            _ = sleep_until(moved + STALLED) => bail!("nothing moved"),
            bytes = conn.next() => {
                let bytes = bytes.ok_or_else(|| anyhow!("the device closed the session"))??;
                let msg = Message::parse_from_bytes(&bytes)?;
                if still_here(conn, &msg).await? {
                    continue;
                }
                let Some(answer) = drive_answer(msg) else { continue };
                // The device answers in the order it was asked.
                let Some((asked, length)) = under_way.pop_front() else { bail!("an answer to nothing") };
                if answer.id != asked {
                    bail!("an answer out of order");
                }
                match answer.union {
                    Some(drive_response::Union::Data(data)) if data.len() as u64 == length => ready.push_back(data),
                    Some(drive_response::Union::Data(_)) => bail!("the file became shorter"),
                    Some(drive_response::Union::Error(err)) => bail!("the device answered {err}"),
                    _ => bail!("unexpected answer"),
                }
                moved = Instant::now();
            }
        }
    }
}

// --- the provider's requests ---

impl Reader {
    /// Who asks, and for what. Nothing of a request is read before its token.
    async fn admit(&self, request: Request<Body>) -> Result<(Asked, OwnedSemaphorePermit), Refusal> {
        let token = request
            .headers()
            .get("X-SuperRemote-Server-Token")
            .map(|t| t.as_bytes())
            .unwrap_or_default();
        if token.len() != self.token.len() || !memcmp(token, self.token.as_bytes()) {
            return Err(Refusal::Unauthorized);
        }
        let mut body = request.into_body();
        let mut read = Vec::new();
        while let Some(part) = body.data().await {
            let part = part.map_err(|_| Refusal::BadRequest)?;
            if read.len() + part.len() > MAX_REQUEST {
                return Err(Refusal::BadRequest);
            }
            read.extend_from_slice(&part);
        }
        let asked = asked(&read).ok_or(Refusal::BadRequest)?;
        let now = hbb_common::get_time() / 1000;
        match grant::verify(&asked.grant, &self.provider_key, now) {
            Ok(claims)
                if claims.purpose == grant::PURPOSE_SHARE_READ
                    && claims.remote_id == asked.remote_id => {}
            Ok(_) => return Err(Refusal::Refused),
            Err(err) => {
                log::info!("{}", err);
                return Err(Refusal::Refused);
            }
        }
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| Refusal::Busy)?;
        Ok((asked, slot))
    }
}

async fn list(Extension(reader): Extension<Arc<Reader>>, request: Request<Body>) -> Result<Response, Refusal> {
    let (asked, _slot) = reader.admit(request).await?;
    let mut conn = reader.open(&asked.remote_id, &asked.grant).await?;
    let path = drive_path(&asked.path);
    let drive_response::Union::Entries(found) = ask(&mut conn, drive_request::Union::List(path)).await? else {
        return Err(Refusal::Refused);
    };
    let entries: Vec<_> = found
        .entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "name": e.name,
                "kind": if is_dir(e.entry_type.enum_value()) { "dir" } else { "file" },
                "size": e.size,
                "modified": e.modified_time,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "entries": entries })).into_response())
}

fn is_dir(kind: Result<FileType, i32>) -> bool {
    matches!(kind, Ok(FileType::Dir | FileType::DirLink | FileType::DirDrive))
}

async fn read(Extension(reader): Extension<Arc<Reader>>, request: Request<Body>) -> Result<Response, Refusal> {
    let (asked, slot) = reader.admit(request).await?;
    let mut conn = reader.open(&asked.remote_id, &asked.grant).await?;
    let path = drive_path(&asked.path);
    let drive_response::Union::Entry(file) =
        ask(&mut conn, drive_request::Union::Stat(path.clone())).await?
    else {
        return Err(Refusal::Refused);
    };
    if is_dir(file.entry_type.enum_value()) {
        return Err(Refusal::NotFound);
    }
    let (start, end) = span(file.size, asked.from, asked.to).ok_or(Refusal::Range)?;
    let (tx, rx) = mpsc::channel::<Piece>(1);
    tokio::spawn(async move {
        carry(conn, path, start, end, tx).await;
        drop(slot);
    });
    let pieces = futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|p| (p, rx)) });
    let answer = Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, end - start);
    let answer = if asked.from.is_some() {
        answer
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end - 1, file.size))
    } else {
        answer
    };
    answer
        .body(axum::body::boxed(StreamBody::new(pieces)))
        .map_err(|_| Refusal::Refused)
}

fn port_from_env() -> Option<u16> {
    match std::env::var(ENV_PORT) {
        Ok(v) if !v.trim().is_empty() => match v.trim().parse::<u16>() {
            Ok(0) => None,
            Ok(port) => Some(port),
            Err(_) => {
                log::error!("{ENV_PORT} is not a port: {v}; {DEFAULT_PORT} is used");
                Some(DEFAULT_PORT)
            }
        },
        _ => Some(DEFAULT_PORT),
    }
}

/// The server's public key and pin, which the rendezvous server writes at its first start into
/// the folder the three programs share.
async fn server_identity() -> (String, Vec<u8>) {
    let mut said = false;
    loop {
        let read = |name: &str| std::fs::read_to_string(name).unwrap_or_default().trim().to_owned();
        let (key, pin) = (read("id_ed25519.pub"), read("id_mldsa65.pin"));
        if let (false, Ok(pin)) = (key.is_empty(), base64::decode(&pin, Variant::Original)) {
            if pin.len() == pq_sign::PIN_LEN {
                return (key, pin);
            }
        }
        if !said {
            log::info!("waiting for the rendezvous server's key (id_ed25519.pub, id_mldsa65.pin)");
            said = true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ResultType<()> {
    let _logger = Logger::try_with_env_or_str("info")?
        .log_to_stdout()
        .format(opt_format)
        .write_mode(WriteMode::Async)
        .start()?;
    provider::init(None);
    let env = |name: &str| std::env::var(name).unwrap_or_default().trim().to_owned();
    let (host, token) = (env(ENV_HOST), env(provider::ENV_SERVER_TOKEN));
    let (Some(port), Some(provider_key)) = (port_from_env(), provider::key()) else {
        log::info!("the share reader is off: no port or no provider");
        return Ok(());
    };
    if host.is_empty() || token.is_empty() {
        log::info!("the share reader is off: {ENV_HOST} and {} are needed", provider::ENV_SERVER_TOKEN);
        return Ok(());
    }
    let (server_key, server_pin) = server_identity().await;
    let reader = Arc::new(Reader {
        token,
        provider_key,
        host,
        server_key,
        server_pin,
        slots: Arc::new(Semaphore::new(MAX_READERS)),
    });
    let app = Router::new()
        .route("/v1/shares/list", post(list))
        .route("/v1/shares/read", post(read))
        .layer(Extension(reader));
    let any: SocketAddr = ([0u16; 8], port).into();
    let server = axum::Server::try_bind(&any)
        .or_else(|_| axum::Server::try_bind(&SocketAddr::from(([0u8; 4], port))))?;
    log::info!("Share reader listening on tcp {}", port);
    server.serve(app.into_make_service()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::tokio::net::TcpListener;
    use messages::message::TestDelay;

    async fn pair() -> (Stream, FramedStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let ours = FramedStream::new(addr, None, 1000).await.unwrap();
        let (theirs, from) = listener.accept().await.unwrap();
        (Stream::Tcp(ours), FramedStream::from(theirs, from))
    }

    #[test]
    fn what_the_provider_asks_is_read() {
        let a = asked(br#"{"grant":"g","remote_id":"1","path":"a/b","from":5,"to":9}"#).unwrap();
        assert_eq!((a.path.as_str(), a.from, a.to), ("a/b", Some(5), Some(9)));
        assert!(asked(br#"{"grant":"g","remote_id":"1","path":"","from":null}"#).is_some());
        for bad in [
            &br#"{"grant":"g","remote_id":"1"}"#[..],
            br#"{"grant":"g","remote_id":"1","path":"a","to":9}"#,
            br#"{"grant":"g","remote_id":"1","path":"a","from":-1}"#,
            b"not json",
        ] {
            assert!(asked(bad).is_none());
        }
    }

    #[test]
    fn a_range_is_within_the_file() {
        assert_eq!(span(100, None, None), Some((0, 100)));
        assert_eq!(span(0, None, None), Some((0, 0)));
        assert_eq!(span(100, Some(10), Some(19)), Some((10, 20)));
        assert_eq!(span(100, Some(10), None), Some((10, 100)));
        assert_eq!(span(100, Some(90), Some(u64::MAX)), Some((90, 100)));
        for (from, to) in [(100, None), (20, Some(10))] {
            assert_eq!(span(100, Some(from), to), None);
        }
    }

    #[tokio::test]
    async fn the_key_exchange_is_made_with_the_pinned_server_only() {
        let (pk, sk) = sign::gen_keypair();
        let pin = pq_sign::pin(pq_sign::Identity::from_ed25519(&sk.0).unwrap().public_key());
        let serve = |mut conn: FramedStream, sk: sign::SecretKey| async move {
            let (offer_msg, offer) = rendezvous_kx::offer(&sk);
            let mut msg = RendezvousMessage::new();
            msg.set_key_exchange(offer_msg);
            conn.send(&msg).await.unwrap();
            let answer = conn.next().await?.ok()?;
            let Some(rendezvous_message::Union::KeyExchange(answer)) =
                RendezvousMessage::parse_from_bytes(&answer).unwrap().union
            else {
                panic!("no answer");
            };
            let mut keys = offer.accept(&answer, true).unwrap();
            assert!(keys.post_quantum);
            let mut sealed = conn.next().await?.ok()?;
            keys.recv.dec(&mut sealed).unwrap();
            Some(sealed.to_vec())
        };
        let (mut ours, theirs) = pair().await;
        let server = tokio::spawn(serve(theirs, sk.clone()));
        key_exchange(&mut ours, &pk, &pin).await.unwrap();
        ours.send_raw(b"under the keys".to_vec()).await.unwrap();
        assert_eq!(server.await.unwrap().unwrap(), b"under the keys");

        // Another server, and the right one held to another pin.
        for (key, pin) in [(sign::gen_keypair().0, pin.clone()), (pk, vec![7; pq_sign::PIN_LEN])] {
            let (mut ours, theirs) = pair().await;
            tokio::spawn(serve(theirs, sk.clone()));
            assert!(key_exchange(&mut ours, &key, &pin).await.is_err());
        }
    }

    /// A device with one file, which asks between its answers whether the reader is there.
    async fn device(mut conn: FramedStream, file: Vec<u8>) {
        while let Some(Ok(bytes)) = conn.next().await {
            let Some(message::Union::FileAction(action)) = Message::parse_from_bytes(&bytes).unwrap().union else {
                continue;
            };
            let Some(file_action::Union::Drive(asked)) = action.union else { panic!() };
            let Some(drive_request::Union::Read(read)) = asked.union else { panic!() };
            let at = (read.offset as usize).min(file.len());
            let end = (at + read.length as usize).min(file.len());
            let mut delay = Message::new();
            delay.set_test_delay(TestDelay::new());
            let mut response = messages::message::FileResponse::new();
            response.set_drive(DriveResponse {
                id: asked.id,
                union: Some(drive_response::Union::Data(file[at..end].to_vec().into())),
                ..Default::default()
            });
            let mut answer = Message::new();
            answer.set_file_response(response);
            if conn.send(&delay).await.is_err() || conn.send(&answer).await.is_err() {
                return;
            }
        }
    }

    async fn collect(size: usize, start: u64, end: u64) -> Result<Vec<u8>, io::Error> {
        let (ours, theirs) = pair().await;
        let file: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        tokio::spawn(device(theirs, file));
        let (tx, mut rx) = mpsc::channel(1);
        tokio::spawn(carry(ours, "/a".to_owned(), start, end, tx));
        let mut got = Vec::new();
        while let Some(piece) = rx.recv().await {
            got.extend_from_slice(&piece?);
        }
        Ok(got)
    }

    #[tokio::test]
    async fn a_file_is_carried_whole_and_in_order() {
        let size = CHUNK as usize * (WINDOW * 2) + 77;
        let whole: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        assert!(collect(size, 0, size as u64).await.unwrap() == whole);
        assert!(collect(size, 1000, 400_000).await.unwrap() == whole[1000..400_000]);
        assert!(collect(size, 0, 0).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_file_that_became_shorter_is_not_passed_off_as_whole() {
        assert!(collect(1000, 0, 2000).await.is_err());
    }
}
