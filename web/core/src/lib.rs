//! SuperRemote's controller for a browser.
//!
//! No I/O: the page owns the two WebSockets (to the rendezvous server and to the relay) and
//! hands every frame it receives to a [`Controller`], which answers with what to do next. The
//! order is the application's own: the key exchange with the server (post-quantum part
//! included), asking for the device with the provider's grant, joining the relay the device
//! named, the key exchange with the device, the login with the grant, then the terminal or the
//! desktop. The desktop's pictures leave here as the device encoded them: the page decodes them
//! with the browser's own decoders.
//!
//! A browser reaches a device through the relay only.
//!
//! The other network ([`Network::RustDesk`]): a device on RustDesk's own servers, as RustDesk's
//! browser client reaches it. Those servers make no key exchange on a WebSocket (TLS carries
//! it), want the token of a signed-in RustDesk account with the request for a device, and the
//! device has RustDesk's exchange only: such a session is not post-quantum, and the page says
//! so. The device admits by its password or by the person at it, not by a grant.

pub mod crypto;
pub mod help;
#[allow(clippy::all)]
pub mod protos;
#[cfg(target_arch = "wasm32")]
mod wasm;

use crypto::{Seal, Transcript};
use protobuf::Message as _;
use protos::message::{
    key_event, login_request, message, misc, option_message::BoolOption, terminal_action,
    terminal_response, video_frame, AudioFormat, AudioFrame, CaptureDisplays, Clipboard,
    ClipboardFormat, CloseTerminal, ControlKey, DisplayInfo, EncodedVideoFrames, KeyEvent,
    LoginRequest, Message, Misc, MouseEvent, OpenTerminal, OptionMessage, PublicKey,
    ResizeTerminal, SupportedDecoding, SwitchDisplay, Terminal, TerminalAction, TerminalData,
    VoiceCallRequest, VoiceCallResponse, WindowAction, WindowList,
};
use protos::rendezvous::{
    punch_hole_response, rendezvous_message, ConnType, IdPk, KeyExchange, KxParams, NatType,
    PunchHoleRequest, RendezvousMessage, RequestRelay,
};

/// What the page does next.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A frame for the rendezvous server's socket.
    Rendezvous(Vec<u8>),
    /// Open the relay's socket. The device named a relay; the page uses its own address for it.
    OpenRelay(String),
    /// A frame for the relay's socket.
    Relay(Vec<u8>),
    /// The rendezvous server's socket has done its part.
    CloseRendezvous,
    /// The session is up: the device's name, user and platform.
    Connected {
        hostname: String,
        username: String,
        platform: String,
        post_quantum: bool,
        /// Both ends proved who they are with ML-DSA-65 as well: the server its pinned key, and
        /// the device the key that server holds for it. Without it the ends are known by their
        /// Ed25519 keys alone.
        pq_authenticated: bool,
        /// The device can show single windows (DESIGN.md 3.6): [`Controller::request_windows`]
        /// lists them, and a desktop controller made with a window opens one.
        window_sessions: bool,
    },
    /// The device's windows, after [`Controller::request_windows`].
    Windows {
        supported: bool,
        windows: Vec<WindowInfo>,
    },
    /// A terminal opened (or did not).
    TerminalOpened {
        id: i32,
        success: bool,
        message: String,
    },
    /// What the terminal printed.
    TerminalOutput {
        id: i32,
        data: Vec<u8>,
    },
    TerminalClosed {
        id: i32,
        exit_code: i32,
    },
    /// The device's displays and the one that is shown.
    Displays {
        current: i32,
        displays: Vec<Display>,
    },
    /// One encoded picture of a display, as the device made it.
    Video {
        display: i32,
        codec: Codec,
        key: bool,
        pts: i64,
        data: Vec<u8>,
    },
    /// The pointer's picture on the device: RGBA, row after row.
    Cursor {
        id: u64,
        hot_x: i32,
        hot_y: i32,
        width: i32,
        height: i32,
        rgba: Vec<u8>,
    },
    /// The pointer changed to a picture sent before.
    CursorId(u64),
    /// Text copied on the device.
    ClipboardText(String),
    /// Something the device tells the person.
    Notice {
        kind: String,
        title: String,
        text: String,
    },
    /// The device wants its password (again): none was given, or the one given was wrong. The
    /// text is the device's. The page answers with [`Controller::login`].
    PasswordWanted(String),
    /// The device asks the person at it to accept this session (an attended session: a help grant,
    /// or a device that takes no password). The connection stays; the session starts with
    /// [`Action::Connected`] once they accept, and the device closes it if they decline.
    AwaitingAccept,
    /// The session cannot go on. The text is for the person.
    Failed(String),
    /// The person at the device asks for voice (SRM34). The page asks its person and answers
    /// with [`Controller::answer_voice`].
    VoiceRequest,
    /// Voice is on: both sides accepted. The device's sound follows ([`Action::AudioFormat`],
    /// [`Action::Audio`]); the page sends its own with [`Controller::audio_format`] and
    /// [`Controller::audio_frame`].
    VoiceOn,
    /// Voice is off: `declined` (the other side said no), `ended` (either side ended it).
    VoiceOff(String),
    /// The format of the device's sound while voice is on.
    AudioFormat { sample_rate: u32, channels: u32 },
    /// One Opus packet of the device's sound while voice is on.
    Audio(Vec<u8>),
}

/// Where voice stands in a desktop session (SRM34). Nothing starts without the other side's
/// accept: sound is passed on and sent only while [`Voice::On`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Voice {
    #[default]
    Off,
    /// This side asked, with that time stamp; waiting for the device's answer.
    Asking(i64),
    /// The device asked, with that time stamp; waiting for this side's person.
    Asked(i64),
    On,
}

/// One display of the device, in the device's own coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub name: String,
    pub cursor_embedded: bool,
}

/// One window of the device, as its list names it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WindowInfo {
    pub id: u64,
    pub app: String,
    pub title: String,
    /// The size of the window's picture, in pixels.
    pub width: i32,
    pub height: i32,
    pub minimized: bool,
    pub focused: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Vp9 = 1,
    Av1 = 2,
    Vp8 = 3,
    H264 = 4,
    H265 = 5,
}

