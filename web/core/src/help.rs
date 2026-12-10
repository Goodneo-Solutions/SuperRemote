//! The help channel (DESIGN.md §3.8, SRM35): typing between a provider's staff member and a
//! visitor of a provider's client's website, browser to browser, through the relay.
//!
//! A help pair is one staff member and the visitor. The provider gives both ends the same pair
//! `{uuid, secret, relay}` over HTTPS; the secret never reaches the relay. Each end opens a relay
//! leg as the controller does (the relay's own key exchange, then `RequestRelay{uuid}`), and the
//! relay joins the two legs with the same uuid. Inside the joined pipe the two ends run their own
//! exchange, which the relay cannot read or alter unseen:
//!
//! 1. The staff member (initiator) sends `hello` = `0x01 ‖ X25519 public key (32) ‖ ML-KEM-768
//!    encapsulation key (1184)`.
//! 2. The visitor (responder) answers `answer` = `0x02 ‖ X25519 public key (32) ‖ ML-KEM-768
//!    ciphertext (1088)`.
//! 3. Both derive `HKDF-SHA256(ikm = X25519 secret ‖ ML-KEM secret, salt = pair secret,
//!    info = "superremote-help-v1" ‖ SHA-256(transcript))`, 64 bytes: the first 32 are the key
//!    from the initiator to the responder, the last 32 the other direction. The transcript is
//!    `"superremote-help-v1" ‖ len(uuid) as u8 ‖ uuid ‖ hello ‖ answer`.
//! 4. The first sealed frame each way is the key confirmation, a fixed label per direction. A
//!    frame that does not open, or a wrong label, closes the channel: a wrong pair secret ends
//!    here, as does anything the relay changed.
//!
//! Every later frame is ChaCha20-Poly1305 under the direction's key, with the frame's number in
//! that direction as the nonce (0 is the confirmation), so a frame dropped, repeated or reordered
//! does not open either. A frame's plaintext is the page's JSON (`{t:"chat",…}`, `{t:"typing"}`,
//! `{t:"file",…}`, `{t:"bye"}`); the channel does not read it. An empty frame is a heartbeat: the
//! relay drops a pair that is silent for 30 s and never passes an empty frame on.
//!
//! The channel is secret while either X25519 or ML-KEM-768 holds, and only the two holders of the
//! pair secret can complete it.

use crate::crypto;
use crate::protos::rendezvous::{rendezvous_message, RendezvousMessage, RequestRelay};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305,
};
use curve25519_dalek::montgomery::MontgomeryPoint;
use ml_kem::{
    kem::{Decapsulate, Encapsulate, Kem, KeyExport, TryKeyInit},
    ml_kem_768::{DecapsulationKey, EncapsulationKey},
    MlKem768,
};
use protobuf::Message as _;
use sha2::{Digest, Sha256};

pub const CONTEXT: &[u8] = b"superremote-help-v1";
const HELLO: u8 = 1;
const ANSWER: u8 = 2;
const X25519_LEN: usize = 32;
const EK_LEN: usize = crypto::ENCAPSULATION_KEY_LEN;
const CT_LEN: usize = 1088;
pub const HELLO_LEN: usize = 1 + X25519_LEN + EK_LEN;
pub const ANSWER_LEN: usize = 1 + X25519_LEN + CT_LEN;
const CONFIRM_INITIATOR: &[u8] = b"superremote-help-v1 confirm staff";
const CONFIRM_RESPONDER: &[u8] = b"superremote-help-v1 confirm visitor";
/// The largest plaintext of one frame. A chat line is far smaller; files go to the provider.
pub const MAX_PLAINTEXT: usize = 64 * 1024;

/// Which end of the pair this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The staff member: starts the exchange.
    Staff,
    /// The visitor: answers it.
    Visitor,
}

impl Role {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "staff" => Ok(Role::Staff),
            "visitor" => Ok(Role::Visitor),
            _ => Err("the role is staff or visitor".into()),
        }
    }
}

/// Why a channel closed. The page shows its own words for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The relay's key exchange failed or did not come: not this project's relay, or a forged one.
    Relay,
    /// The other end's exchange or confirmation did not verify: a wrong pair secret, or the
    /// pipe was altered.
    AuthFailed,
    /// A frame did not open once the channel was secure: altered, dropped, repeated or reordered.
    Tampered,
    /// The other end sent something that is not this protocol.
    Protocol,
}

impl Reason {
    pub fn code(self) -> &'static str {
        match self {
            Reason::Relay => "relay_failed",
            Reason::AuthFailed => "auth_failed",
            Reason::Tampered => "tampered",
            Reason::Protocol => "protocol",
        }
    }
}

/// What the page does next.
#[derive(Debug, Clone, PartialEq)]
pub enum HelpAction {
    /// A frame for the relay's socket.
    Send(Vec<u8>),
    /// Both ends proved the pair's keys: messages may go both ways.
    Secure,
    /// A message of the other end (the page's JSON, as it was sent).
    Message(Vec<u8>),
    /// The channel is over; the page closes the socket.
    Closed(Reason),
}

enum Stage {
    /// Waiting for the relay's side of its key exchange.
    RelayOffer,
    /// Staff: hello sent, waiting for the answer.
    AwaitAnswer,
    /// Visitor: waiting for the hello.
    AwaitHello,
    /// Keys set and this end's confirmation sent; waiting for the other end's.
    AwaitConfirm,
    Secure,
    Over,
}

/// One end's keys for one direction and that direction's frame counter.
struct Direction {
    aead: ChaCha20Poly1305,
    count: u64,
}

impl Direction {
    fn new(key: &[u8; 32]) -> Self {
        Self {
            aead: ChaCha20Poly1305::new(key.into()),
            count: 0,
        }
    }

    fn nonce(count: u64) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&count.to_be_bytes());
        n
    }

    fn seal(&mut self, data: &[u8]) -> Vec<u8> {
        let out = self
            .aead
            .encrypt(&Self::nonce(self.count).into(), data)
            .expect("sealing a frame");
        self.count += 1;
        out
    }

    fn open(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        let out = self
            .aead
            .decrypt(&Self::nonce(self.count).into(), data)
            .ok()?;
        self.count += 1;
        Some(out)
    }
}

pub struct HelpChannel {
    role: Role,
    server_pk: [u8; 32],
    server_key: String,
    server_pq_pin: Option<Vec<u8>>,
    uuid: String,
    secret: [u8; 32],
    stage: Stage,
    x_sk: [u8; 32],
    dk: Option<DecapsulationKey>,
    hello: Vec<u8>,
    send: Option<Direction>,
    recv: Option<Direction>,
}

fn decode_secret(text: &str) -> Result<[u8; 32], String> {
    use base64::Engine;
    let text = text.trim().trim_end_matches('=');
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| "the pair secret is not 32 bytes of base64url".to_string())
}