/// What the session is for. The grant names the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Terminal,
    Desktop,
}

/// Whose servers the device is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Network {
    /// SuperRemote's: key exchanges with the servers, a grant, a post-quantum session.
    #[default]
    SuperRemote,
    /// RustDesk's: no exchange with the servers, an account token, the device's password.
    RustDesk,
}

/// The version a RustDesk server and device are told: the protocol level this code speaks.
pub const RUSTDESK_PROTOCOL_VERSION: &str = "1.5.3";

/// What the page can decode. The device encodes in one of these.
#[derive(Debug, Clone, Copy, Default)]
pub struct Decoding {
    pub vp9: bool,
    pub av1: bool,
    pub vp8: bool,
    pub h264: bool,
}

/// The keys held with a pointer or key event, as bits.
pub const MOD_SHIFT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_ALT: u32 = 4;
pub const MOD_META: u32 = 8;

fn modifiers(bits: u32) -> Vec<protobuf::EnumOrUnknown<ControlKey>> {
    [
        (MOD_SHIFT, ControlKey::Shift),
        (MOD_CONTROL, ControlKey::Control),
        (MOD_ALT, ControlKey::Alt),
        (MOD_META, ControlKey::Meta),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, key)| key.into())
    .collect()
}

fn display(d: &DisplayInfo) -> Display {
    Display {
        x: d.x,
        y: d.y,
        width: d.width,
        height: d.height,
        name: d.name.clone(),
        cursor_embedded: d.cursor_embedded,
    }
}

enum Stage {
    /// RustDesk's network: waiting for the page to say the rendezvous socket is open.
    Opening,
    /// Waiting for the server's side of the key exchange.
    ServerOffer,
    /// Asked for the device; waiting for the relay it names.
    Asked,
    /// Waiting for the relay's side of the key exchange.
    RelayOffer,
    /// Paired through the relay; waiting for the device's signed key.
    DeviceKey,
    /// Keys set; waiting for the device's challenge.
    Challenge,
    LoggingIn,
    Session,
    Over,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    /// The server's public key, base64, as the application has it built in.
    pub server_key: String,
    pub device_id: String,
    /// SuperRemote's network: the provider's grant for this person and device (`srg1.…`), which
    /// admits the controller; or, for a session by the device's password, the provider's relay
    /// ticket (`srt1.…`) for a device that belongs to nobody, or nothing. The server reads it;
    /// the device is shown it only if it is a grant.
    pub grant: String,
    /// Shown on the device as who is connected.
    pub my_name: String,
    pub kind: Kind,
    /// For a desktop: what the page decodes.
    pub decoding: Decoding,
    pub network: Network,
    /// RustDesk's network: the token of the signed-in RustDesk account.
    pub token: String,
    /// A session by the device's password (RustDesk's network, or SuperRemote's without a
    /// grant): the password. Empty asks the person at the device.
    pub password: String,
    /// For a desktop: the device's window the session shows by itself (DESIGN.md 3.6), or 0 for
    /// the whole desktop.
    pub window_id: u64,
}

pub struct Controller {
    config: Config,
    server_pk: [u8; 32],
    stage: Stage,
    rendezvous: Option<Seal>,
    relay: Option<Seal>,
    session: Option<Seal>,
    uuid: String,
    signed_id_pk: Vec<u8>,
    post_quantum: bool,
    /// The pin of the server's ML-DSA-65 key, if the page has one (SRM7).
    server_pq_pin: Option<Vec<u8>>,
    /// The pinned server signed the offer that vouched for the device.
    server_proved: bool,
    /// The device signed its identity message with the ML-DSA-65 key the server holds for it.
    device_proved: bool,
    /// RustDesk's network: the device's challenge, kept for a second try at the password.
    challenge: Option<(String, String)>,
    session_id: u64,
    displays: Vec<Display>,
    current_display: i32,
    voice: Voice,
}

/// The device's answers to a login that another password can mend.
/// The device's answer while its person decides on an attended session (RustDesk's own text).
const NO_PASSWORD_ACCESS: &str = "No Password Access";

fn wants_password(error: &str) -> bool {
    matches!(error, "Wrong Password" | "Empty Password")
}

fn failed(text: impl Into<String>) -> Vec<Action> {
    vec![Action::Failed(text.into())]
}

struct ServerAnswer {
    answer: Vec<u8>,
    seal: Seal,
}

/// The controller's answer to a server's signed key exchange offer, and the keys it gives.
/// A SuperRemote server always signs an ML-KEM-768 key; one that does not is refused.
fn answer_server(
    offer: &KeyExchange,
    server_pk: &[u8; 32],
    pq_pin: Option<&[u8]>,
) -> Result<ServerAnswer, String> {
    if offer.keys.len() != 1 {
        return Err("invalid key exchange message".into());
    }
    // With a pin the offer must carry the pinned ML-DSA-65 key and that key's signature of the
    // signed parameters (SRM7): a forged Ed25519 signature alone does not pass for the server.
    if let Some(pin) = pq_pin {
        if !crypto::pq_pinned(pin, &offer.pq_sign_pk) {
            return Err("the server did not show its post-quantum identity key".into());
        }
        if !crypto::pq_verify(
            &offer.pq_sign_pk,
            crypto::SERVER_KX_DOMAIN,
            &offer.signed_params,
            &offer.pq_signature,
        ) {
            return Err("the server's post-quantum signature does not verify".into());
        }
    }
    let their_pk = crypto::sign_open(&offer.keys[0], server_pk)
        .map_err(|_| "Signature mismatch in key exchange".to_string())?;
    let their_pk: [u8; 32] = their_pk
        .try_into()
        .map_err(|_| "wrong public key length in key exchange".to_string())?;
    let signed = crypto::sign_open(&offer.signed_params, server_pk)
        .map_err(|_| "missing or invalid signed key exchange parameters".to_string())?;
    let params = signed
        .strip_prefix(crypto::KX_PARAMS_DOMAIN)
        .and_then(|p| KxParams::parse_from_bytes(p).ok())
        .ok_or("missing or invalid signed key exchange parameters")?;
    if params.pk[..] != their_pk[..] || params.version != offer.version {
        return Err("key exchange version or public key does not match its signature".into());
    }
    if params.pq_kem_pk.is_empty() {
        return Err("the server offers no post-quantum key exchange".into());
    }
    let (asymmetric, symmetric, classic) = crypto::symmetric_key_msg(&their_pk);
    let picked = offer.version.min(crypto::KX_VERSION_LATEST);
    let (pq_ciphertext, key) = crypto::pq_initiate(&classic, &params.pq_kem_pk)?;
    let seal = Seal::new(
        key,
        &Transcript {
            initiator_pk: &asymmetric,
            responder_pk: &their_pk,
            advertised: offer.version,
            picked,
        },
    )?;
    let mut msg = RendezvousMessage::new();
    msg.set_key_exchange(KeyExchange {
        keys: vec![asymmetric, symmetric],
        version: picked,
        pq_ciphertext,
        ..Default::default()
    });
    Ok(ServerAnswer {
        answer: msg.write_to_bytes().map_err(|e| e.to_string())?,
        seal,
    })
}