fn valid_uuid(uuid: &str) -> bool {
    !uuid.is_empty()
        && uuid.len() <= 64
        && uuid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// X25519, refusing a shared secret of all zeros (a low-order public key).
fn x25519(sk: [u8; 32], their_pk: &[u8]) -> Option<[u8; 32]> {
    let pk: [u8; 32] = their_pk.try_into().ok()?;
    let shared = MontgomeryPoint(pk).mul_clamped(sk).to_bytes();
    if shared.iter().all(|&b| b == 0) {
        return None;
    }
    Some(shared)
}

/// The two direction keys: (initiator → responder, responder → initiator).
pub fn derive(
    x_shared: &[u8; 32],
    kem_shared: &[u8],
    secret: &[u8; 32],
    uuid: &str,
    hello: &[u8],
    answer: &[u8],
) -> ([u8; 32], [u8; 32]) {
    let mut h = Sha256::new();
    h.update(CONTEXT);
    h.update([uuid.len() as u8]);
    h.update(uuid.as_bytes());
    h.update(hello);
    h.update(answer);
    let transcript = h.finalize();
    let mut ikm = Vec::with_capacity(32 + kem_shared.len());
    ikm.extend_from_slice(x_shared);
    ikm.extend_from_slice(kem_shared);
    let mut info = Vec::with_capacity(CONTEXT.len() + 32);
    info.extend_from_slice(CONTEXT);
    info.extend_from_slice(&transcript);
    let mut okm = [0u8; 64];
    hkdf::Hkdf::<Sha256>::new(Some(secret), &ikm)
        .expand(&info, &mut okm)
        .expect("64 bytes of HKDF-SHA256");
    let mut i2r = [0u8; 32];
    let mut r2i = [0u8; 32];
    i2r.copy_from_slice(&okm[..32]);
    r2i.copy_from_slice(&okm[32..]);
    (i2r, r2i)
}

impl HelpChannel {
    /// `server_key`: the SuperRemote server's public key (base64), with which the relay signs its
    /// key exchange; `uuid` and `secret`: the pair the provider gave this end.
    pub fn new(server_key: &str, uuid: &str, secret: &str, role: Role) -> Result<Self, String> {
        use base64::Engine;
        let server_pk: [u8; 32] = base64::engine::general_purpose::STANDARD
            .decode(server_key.trim())
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or("invalid server key")?;
        if !valid_uuid(uuid) {
            return Err("invalid pair uuid".into());
        }
        Ok(Self {
            role,
            server_pk,
            server_key: server_key.trim().to_owned(),
            server_pq_pin: None,
            uuid: uuid.to_owned(),
            secret: decode_secret(secret)?,
            stage: Stage::RelayOffer,
            x_sk: crypto::random::<32>(),
            dk: None,
            hello: Vec::new(),
            send: None,
            recv: None,
        })
    }

    /// Holds the relay to the server's ML-DSA-65 key (SRM7), as [`crate::Controller::pin_server`].
    pub fn pin_server(&mut self, pin: &str) -> Result<(), String> {
        use base64::Engine;
        if !matches!(self.stage, Stage::RelayOffer) {
            return Err("the channel has started".into());
        }
        let pin = base64::engine::general_purpose::STANDARD
            .decode(pin.trim())
            .ok()
            .filter(|p| p.len() == crypto::PQ_PIN_LEN)
            .ok_or("invalid server pin")?;
        self.server_pq_pin = Some(pin);
        Ok(())
    }

    pub fn role(&self) -> Role {
        self.role
    }

    pub fn is_secure(&self) -> bool {
        matches!(self.stage, Stage::Secure)
    }

    fn close(&mut self, reason: Reason) -> Vec<HelpAction> {
        self.stage = Stage::Over;
        self.send = None;
        self.recv = None;
        self.dk = None;
        vec![HelpAction::Closed(reason)]
    }

    /// The channel's keys from the two exchange messages; answers this end's confirmation.
    fn keys(
        &mut self,
        x_shared: [u8; 32],
        kem_shared: &[u8],
        hello: &[u8],
        answer: &[u8],
    ) -> Vec<u8> {
        let (i2r, r2i) = derive(
            &x_shared,
            kem_shared,
            &self.secret,
            &self.uuid,
            hello,
            answer,
        );
        let (send, recv, confirm) = match self.role {
            Role::Staff => (i2r, r2i, CONFIRM_INITIATOR),
            Role::Visitor => (r2i, i2r, CONFIRM_RESPONDER),
        };
        let mut send = Direction::new(&send);
        let frame = send.seal(confirm);
        self.send = Some(send);
        self.recv = Some(Direction::new(&recv));
        self.stage = Stage::AwaitConfirm;
        frame
    }

    /// A frame from the relay's socket.
    pub fn relay_in(&mut self, frame: &[u8]) -> Vec<HelpAction> {
        if frame.is_empty() && !matches!(self.stage, Stage::RelayOffer) {
            return Vec::new();
        }
        match self.stage {
            Stage::RelayOffer => self.relay_offer(frame),
            Stage::AwaitHello => self.hello_in(frame),
            Stage::AwaitAnswer => self.answer_in(frame),
            Stage::AwaitConfirm => {
                let expected = match self.role {
                    Role::Staff => CONFIRM_RESPONDER,
                    Role::Visitor => CONFIRM_INITIATOR,
                };
                match self.recv.as_mut().and_then(|r| r.open(frame)) {
                    Some(label) if label == expected => {
                        self.stage = Stage::Secure;
                        vec![HelpAction::Secure]
                    }
                    _ => self.close(Reason::AuthFailed),
                }
            }
            Stage::Secure => match self.recv.as_mut().and_then(|r| r.open(frame)) {
                Some(message) => vec![HelpAction::Message(message)],
                None => self.close(Reason::Tampered),
            },
            Stage::Over => Vec::new(),
        }
    }

    fn relay_offer(&mut self, frame: &[u8]) -> Vec<HelpAction> {
        let offer = match RendezvousMessage::parse_from_bytes(frame)
            .ok()
            .and_then(|m| m.union)
        {
            Some(rendezvous_message::Union::KeyExchange(offer)) => offer,
            _ => return self.close(Reason::Relay),
        };
        let mut answered =
            match crate::answer_server(&offer, &self.server_pk, self.server_pq_pin.as_deref()) {
                Ok(a) => a,
                Err(_) => return self.close(Reason::Relay),
            };
        let mut msg = RendezvousMessage::new();
        msg.set_request_relay(RequestRelay {
            licence_key: self.server_key.clone(),
            uuid: self.uuid.clone(),
            ..Default::default()
        });
        let request = answered
            .seal
            .seal(&msg.write_to_bytes().unwrap_or_default());
        let mut out = vec![HelpAction::Send(answered.answer), HelpAction::Send(request)];
        match self.role {
            // The relay holds the hello until the visitor's leg comes, then passes it on.
            Role::Staff => {
                let (dk, ek) = MlKem768::generate_keypair();
                let x_pk = MontgomeryPoint::mul_base_clamped(self.x_sk).to_bytes();
                let mut hello = Vec::with_capacity(HELLO_LEN);
                hello.push(HELLO);
                hello.extend_from_slice(&x_pk);
                hello.extend_from_slice(ek.to_bytes().as_slice());
                self.dk = Some(dk);
                self.hello = hello.clone();
                self.stage = Stage::AwaitAnswer;
                out.push(HelpAction::Send(hello));
            }
            Role::Visitor => self.stage = Stage::AwaitHello,
        }
        out
    }

    fn hello_in(&mut self, hello: &[u8]) -> Vec<HelpAction> {
        if hello.len() != HELLO_LEN || hello[0] != HELLO {
            return self.close(Reason::Protocol);
        }
        let Some(x_shared) = x25519(self.x_sk, &hello[1..1 + X25519_LEN]) else {
            return self.close(Reason::AuthFailed);
        };
        let Ok(ek) = EncapsulationKey::new_from_slice(&hello[1 + X25519_LEN..]) else {
            return self.close(Reason::Protocol);
        };
        let (ct, kem_shared) = ek.encapsulate();
        let x_pk = MontgomeryPoint::mul_base_clamped(self.x_sk).to_bytes();
        let mut answer = Vec::with_capacity(ANSWER_LEN);
        answer.push(ANSWER);
        answer.extend_from_slice(&x_pk);
        answer.extend_from_slice(ct.as_slice());
        let confirm = self.keys(x_shared, kem_shared.as_slice(), hello, &answer);
        vec![HelpAction::Send(answer), HelpAction::Send(confirm)]
    }

    fn answer_in(&mut self, answer: &[u8]) -> Vec<HelpAction> {
        if answer.len() != ANSWER_LEN || answer[0] != ANSWER {
            return self.close(Reason::Protocol);
        }
        let Some(x_shared) = x25519(self.x_sk, &answer[1..1 + X25519_LEN]) else {
            return self.close(Reason::AuthFailed);
        };
        let Some(dk) = self.dk.take() else {
            return self.close(Reason::Protocol);
        };
        let Ok(kem_shared) = dk.decapsulate_slice(&answer[1 + X25519_LEN..]) else {
            return self.close(Reason::Protocol);
        };
        let hello = std::mem::take(&mut self.hello);
        let confirm = self.keys(x_shared, kem_shared.as_slice(), &hello, answer);
        vec![HelpAction::Send(confirm)]
    }

    /// Seals one message of the page for the other end. Only once the channel is secure.
    pub fn send(&mut self, message: &[u8]) -> Result<Vec<u8>, String> {
        if !matches!(self.stage, Stage::Secure) {
            return Err("the help channel is not secure yet".into());
        }
        if message.is_empty() || message.len() > MAX_PLAINTEXT {
            return Err(format!("a help message is 1 to {MAX_PLAINTEXT} bytes"));
        }
        Ok(self
            .send
            .as_mut()
            .expect("keys of a secure channel")
            .seal(message))
    }

    /// The page closed the channel: nothing more is sealed or opened.
    pub fn end(&mut self) {
        self.stage = Stage::Over;
        self.send = None;
        self.recv = None;
        self.dk = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
    const OTHER_SECRET: &str = "HwECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
    const UUID: &str = "0123456789abcdef0123456789abcdef";

    fn server_key() -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode([7u8; 32])
    }

    /// An end past the relay's exchange, as if the relay had paired it.
    fn paired(role: Role, secret: &str) -> HelpChannel {
        let mut c = HelpChannel::new(&server_key(), UUID, secret, role).unwrap();
        c.stage = match role {
            Role::Staff => Stage::RelayOffer,
            Role::Visitor => Stage::AwaitHello,
        };
        if role == Role::Staff {
            // What relay_offer does after the relay's exchange.
            let (dk, ek) = MlKem768::generate_keypair();
            let x_pk = MontgomeryPoint::mul_base_clamped(c.x_sk).to_bytes();
            let mut hello = vec![HELLO];
            hello.extend_from_slice(&x_pk);
            hello.extend_from_slice(ek.to_bytes().as_slice());
            c.dk = Some(dk);
            c.hello = hello;
            c.stage = Stage::AwaitAnswer;
        }
        c
    }

    fn sends(actions: &[HelpAction]) -> Vec<Vec<u8>> {
        actions
            .iter()
            .filter_map(|a| match a {
                HelpAction::Send(f) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    /// Runs the exchange; answers the two ends and the last actions of each.
    fn handshake(
        staff_secret: &str,
        visitor_secret: &str,
    ) -> (HelpChannel, HelpChannel, Vec<HelpAction>, Vec<HelpAction>) {
        let mut staff = paired(Role::Staff, staff_secret);
        let mut visitor = paired(Role::Visitor, visitor_secret);
        let hello = staff.hello.clone();
        let v1 = visitor.relay_in(&hello);
        let frames = sends(&v1);
        assert_eq!(frames.len(), 2, "the answer and the visitor's confirmation");
        assert_eq!(frames[0].len(), ANSWER_LEN);
        let s1 = staff.relay_in(&frames[0]);
        let staff_confirm = sends(&s1);
        assert_eq!(staff_confirm.len(), 1);
        let s2 = staff.relay_in(&frames[1]);
        let v2 = visitor.relay_in(&staff_confirm[0]);
        (staff, visitor, s2, v2)
    }

    #[test]
    fn both_roles_complete_the_exchange_and_talk() {
        let (mut staff, mut visitor, s, v) = handshake(SECRET, SECRET);
        assert_eq!(s, vec![HelpAction::Secure]);
        assert_eq!(v, vec![HelpAction::Secure]);
        let m = staff
            .send(br#"{"t":"chat","id":"1","text":"hello","at":1}"#)
            .unwrap();
        assert_eq!(
            visitor.relay_in(&m),
            vec![HelpAction::Message(
                br#"{"t":"chat","id":"1","text":"hello","at":1}"#.to_vec()
            )]
        );
        let m = visitor.send(br#"{"t":"typing"}"#).unwrap();
        assert_eq!(
            staff.relay_in(&m),
            vec![HelpAction::Message(br#"{"t":"typing"}"#.to_vec())]
        );
        // A heartbeat is not a frame.
        assert!(staff.relay_in(&[]).is_empty());
        assert!(staff.is_secure());
    }

    #[test]
    fn a_wrong_secret_closes_both_ends() {
        let (staff, visitor, s, v) = handshake(SECRET, OTHER_SECRET);
        assert_eq!(s, vec![HelpAction::Closed(Reason::AuthFailed)]);
        assert_eq!(v, vec![HelpAction::Closed(Reason::AuthFailed)]);
        assert!(!staff.is_secure() && !visitor.is_secure());
    }

    #[test]
    fn a_changed_exchange_message_closes() {
        // The relay swaps a byte of the hello's encapsulation key: the transcripts differ.
        let mut staff = paired(Role::Staff, SECRET);
        let mut visitor = paired(Role::Visitor, SECRET);
        let mut hello = staff.hello.clone();
        hello[100] ^= 1;
        let frames = sends(&visitor.relay_in(&hello));
        let s1 = staff.relay_in(&frames[0]);
        let s2 = staff.relay_in(&frames[1]);
        assert!(sends(&s1).len() == 1);
        assert_eq!(s2, vec![HelpAction::Closed(Reason::AuthFailed)]);
        assert_eq!(
            visitor.relay_in(&sends(&s1)[0]),
            vec![HelpAction::Closed(Reason::AuthFailed)]
        );
    }

    #[test]
    fn a_tampered_frame_closes_and_nothing_opens_after() {
        let (mut staff, mut visitor, _, _) = handshake(SECRET, SECRET);
        let mut m = staff.send(b"{\"t\":\"typing\"}").unwrap();
        m[3] ^= 0x80;
        assert_eq!(
            visitor.relay_in(&m),
            vec![HelpAction::Closed(Reason::Tampered)]
        );
        let next = staff.send(b"{\"t\":\"typing\"}").unwrap();
        assert!(visitor.relay_in(&next).is_empty());
        assert!(visitor.send(b"{}").is_err());
    }

    #[test]
    fn frames_open_only_in_order() {
        let (mut staff, mut visitor, _, _) = handshake(SECRET, SECRET);
        let a = staff.send(b"{\"n\":1}").unwrap();
        let b = staff.send(b"{\"n\":2}").unwrap();
        // b before a: its number is not the next.
        assert_eq!(
            visitor.relay_in(&b),
            vec![HelpAction::Closed(Reason::Tampered)]
        );
        let _ = a;

        let (mut staff, mut visitor, _, _) = handshake(SECRET, SECRET);
        let a = staff.send(b"{\"n\":1}").unwrap();
        assert_eq!(
            visitor.relay_in(&a),
            vec![HelpAction::Message(b"{\"n\":1}".to_vec())]
        );
        // The same frame again (a replay) does not open.
        assert_eq!(
            visitor.relay_in(&a),
            vec![HelpAction::Closed(Reason::Tampered)]
        );
    }

    #[test]
    fn a_frame_of_one_direction_does_not_open_in_the_other() {
        let (mut staff, _visitor, _, _) = handshake(SECRET, SECRET);
        let own = staff.send(b"{\"t\":\"typing\"}").unwrap();
        // Reflected back at the staff member by the relay.
        assert_eq!(
            staff.relay_in(&own),
            vec![HelpAction::Closed(Reason::Tampered)]
        );
    }

    #[test]
    fn binary_media_frames_pass_as_they_are_up_to_the_limit() {
        // The page's media frames (DESIGN.md 3.8, phase 2) are bytes, not JSON: the channel
        // seals any payload of 1 to 64 KiB and opens it unchanged.
        let (mut staff, mut visitor, _, _) = handshake(SECRET, SECRET);
        let mut video = vec![0x01u8; MAX_PLAINTEXT];
        video[MAX_PLAINTEXT - 1] = 0xFE;
        let sealed = visitor.send(&video).unwrap();
        assert_eq!(staff.relay_in(&sealed), vec![HelpAction::Message(video)]);
        assert!(visitor.send(&vec![0x02u8; MAX_PLAINTEXT + 1]).is_err());
        assert!(visitor.send(&[]).is_err());
    }

    #[test]
    fn nothing_is_sent_before_the_channel_is_secure() {
        let mut staff = paired(Role::Staff, SECRET);
        assert!(staff.send(b"{}").is_err());
    }

    #[test]
    fn malformed_exchange_messages_close() {
        let mut visitor = paired(Role::Visitor, SECRET);
        assert_eq!(
            visitor.relay_in(&[1, 2, 3]),
            vec![HelpAction::Closed(Reason::Protocol)]
        );
        let mut staff = paired(Role::Staff, SECRET);
        let mut answer = vec![ANSWER];
        answer.extend_from_slice(&[0u8; X25519_LEN + CT_LEN]);
        // A low-order (all-zero) X25519 key is refused.
        assert_eq!(
            staff.relay_in(&answer),
            vec![HelpAction::Closed(Reason::AuthFailed)]
        );
    }

    #[test]
    fn pair_inputs_are_checked() {
        assert!(HelpChannel::new(&server_key(), UUID, "short", Role::Staff).is_err());
        assert!(HelpChannel::new(&server_key(), "", SECRET, Role::Staff).is_err());
        assert!(HelpChannel::new(&server_key(), "a/b", SECRET, Role::Staff).is_err());
        assert!(HelpChannel::new("nokey", UUID, SECRET, Role::Staff).is_err());
        // Padded base64url is taken too.
        assert!(
            HelpChannel::new(&server_key(), UUID, &format!("{SECRET}="), Role::Visitor).is_ok()
        );
        assert_eq!(Role::parse("staff"), Ok(Role::Staff));
        assert!(Role::parse("admin").is_err());
    }

    #[test]
    fn the_direction_keys_differ_and_depend_on_every_input() {
        let s = [1u8; 32];
        let base = derive(&[2; 32], &[3; 32], &s, UUID, b"h", b"a");
        assert_ne!(base.0, base.1);
        assert_ne!(base, derive(&[2; 32], &[3; 32], &[9; 32], UUID, b"h", b"a"));
        assert_ne!(base, derive(&[2; 32], &[4; 32], &s, UUID, b"h", b"a"));
        assert_ne!(base, derive(&[5; 32], &[3; 32], &s, UUID, b"h", b"a"));
        assert_ne!(base, derive(&[2; 32], &[3; 32], &s, "other", b"h", b"a"));
        assert_ne!(base, derive(&[2; 32], &[3; 32], &s, UUID, b"h", b"b"));
    }
}