impl Controller {
    pub fn new(config: Config) -> Result<Self, String> {
        use base64::Engine;
        let server_pk: [u8; 32] = base64::engine::general_purpose::STANDARD
            .decode(config.server_key.trim())
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or("invalid server key")?;
        let network = config.network;
        Ok(Self {
            config,
            server_pk,
            stage: match network {
                Network::SuperRemote => Stage::ServerOffer,
                Network::RustDesk => Stage::Opening,
            },
            challenge: None,
            rendezvous: None,
            relay: None,
            session: None,
            uuid: String::new(),
            signed_id_pk: Vec::new(),
            post_quantum: false,
            server_pq_pin: None,
            server_proved: false,
            device_proved: false,
            session_id: u64::from_le_bytes(crypto::random::<8>()) >> 1,
            displays: Vec::new(),
            current_display: 0,
            voice: Voice::Off,
        })
    }

    /// Holds the server to its ML-DSA-65 key (SRM7): `pin` is base64 of the key's pin, as the
    /// server writes it at start. From then on an offer of the rendezvous server or the relay
    /// that does not carry that key and its signature is refused. Before anything was received
    /// only; RustDesk's network has no such key and takes no pin.
    pub fn pin_server(&mut self, pin: &str) -> Result<(), String> {
        use base64::Engine;
        if self.rustdesk() {
            return Err("RustDesk's servers have no post-quantum identity key".into());
        }
        if !matches!(self.stage, Stage::ServerOffer) {
            return Err("the session has started".into());
        }
        let pin = base64::engine::general_purpose::STANDARD
            .decode(pin.trim())
            .ok()
            .filter(|p| p.len() == crypto::PQ_PIN_LEN)
            .ok_or("invalid server pin")?;
        self.server_pq_pin = Some(pin);
        Ok(())
    }

    fn conn_type(&self) -> ConnType {
        match self.config.kind {
            Kind::Terminal => ConnType::TERMINAL,
            Kind::Desktop => ConnType::DEFAULT_CONN,
        }
    }

    fn fail(&mut self, text: impl Into<String>) -> Vec<Action> {
        self.stage = Stage::Over;
        failed(text)
    }

    fn rustdesk(&self) -> bool {
        self.config.network == Network::RustDesk
    }

    /// The version told to servers and devices.
    /// Whether the device admits by its password or the person at it: on RustDesk's network
    /// always, on SuperRemote's when the page holds no grant.
    fn by_password(&self) -> bool {
        self.rustdesk() || !self.config.grant.starts_with("srg1.")
    }

    fn version(&self) -> String {
        if self.rustdesk() {
            RUSTDESK_PROTOCOL_VERSION.to_owned()
        } else {
            env!("CARGO_PKG_VERSION").to_owned()
        }
    }

    /// The rendezvous server's socket is open. A SuperRemote server speaks first; a RustDesk
    /// server waits for the request, which goes as it is (the socket is under TLS).
    pub fn rendezvous_open(&mut self) -> Vec<Action> {
        if !matches!(self.stage, Stage::Opening) {
            return Vec::new();
        }
        let mut msg = RendezvousMessage::new();
        msg.set_punch_hole_request(PunchHoleRequest {
            id: self.config.device_id.clone(),
            licence_key: self.config.server_key.trim().to_owned(),
            nat_type: NatType::SYMMETRIC.into(),
            conn_type: self.conn_type().into(),
            force_relay: true,
            version: self.version(),
            token: self.config.token.clone(),
            ..Default::default()
        });
        self.stage = Stage::Asked;
        vec![Action::Rendezvous(msg.write_to_bytes().unwrap_or_default())]
    }

    /// The relay's socket is open. As [`Controller::rendezvous_open`]: RustDesk's relay waits
    /// for the pairing request.
    pub fn relay_open(&mut self) -> Vec<Action> {
        if !self.rustdesk() || !matches!(self.stage, Stage::RelayOffer) {
            return Vec::new();
        }
        let mut msg = RendezvousMessage::new();
        msg.set_request_relay(RequestRelay {
            licence_key: self.config.server_key.trim().to_owned(),
            id: self.config.device_id.clone(),
            uuid: self.uuid.clone(),
            conn_type: self.conn_type().into(),
            token: self.config.token.clone(),
            ..Default::default()
        });
        self.stage = Stage::DeviceKey;
        vec![Action::Relay(msg.write_to_bytes().unwrap_or_default())]
    }

    /// A frame from the rendezvous server.
    pub fn rendezvous_in(&mut self, frame: &[u8]) -> Vec<Action> {
        match self.stage {
            Stage::ServerOffer => {
                let offer = match RendezvousMessage::parse_from_bytes(frame)
                    .ok()
                    .and_then(|m| m.union)
                {
                    Some(rendezvous_message::Union::KeyExchange(offer)) => offer,
                    _ => return self.fail("the server did not start the key exchange"),
                };
                let mut answered =
                    match answer_server(&offer, &self.server_pk, self.server_pq_pin.as_deref()) {
                        Ok(a) => a,
                        Err(e) => return self.fail(e),
                    };
                // The server that will vouch for the device's keys is the pinned one.
                self.server_proved = self.server_pq_pin.is_some();
                let mut msg = RendezvousMessage::new();
                msg.set_punch_hole_request(PunchHoleRequest {
                    id: self.config.device_id.clone(),
                    // A server run with a key takes requests that name it.
                    licence_key: self.config.server_key.trim().to_owned(),
                    // A browser has no socket to punch with: this sends the device to the relay.
                    nat_type: NatType::SYMMETRIC.into(),
                    conn_type: self.conn_type().into(),
                    force_relay: true,
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                    provider_grant: self.config.grant.clone(),
                    ..Default::default()
                });
                let request = answered
                    .seal
                    .seal(&msg.write_to_bytes().unwrap_or_default());
                self.rendezvous = Some(answered.seal);
                self.stage = Stage::Asked;
                vec![
                    Action::Rendezvous(answered.answer),
                    Action::Rendezvous(request),
                ]
            }
            Stage::Asked => {
                let rustdesk = self.rustdesk();
                let plain = match self.rendezvous.as_mut() {
                    Some(seal) => match seal.open(frame) {
                        Ok(p) => p,
                        Err(e) => return self.fail(e),
                    },
                    // RustDesk's server: nothing under keys of ours.
                    None if rustdesk => frame.to_vec(),
                    None => return Vec::new(),
                };
                if plain.len() <= 1 {
                    return Vec::new();
                }
                match RendezvousMessage::parse_from_bytes(&plain)
                    .ok()
                    .and_then(|m| m.union)
                {
                    Some(rendezvous_message::Union::PunchHoleResponse(ph)) => {
                        if !ph.other_failure.is_empty() {
                            return self.fail(ph.other_failure);
                        }
                        let text = match ph.failure.enum_value() {
                            // Also the answer for a bound device asked for without a valid grant.
                            Ok(punch_hole_response::Failure::ID_NOT_EXIST) => "ID does not exist",
                            Ok(punch_hole_response::Failure::OFFLINE) => {
                                "Remote desktop is offline"
                            }
                            Ok(punch_hole_response::Failure::LICENSE_MISMATCH) => "Key mismatch",
                            Ok(punch_hole_response::Failure::LICENSE_OVERUSE) => "Key overuse",
                            Err(_) => "Failed to connect",
                        };
                        // A RustDesk server answers a device that is there with where it is
                        // and its key, and leaves asking for the relay to the controller.
                        if self.rustdesk()
                            && !ph.relay_server.is_empty()
                            && (!ph.pk.is_empty() || !ph.socket_addr.is_empty())
                        {
                            self.signed_id_pk = ph.pk.to_vec();
                            self.uuid = crypto::uuid_v4();
                            let mut msg = RendezvousMessage::new();
                            msg.set_request_relay(RequestRelay {
                                id: self.config.device_id.clone(),
                                uuid: self.uuid.clone(),
                                relay_server: ph.relay_server.clone(),
                                secure: true,
                                licence_key: self.config.server_key.trim().to_owned(),
                                conn_type: self.conn_type().into(),
                                token: self.config.token.clone(),
                                ..Default::default()
                            });
                            return vec![Action::Rendezvous(
                                msg.write_to_bytes().unwrap_or_default(),
                            )];
                        }
                        self.fail(text)
                    }
                    Some(rendezvous_message::Union::RelayResponse(rr)) => {
                        if !rr.refuse_reason.is_empty() {
                            return self.fail(rr.refuse_reason);
                        }
                        if (rr.uuid.is_empty() && self.uuid.is_empty()) || rr.uuid.len() > 64 {
                            return self.fail("the device named no relay session");
                        }
                        if !rr.pk().is_empty() {
                            self.signed_id_pk = rr.pk().to_vec();
                        }
                        if self.signed_id_pk.is_empty() {
                            return self.fail("the server did not vouch for the device's key");
                        }
                        // The relay session is the one the device named, or the one this
                        // controller asked for.
                        if self.uuid.is_empty() || !self.rustdesk() {
                            self.uuid = rr.uuid.clone();
                        }
                        self.stage = Stage::RelayOffer;
                        vec![Action::CloseRendezvous, Action::OpenRelay(rr.relay_server)]
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// A frame from the relay: its key exchange first, then the device's own frames.
    pub fn relay_in(&mut self, frame: &[u8]) -> Vec<Action> {
        match self.stage {
            Stage::RelayOffer => {
                let offer = match RendezvousMessage::parse_from_bytes(frame)
                    .ok()
                    .and_then(|m| m.union)
                {
                    Some(rendezvous_message::Union::KeyExchange(offer)) => offer,
                    _ => return self.fail("the relay did not start the key exchange"),
                };
                let mut answered = match answer_server(&offer, &self.server_pk, self.server_pq_pin.as_deref()) {
                    Ok(a) => a,
                    Err(e) => return self.fail(e),
                };
                let mut msg = RendezvousMessage::new();
                msg.set_request_relay(RequestRelay {
                    licence_key: self.config.server_key.trim().to_owned(),
                    id: self.config.device_id.clone(),
                    uuid: self.uuid.clone(),
                    conn_type: self.conn_type().into(),
                    ..Default::default()
                });
                // Only the pairing request is under the relay's keys: what follows is the
                // session, sealed between the two ends.
                let request = answered
                    .seal
                    .seal(&msg.write_to_bytes().unwrap_or_default());
                self.relay = Some(answered.seal);
                self.stage = Stage::DeviceKey;
                vec![Action::Relay(answered.answer), Action::Relay(request)]
            }
            Stage::DeviceKey => self.device_key(frame),
            Stage::Challenge | Stage::LoggingIn | Stage::Session => self.session_in(frame),
            _ => Vec::new(),
        }
    }

    /// The device's key, signed by the device with the key the server vouched for.
    fn device_key(&mut self, frame: &[u8]) -> Vec<Action> {
        let id_pk = match crypto::sign_open(&self.signed_id_pk, &self.server_pk)
            .ok()
            .and_then(|b| IdPk::parse_from_bytes(&b).ok())
        {
            Some(v) if v.id == self.config.device_id && v.pk.len() == 32 => v,
            _ => return self.fail("the server's word for the device's key does not verify"),
        };
        let device_sign_pk: [u8; 32] = id_pk.pk[..].try_into().unwrap_or([0u8; 32]);
        let (signed, pq_signature) = match Message::parse_from_bytes(frame).ok().and_then(|m| m.union) {
            Some(message::Union::SignedId(si)) => (si.id, si.pq_signature),
            _ => return self.fail("the device did not send its key"),
        };
        // The server holds an ML-DSA-65 key for the device (SRM7): the device signs its identity
        // message with it, always. One that does not is not that device, or something between
        // took the signature out.
        if !self.rustdesk() && !id_pk.pq_sign_pk.is_empty() {
            if !crypto::pq_verify(
                &id_pk.pq_sign_pk,
                crypto::DEVICE_IDENTITY_DOMAIN,
                &signed,
                &pq_signature,
            ) {
                return self.fail("the device did not prove its post-quantum identity key");
            }
            self.device_proved = true;
        }
        let theirs = match crypto::sign_open(&signed, &device_sign_pk)
            .ok()
            .and_then(|b| IdPk::parse_from_bytes(&b).ok())
        {
            Some(v) if v.id == self.config.device_id && v.pk.len() == 32 => v,
            _ => return self.fail("the device's key does not verify"),
        };
        // A SuperRemote device signs an ML-KEM-768 key, and on SuperRemote's network a browser
        // controls no other. A RustDesk device signs none: RustDesk's exchange, and a session
        // that is not post-quantum.
        let post_quantum = !theirs.pq_kem_pk.is_empty();
        if !post_quantum && !self.rustdesk() {
            return self.fail("the device offers no post-quantum key exchange");
        }
        let their_pk: [u8; 32] = theirs.pk[..].try_into().unwrap_or([0u8; 32]);
        let (asymmetric, symmetric, classic) = crypto::symmetric_key_msg(&their_pk);
        let picked = theirs.kx_version.min(crypto::KX_VERSION_LATEST);
        let (pq_ciphertext, key) = if post_quantum {
            match crypto::pq_initiate(&classic, &theirs.pq_kem_pk) {
                Ok(v) => v,
                Err(e) => return self.fail(e),
            }
        } else {
            (Vec::new(), classic)
        };
        let seal = match Seal::new(
            key,
            &Transcript {
                initiator_pk: &asymmetric,
                responder_pk: &their_pk,
                advertised: theirs.kx_version,
                picked,
            },
        ) {
            Ok(s) => s,
            Err(e) => return self.fail(e),
        };
        let mut msg = Message::new();
        msg.set_public_key(PublicKey {
            asymmetric_value: asymmetric,
            symmetric_value: symmetric,
            kx_version: picked,
            pq_ciphertext,
            ..Default::default()
        });
        self.session = Some(seal);
        self.post_quantum = post_quantum;
        self.stage = Stage::Challenge;
        vec![Action::Relay(msg.write_to_bytes().unwrap_or_default())]
    }


    /// The login, after the device's challenge. With a grant, on SuperRemote's network, the grant
    /// is what admits this controller and no password is sent; otherwise the device's password
    /// is, hashed with the challenge, or none, which asks the person at the device.
    fn login_request(&mut self) -> Vec<Action> {
        let mut lr = LoginRequest {
            username: self.config.device_id.clone(),
            my_id: "web".to_owned(),
            my_name: self.config.my_name.clone(),
            my_platform: "Web".to_owned(),
            session_id: self.session_id,
            version: self.version(),
            ..Default::default()
        };
        if self.by_password() {
            if let (Some((salt, challenge)), false) =
                (self.challenge.as_ref(), self.config.password.is_empty())
            {
                lr.password =
                    crypto::password_proof(&self.config.password, salt, challenge).into();
            }
        } else {
            lr.provider_grant = self.config.grant.clone();
        }
        match self.config.kind {
            Kind::Terminal => {
                lr.union = Some(login_request::Union::Terminal(Terminal::default()));
            }
            Kind::Desktop => {
                let d = self.config.decoding;
                lr.option = Some(OptionMessage {
                    supported_decoding: Some(SupportedDecoding {
                        ability_vp9: d.vp9 as i32,
                        ability_av1: d.av1 as i32,
                        ability_vp8: d.vp8 as i32,
                        ability_h264: d.h264 as i32,
                        ..Default::default()
                    })
                    .into(),
                    // No sound in the page yet: the device need not send it.
                    disable_audio: BoolOption::Yes.into(),
                    ..Default::default()
                })
                .into();
                // The device sends the next picture when this one was taken: a slow
                // page or line is not flooded.
                lr.video_ack_required = true;
                // A session of one window: a device that cannot show it refuses the login.
                lr.window_id = self.config.window_id;
            }
        }
        let mut msg = Message::new();
        msg.set_login_request(lr);
        self.stage = Stage::LoggingIn;
        self.send(msg)
    }

    /// Another try at the device's password, after [`Action::PasswordWanted`].
    pub fn login(&mut self, password: &str) -> Vec<Action> {
        if !self.by_password() || !matches!(self.stage, Stage::LoggingIn) || self.challenge.is_none()
        {
            return Vec::new();
        }
        self.config.password = password.to_owned();
        self.login_request()
    }

    fn send(&mut self, msg: Message) -> Vec<Action> {
        match self.session.as_mut() {
            Some(seal) => vec![Action::Relay(
                seal.seal(&msg.write_to_bytes().unwrap_or_default()),
            )],
            None => Vec::new(),
        }
    }

    fn session_in(&mut self, frame: &[u8]) -> Vec<Action> {
        let Some(seal) = self.session.as_mut() else {
            return Vec::new();
        };
        let plain = match seal.open(frame) {
            Ok(p) => p,
            Err(e) => return self.fail(e),
        };
        if plain.len() <= 1 {
            return Vec::new();
        }
        let Some(union) = Message::parse_from_bytes(&plain).ok().and_then(|m| m.union) else {
            return Vec::new();
        };
        match union {
            message::Union::Hash(hash) => {
                self.challenge = Some((hash.salt, hash.challenge));
                self.login_request()
            }
            message::Union::LoginResponse(lr)
                if self.by_password() && lr.has_error() && wants_password(lr.error()) =>
            {
                // The device keeps the connection for another try.
                vec![Action::PasswordWanted(lr.error().to_owned())]
            }
            message::Union::LoginResponse(lr) if lr.has_error() && lr.error() == NO_PASSWORD_ACCESS => {
                // As RustDesk's own controller: the device waits for its person and keeps the
                // connection; its LoginResponse with the peer's info follows the acceptance.
                vec![Action::AwaitingAccept]
            }

            message::Union::LoginResponse(mut lr) => {
                if lr.has_error() {
                    let text = lr.take_error();
                    return self.fail(text);
                }
                let pi = lr.take_peer_info();
                self.stage = Stage::Session;
                let mut actions = vec![Action::Connected {
                    hostname: pi.hostname.clone(),
                    username: pi.username.clone(),
                    platform: pi.platform.clone(),
                    post_quantum: self.post_quantum,
                    pq_authenticated: self.post_quantum && self.server_proved && self.device_proved,
                    // The device writes its additions as compact JSON (serde_json).
                    window_sessions: pi
                        .platform_additions
                        .replace(' ', "")
                        .contains("\"sr_window_sessions\":true"),
                }];
                if self.config.kind == Kind::Desktop {
                    self.displays = pi.displays.iter().map(display).collect();
                    self.current_display = pi.current_display;
                    actions.push(self.displays_action());
                }
                actions
            }
            message::Union::PeerInfo(pi) if self.config.kind == Kind::Desktop => {
                // The displays changed (one plugged in, the resolution set).
                self.displays = pi.displays.iter().map(display).collect();
                if (pi.current_display as usize) < self.displays.len() {
                    self.current_display = pi.current_display;
                }
                vec![self.displays_action()]
            }
            message::Union::VideoFrame(vf) => {
                let shown = vf.display;
                let (codec, frames): (Codec, EncodedVideoFrames) = match vf.union {
                    Some(video_frame::Union::Vp9s(f)) => (Codec::Vp9, f),
                    Some(video_frame::Union::Av1s(f)) => (Codec::Av1, f),
                    Some(video_frame::Union::Vp8s(f)) => (Codec::Vp8, f),
                    Some(video_frame::Union::H264s(f)) => (Codec::H264, f),
                    Some(video_frame::Union::H265s(f)) => (Codec::H265, f),
                    _ => return Vec::new(),
                };
                frames
                    .frames
                    .into_iter()
                    .map(|f| Action::Video {
                        display: shown,
                        codec,
                        key: f.key,
                        pts: f.pts,
                        data: f.data.to_vec(),
                    })
                    .collect()
            }
            message::Union::CursorData(cd) => {
                let rgba = match decompress(&cd.colors) {
                    Ok(v) => v,
                    Err(_) => return Vec::new(),
                };
                if cd.width <= 0
                    || cd.height <= 0
                    || rgba.len() != cd.width as usize * cd.height as usize * 4
                {
                    return Vec::new();
                }
                vec![Action::Cursor {
                    id: cd.id,
                    hot_x: cd.hotx,
                    hot_y: cd.hoty,
                    width: cd.width,
                    height: cd.height,
                    rgba,
                }]
            }
            message::Union::WindowList(l) if !l.request => vec![Action::Windows {
                supported: l.supported,
                windows: l
                    .windows
                    .into_iter()
                    .filter(|w| w.id != 0)
                    .map(|w| WindowInfo {
                        id: w.id,
                        app: w.app,
                        title: w.title,
                        width: w.width,
                        height: w.height,
                        minimized: w.minimized,
                        focused: w.focused,
                    })
                    .collect(),
            }],
            message::Union::CursorId(id) => vec![Action::CursorId(id)],
            message::Union::Clipboard(cb) => clipboard_text(&cb).into_iter().collect(),
            message::Union::MultiClipboards(all) => all
                .clipboards
                .iter()
                .find_map(clipboard_text)
                .into_iter()
                .collect(),
            message::Union::MessageBox(mb) => vec![Action::Notice {
                kind: mb.msgtype,
                title: mb.title,
                text: mb.text,
            }],
            message::Union::Misc(m) => match m.union {
                Some(misc::Union::SwitchDisplay(sd)) => self.switched(sd),
                Some(misc::Union::CloseReason(reason)) => self.fail(reason),
                Some(misc::Union::AudioFormat(f)) if self.voice == Voice::On => {
                    vec![Action::AudioFormat {
                        sample_rate: f.sample_rate,
                        channels: f.channels,
                    }]
                }
                _ => Vec::new(),
            },
            message::Union::AudioFrame(f) if self.voice == Voice::On => {
                vec![Action::Audio(f.data.to_vec())]
            }
            message::Union::VoiceCallRequest(r) if self.config.kind == Kind::Desktop => {
                self.voice_request_in(r)
            }
            message::Union::VoiceCallResponse(r) if self.config.kind == Kind::Desktop => {
                self.voice_response_in(r)
            }
            message::Union::TestDelay(t) => {
                // The device measures the round trip; its probe goes back as it came.
                if t.from_client {
                    return Vec::new();
                }
                let mut msg = Message::new();
                msg.set_test_delay(t);
                self.send(msg)
            }
            message::Union::TerminalResponse(tr) => match tr.union {
                Some(terminal_response::Union::Opened(o)) => vec![Action::TerminalOpened {
                    id: o.terminal_id,
                    success: o.success,
                    message: o.message,
                }],
                Some(terminal_response::Union::Data(d)) => {
                    let data = if d.compressed {
                        match decompress(&d.data) {
                            Ok(v) => v,
                            Err(e) => return failed(e),
                        }
                    } else {
                        d.data
                    };
                    vec![Action::TerminalOutput {
                        id: d.terminal_id,
                        data,
                    }]
                }
                Some(terminal_response::Union::Closed(c)) => vec![Action::TerminalClosed {
                    id: c.terminal_id,
                    exit_code: c.exit_code,
                }],
                Some(terminal_response::Union::Error(e)) => vec![Action::TerminalOpened {
                    id: e.terminal_id,
                    success: false,
                    message: e.message,
                }],
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn displays_action(&self) -> Action {
        Action::Displays {
            current: self.current_display,
            displays: self.displays.clone(),
        }
    }

    /// The device shows another display, or the shown one changed its size.
    fn switched(&mut self, sd: SwitchDisplay) -> Vec<Action> {
        let shown = Display {
            x: sd.x,
            y: sd.y,
            width: sd.width,
            height: sd.height,
            name: String::new(),
            cursor_embedded: sd.cursor_embedded,
        };
        let at = sd.display.max(0) as usize;
        if at < self.displays.len() {
            let name = std::mem::take(&mut self.displays[at].name);
            self.displays[at] = Display { name, ..shown };
        } else if at == self.displays.len() {
            self.displays.push(shown);
        } else {
            return Vec::new();
        }
        self.current_display = at as i32;
        vec![self.displays_action()]
    }

    fn desktop(&mut self, msg: Message) -> Vec<Action> {
        if !matches!(self.stage, Stage::Session) || self.config.kind != Kind::Desktop {
            return Vec::new();
        }
        self.send(msg)
    }

    fn misc(&mut self, union: misc::Union) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_misc(Misc {
            union: Some(union),
            ..Default::default()
        });
        self.desktop(msg)
    }

    /// Sets the device's window a desktop session shows by itself (0: the whole desktop).
    /// Before the session starts; afterwards it changes nothing.
    pub fn set_window(&mut self, window_id: u64) {
        let started = matches!(self.stage, Stage::LoggingIn | Stage::Session | Stage::Over);
        if self.config.kind == Kind::Desktop && !started {
            self.config.window_id = window_id;
        }
    }

    /// Asks the device for its windows: the answer is [`Action::Windows`]. A device that cannot
    /// list them, or a session without the keyboard and mouse, sends none.
    pub fn request_windows(&mut self) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_window_list(WindowList {
            request: true,
            ..Default::default()
        });
        self.desktop(msg)
    }

    /// A session of one window asks its window to take a picture size in pixels (0, 0: as it
    /// is) and, with `focus`, to come to the front. Other sessions send nothing.
    pub fn window_action(&mut self, width: i32, height: i32, focus: bool) -> Vec<Action> {
        if self.config.window_id == 0 {
            return Vec::new();
        }
        let mut msg = Message::new();
        msg.set_window_action(WindowAction {
            width: width.max(0),
            height: height.max(0),
            focus,
            ..Default::default()
        });
        self.desktop(msg)
    }

    /// Where voice stands (SRM34).
    pub fn voice(&self) -> Voice {
        self.voice
    }

    /// Whether the device sends its sound: only while voice is on. The login says no sound
    /// (a page plays none outside voice); voice turns it on for its time and off again.
    fn sound(&mut self, on: bool) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_misc(Misc {
            union: Some(misc::Union::Option(OptionMessage {
                disable_audio: if on { BoolOption::No } else { BoolOption::Yes }.into(),
                ..Default::default()
            })),
            ..Default::default()
        });
        self.desktop(msg)
    }

    fn voice_call_request(&mut self, req_timestamp: i64, is_connect: bool) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_voice_call_request(VoiceCallRequest {
            req_timestamp,
            is_connect,
            ..Default::default()
        });
        self.desktop(msg)
    }

    /// Asks the person at the device for voice (SRM34), as the application asks. `now_ms` is
    /// the page's clock: the device's answer must carry it back. Nothing is sent while a
    /// request is open or voice is on.
    pub fn request_voice(&mut self, now_ms: i64) -> Vec<Action> {
        if self.voice != Voice::Off
            || !matches!(self.stage, Stage::Session)
            || self.config.kind != Kind::Desktop
        {
            return Vec::new();
        }
        let stamp = now_ms.max(1);
        let out = self.voice_call_request(stamp, true);
        if !out.is_empty() {
            self.voice = Voice::Asking(stamp);
        }
        out
    }

    /// This side's person answers the device's request for voice. Only while one is open.
    pub fn answer_voice(&mut self, accept: bool, now_ms: i64) -> Vec<Action> {
        let Voice::Asked(stamp) = self.voice else {
            return Vec::new();
        };
        let mut msg = Message::new();
        msg.set_voice_call_response(VoiceCallResponse {
            accepted: accept,
            req_timestamp: stamp,
            ack_timestamp: now_ms,
            ..Default::default()
        });
        let mut out = self.desktop(msg);
        if accept {
            self.voice = Voice::On;
            out.extend(self.sound(true));
            out.push(Action::VoiceOn);
        } else {
            self.voice = Voice::Off;
            out.push(Action::VoiceOff("declined".into()));
        }
        out
    }

    /// Ends voice, or withdraws this side's request: the device is told, and its sound stops.
    pub fn end_voice(&mut self) -> Vec<Action> {
        let was = std::mem::take(&mut self.voice);
        match was {
            Voice::Off => Vec::new(),
            Voice::Asked(stamp) => {
                // An open request of the device is answered no.
                self.voice = Voice::Asked(stamp);
                self.answer_voice(false, stamp)
            }
            Voice::Asking(stamp) => {
                let mut out = self.voice_call_request(stamp, false);
                out.push(Action::VoiceOff("ended".into()));
                out
            }
            Voice::On => {
                let mut out = self.voice_call_request(0, false);
                out.extend(self.sound(false));
                out.push(Action::VoiceOff("ended".into()));
                out
            }
        }
    }

    /// The format of this side's sound, sent before its first packet. Only while voice is on.
    pub fn audio_format(&mut self, sample_rate: u32, channels: u32) -> Vec<Action> {
        if self.voice != Voice::On {
            return Vec::new();
        }
        self.misc(misc::Union::AudioFormat(AudioFormat {
            sample_rate,
            channels,
            ..Default::default()
        }))
    }

    /// One Opus packet of this side's sound. Only while voice is on.
    pub fn audio_frame(&mut self, data: &[u8]) -> Vec<Action> {
        if self.voice != Voice::On || data.is_empty() {
            return Vec::new();
        }
        let mut msg = Message::new();
        msg.set_audio_frame(AudioFrame {
            data: data.to_vec().into(),
            ..Default::default()
        });
        self.desktop(msg)
    }

    fn voice_request_in(&mut self, r: VoiceCallRequest) -> Vec<Action> {
        if !r.is_connect {
            // The device ended voice or withdrew its request.
            return match std::mem::take(&mut self.voice) {
                Voice::Off => Vec::new(),
                Voice::On => {
                    let mut out = self.sound(false);
                    out.push(Action::VoiceOff("ended".into()));
                    out
                }
                Voice::Asking(_) | Voice::Asked(_) => vec![Action::VoiceOff("ended".into())],
            };
        }
        match self.voice {
            Voice::Off => {
                self.voice = Voice::Asked(if r.req_timestamp != 0 { r.req_timestamp } else { 1 });
                vec![Action::VoiceRequest]
            }
            // Both asked at once: each side has said yes by asking.
            Voice::Asking(_) => {
                self.voice = Voice::Asked(if r.req_timestamp != 0 { r.req_timestamp } else { 1 });
                self.answer_voice(true, r.req_timestamp)
            }
            Voice::Asked(_) | Voice::On => Vec::new(),
        }
    }

    fn voice_response_in(&mut self, r: VoiceCallResponse) -> Vec<Action> {
        // An answer to no request of this side, or to another one, changes nothing.
        let Voice::Asking(stamp) = self.voice else {
            return Vec::new();
        };
        if r.req_timestamp != stamp {
            return Vec::new();
        }
        if r.accepted {
            self.voice = Voice::On;
            let mut out = self.sound(true);
            out.push(Action::VoiceOn);
            out
        } else {
            self.voice = Voice::Off;
            vec![Action::VoiceOff("declined".into())]
        }
    }

    /// A picture was taken: the device may send the next.
    pub fn video_received(&mut self) -> Vec<Action> {
        self.misc(misc::Union::VideoReceived(true))
    }

    /// Asks for a whole picture again (after the decoder lost its place).
    pub fn refresh_video(&mut self) -> Vec<Action> {
        self.misc(misc::Union::RefreshVideo(true))
    }

    pub fn switch_display(&mut self, display: i32) -> Vec<Action> {
        self.misc(misc::Union::SwitchDisplay(SwitchDisplay {
            display,
            ..Default::default()
        }))
    }

    /// Shows these displays and no others, each in its own stream of pictures.
    pub fn capture_displays(&mut self, set: &[i32]) -> Vec<Action> {
        self.misc(misc::Union::CaptureDisplays(CaptureDisplays {
            set: set.to_vec(),
            ..Default::default()
        }))
    }

    /// Asks for a whole picture of one display.
    pub fn refresh_video_display(&mut self, display: i32) -> Vec<Action> {
        self.misc(misc::Union::RefreshVideoDisplay(display))
    }

    /// A pointer event. `mask` is the application's: the kind (0 move, 1 down, 2 up, 3 wheel)
    /// and, from the fourth bit, the button (1 left, 2 right, 4 middle). `x` and `y` are the
    /// device's own coordinates, or the wheel's steps.
    pub fn mouse(&mut self, mask: i32, x: i32, y: i32, mods: u32) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_mouse_event(MouseEvent {
            mask,
            x,
            y,
            modifiers: modifiers(mods),
            ..Default::default()
        });
        self.desktop(msg)
    }

    fn key(&mut self, union: key_event::Union, down: bool, mods: u32) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_key_event(KeyEvent {
            down,
            union: Some(union),
            modifiers: modifiers(mods),
            ..Default::default()
        });
        self.desktop(msg)
    }

    /// A key that is not a character (`ControlKey`'s number), down or up.
    pub fn key_control(&mut self, control_key: i32, down: bool, mods: u32) -> Vec<Action> {
        self.key(
            key_event::Union::ControlKey(protobuf::EnumOrUnknown::from_i32(control_key)),
            down,
            mods,
        )
    }

    /// A character key, down or up.
    pub fn key_char(&mut self, chr: u32, down: bool, mods: u32) -> Vec<Action> {
        self.key(key_event::Union::Chr(chr), down, mods)
    }

    /// Text as it is, whatever keys would make it (composed input, pasted text).
    pub fn key_text(&mut self, text: &str) -> Vec<Action> {
        self.key(key_event::Union::Seq(text.to_owned()), true, 0)
    }

    /// Text copied in the page, for the device's clipboard.
    pub fn clipboard(&mut self, text: &str) -> Vec<Action> {
        let mut msg = Message::new();
        msg.set_clipboard(Clipboard {
            content: text.as_bytes().to_vec().into(),
            format: ClipboardFormat::Text.into(),
            ..Default::default()
        });
        self.desktop(msg)
    }

    fn terminal(&mut self, action: terminal_action::Union) -> Vec<Action> {
        if !matches!(self.stage, Stage::Session) {
            return Vec::new();
        }
        let mut msg = Message::new();
        msg.set_terminal_action(TerminalAction {
            union: Some(action),
            ..Default::default()
        });
        self.send(msg)
    }

    pub fn open_terminal(&mut self, id: i32, rows: u32, cols: u32) -> Vec<Action> {
        self.terminal(terminal_action::Union::Open(OpenTerminal {
            terminal_id: id,
            rows,
            cols,
            ..Default::default()
        }))
    }

    pub fn terminal_input(&mut self, id: i32, data: &[u8]) -> Vec<Action> {
        self.terminal(terminal_action::Union::Data(TerminalData {
            terminal_id: id,
            data: data.to_vec(),
            ..Default::default()
        }))
    }

    pub fn resize_terminal(&mut self, id: i32, rows: u32, cols: u32) -> Vec<Action> {
        self.terminal(terminal_action::Union::Resize(ResizeTerminal {
            terminal_id: id,
            rows,
            cols,
            ..Default::default()
        }))
    }

    pub fn close_terminal(&mut self, id: i32) -> Vec<Action> {
        self.terminal(terminal_action::Union::Close(CloseTerminal {
            terminal_id: id,
            ..Default::default()
        }))
    }
}

/// The text of a clipboard message, if it carries text.
fn clipboard_text(cb: &Clipboard) -> Option<Action> {
    if cb.format.enum_value() != Ok(ClipboardFormat::Text) {
        return None;
    }
    let bytes = if cb.compress {
        decompress(&cb.content).ok()?
    } else {
        cb.content.to_vec()
    };
    String::from_utf8(bytes).ok().map(Action::ClipboardText)
}

fn decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    ruzstd::StreamingDecoder::new(data)
        .map_err(|e| format!("compressed data: {e}"))?
        .read_to_end(&mut out)
        .map_err(|e| format!("compressed data: {e}"))?;
    Ok(out)
}
