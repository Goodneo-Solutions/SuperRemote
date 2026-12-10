//! The page's side of the controller.
//!
//! Every call answers with the actions to take, packed one after another as
//! `[kind: u8][length: u32 LE][payload]`:
//! 1 frame for the rendezvous socket · 2 open the relay socket (payload: the relay the device
//! named) · 3 frame for the relay socket · 4 close the rendezvous socket · 5 connected (JSON) ·
//! 6 terminal opened (JSON) · 7 terminal output (4 bytes of terminal id LE, then the bytes) ·
//! 8 terminal closed (JSON) · 9 failed (text) · 10 displays (JSON) · 11 a picture (codec u8,
//! key u8, display u8, pts i64 LE, then the encoded bytes) · 12 the pointer's picture (id u64 LE,
//! hot x, hot y, width, height as i32 LE, then RGBA) · 13 the pointer's picture by id (u64 LE) ·
//! 14 text copied on the device · 15 a notice of the device (JSON) · 16 the device wants its
//! password (text: the device's reason) · 17 the device's windows (JSON; a window's id is a
//! string, as a u64 does not fit a JavaScript number) · 30 the device asks for voice · 31 voice
//! on · 32 voice off (text: `declined` or `ended`) · 33 the device's sound format (sample rate
//! u32 LE, channels u32 LE) · 34 one Opus packet of the device's sound.
//!
//! A help channel ([`WebHelpChannel`]) answers in the same packing with its own kinds: 3 frame
//! for the relay socket · 20 secure · 21 a message of the other end (its JSON, as sent) · 22
//! closed (text: the reason code).

use crate::{Action, Config, Controller, Decoding, Kind, Network};
use wasm_bindgen::prelude::*;

fn json_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn pack(actions: Vec<Action>) -> Vec<u8> {
    let mut out = Vec::new();
    for action in actions {
        let (kind, payload): (u8, Vec<u8>) = match action {
            Action::Rendezvous(f) => (1, f),
            Action::OpenRelay(relay) => (2, relay.into_bytes()),
            Action::Relay(f) => (3, f),
            Action::CloseRendezvous => (4, Vec::new()),
            Action::Connected {
                hostname,
                username,
                platform,
                post_quantum,
                pq_authenticated,
                window_sessions,
            } => (
                5,
                format!(
                    "{{\"hostname\":{},\"username\":{},\"platform\":{},\"post_quantum\":{},\"pq_authenticated\":{},\"window_sessions\":{}}}",
                    json_text(&hostname),
                    json_text(&username),
                    json_text(&platform),
                    post_quantum,
                    pq_authenticated,
                    window_sessions
                )
                .into_bytes(),
            ),
            Action::Windows { supported, windows } => {
                let list: Vec<String> = windows
                    .iter()
                    .map(|w| {
                        format!(
                            "{{\"id\":\"{}\",\"app\":{},\"title\":{},\"width\":{},\"height\":{},\"minimized\":{},\"focused\":{}}}",
                            w.id,
                            json_text(&w.app),
                            json_text(&w.title),
                            w.width,
                            w.height,
                            w.minimized,
                            w.focused
                        )
                    })
                    .collect();
                (
                    17,
                    format!(
                        "{{\"supported\":{},\"windows\":[{}]}}",
                        supported,
                        list.join(",")
                    )
                    .into_bytes(),
                )
            }
            Action::TerminalOpened {
                id,
                success,
                message,
            } => (
                6,
                format!(
                    "{{\"id\":{},\"success\":{},\"message\":{}}}",
                    id,
                    success,
                    json_text(&message)
                )
                .into_bytes(),
            ),
            Action::TerminalOutput { id, data } => {
                let mut p = id.to_le_bytes().to_vec();
                p.extend_from_slice(&data);
                (7, p)
            }
            Action::TerminalClosed { id, exit_code } => (
                8,
                format!("{{\"id\":{},\"exit_code\":{}}}", id, exit_code).into_bytes(),
            ),
            Action::Failed(text) => (9, text.into_bytes()),
            Action::VoiceRequest => (30, Vec::new()),
            Action::VoiceOn => (31, Vec::new()),
            Action::VoiceOff(reason) => (32, reason.into_bytes()),
            Action::AudioFormat {
                sample_rate,
                channels,
            } => {
                let mut p = sample_rate.to_le_bytes().to_vec();
                p.extend_from_slice(&channels.to_le_bytes());
                (33, p)
            }
            Action::Audio(data) => (34, data),
            Action::PasswordWanted(text) => (16, text.into_bytes()),
            Action::AwaitingAccept => (17, Vec::new()),
            Action::Displays { current, displays } => {
                let list: Vec<String> = displays
                    .iter()
                    .map(|d| {
                        format!(
                            "{{\"x\":{},\"y\":{},\"width\":{},\"height\":{},\"name\":{},\"cursor_embedded\":{}}}",
                            d.x,
                            d.y,
                            d.width,
                            d.height,
                            json_text(&d.name),
                            d.cursor_embedded
                        )
                    })
                    .collect();
                (
                    10,
                    format!(
                        "{{\"current\":{},\"displays\":[{}]}}",
                        current,
                        list.join(",")
                    )
                    .into_bytes(),
                )
            }
            Action::Video {
                display,
                codec,
                key,
                pts,
                data,
            } => {
                let mut p = Vec::with_capacity(11 + data.len());
                p.push(codec as u8);
                p.push(key as u8);
                p.push(display.clamp(0, 255) as u8);
                p.extend_from_slice(&pts.to_le_bytes());
                p.extend_from_slice(&data);
                (11, p)
            }
            Action::Cursor {
                id,
                hot_x,
                hot_y,
                width,
                height,
                rgba,
            } => {
                let mut p = Vec::with_capacity(24 + rgba.len());
                p.extend_from_slice(&id.to_le_bytes());
                for v in [hot_x, hot_y, width, height] {
                    p.extend_from_slice(&v.to_le_bytes());
                }
                p.extend_from_slice(&rgba);
                (12, p)
            }
            Action::CursorId(id) => (13, id.to_le_bytes().to_vec()),
            Action::ClipboardText(text) => (14, text.into_bytes()),
            Action::Notice { kind, title, text } => (
                15,
                format!(
                    "{{\"kind\":{},\"title\":{},\"text\":{}}}",
                    json_text(&kind),
                    json_text(&title),
                    json_text(&text)
                )
                .into_bytes(),
            ),
        };
        out.push(kind);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
    }
    out
}

#[wasm_bindgen]
pub struct WebController(Controller);

#[wasm_bindgen]
impl WebController {
    #[wasm_bindgen(constructor)]
    pub fn new(
        server_key: String,
        device_id: String,
        grant: String,
        my_name: String,
    ) -> Result<WebController, JsValue> {
        Controller::new(Config {
            server_key,
            device_id,
            grant,
            my_name,
            kind: Kind::Terminal,
            decoding: Decoding::default(),
            ..Default::default()
        })
        .map(WebController)
        .map_err(|e| JsValue::from_str(&e))
    }

    /// A controller for the device's desktop. `decoding` says what the page decodes, as bits:
    /// 1 VP9, 2 AV1, 4 VP8, 8 H.264.
    pub fn desktop(
        server_key: String,
        device_id: String,
        grant: String,
        my_name: String,
        decoding: u32,
    ) -> Result<WebController, JsValue> {
        Controller::new(Config {
            server_key,
            device_id,
            grant,
            my_name,
            kind: Kind::Desktop,
            decoding: Decoding {
                vp9: decoding & 1 != 0,
                av1: decoding & 2 != 0,
                vp8: decoding & 4 != 0,
                h264: decoding & 8 != 0,
            },
            ..Default::default()
        })
        .map(WebController)
        .map_err(|e| JsValue::from_str(&e))
    }

    /// A controller for a device on RustDesk's servers: `server_key` is that network's key,
    /// `token` the signed-in RustDesk account's, `password` the device's (empty asks the person
    /// at the device). `desktop` false is a terminal; `decoding` as in [`WebController::desktop`].
    pub fn rustdesk(
        server_key: String,
        device_id: String,
        token: String,
        password: String,
        my_name: String,
        desktop: bool,
        decoding: u32,
    ) -> Result<WebController, JsValue> {
        Controller::new(Config {
            server_key,
            device_id,
            my_name,
            kind: if desktop { Kind::Desktop } else { Kind::Terminal },
            decoding: Decoding {
                vp9: decoding & 1 != 0,
                av1: decoding & 2 != 0,
                vp8: decoding & 4 != 0,
                h264: decoding & 8 != 0,
            },
            network: Network::RustDesk,
            token,
            password,
            ..Default::default()
        })
        .map(WebController)
        .map_err(|e| JsValue::from_str(&e))
    }

    /// A controller for a device on SuperRemote's network opened with its password, not a
    /// grant: `ticket` is the provider's relay ticket for a device that belongs to nobody, or
    /// empty; `password` the device's (empty asks the person at the device). The exchanges with
    /// the servers and the device are the post-quantum ones, as with a grant.
    #[wasm_bindgen(js_name = byPassword)]
    pub fn by_password(
        server_key: String,
        device_id: String,
        ticket: String,
        password: String,
        my_name: String,
        desktop: bool,
        decoding: u32,
    ) -> Result<WebController, JsValue> {
        if ticket.starts_with("srg1.") {
            return Err(JsValue::from_str("a grant opens a session by itself"));
        }
        Controller::new(Config {
            server_key,
            device_id,
            grant: ticket,
            my_name,
            kind: if desktop { Kind::Desktop } else { Kind::Terminal },
            decoding: Decoding {
                vp9: decoding & 1 != 0,
                av1: decoding & 2 != 0,
                vp8: decoding & 4 != 0,
                h264: decoding & 8 != 0,
            },
            password,
            ..Default::default()
        })
        .map(WebController)
        .map_err(|e| JsValue::from_str(&e))
    }

    /// Holds the server to its ML-DSA-65 identity key: `pin` is base64 of the key's pin. Before
    /// the session starts; a session then says `pq_authenticated` when the device proved its
    /// key too.
    #[wasm_bindgen(js_name = pinServer)]
    pub fn pin_server(&mut self, pin: String) -> Result<(), JsValue> {
        self.0.pin_server(&pin).map_err(|e| JsValue::from_str(&e))
    }

    /// The session shows this window of the device by itself (DESIGN.md 3.6): `window_id` is
    /// the id the device's list gave, as text. Before the session starts. A text that is not a
    /// number is refused.
    #[wasm_bindgen(js_name = setWindow)]
    pub fn set_window(&mut self, window_id: String) -> Result<(), JsValue> {
        let id = window_id
            .trim()
            .parse::<u64>()
            .map_err(|_| JsValue::from_str("the window id is not a number"))?;
        self.0.set_window(id);
        Ok(())
    }

    /// Asks the device for its windows; the answer comes as action 17.
    #[wasm_bindgen(js_name = requestWindows)]
    pub fn request_windows(&mut self) -> Vec<u8> {
        pack(self.0.request_windows())
    }

    /// A window session asks its window for a picture size in pixels (0, 0: as it is) and, with
    /// `focus`, to come to the front.
    #[wasm_bindgen(js_name = windowAction)]
    pub fn window_action(&mut self, width: i32, height: i32, focus: bool) -> Vec<u8> {
        pack(self.0.window_action(width, height, focus))
    }

    /// The rendezvous socket opened: what to say first, if this network's server waits for it.
    #[wasm_bindgen(js_name = rendezvousOpen)]
    pub fn rendezvous_open(&mut self) -> Vec<u8> {
        pack(self.0.rendezvous_open())
    }

    /// The relay socket opened: as `rendezvousOpen`.
    #[wasm_bindgen(js_name = relayOpen)]
    pub fn relay_open(&mut self) -> Vec<u8> {
        pack(self.0.relay_open())
    }

    /// Another try at the device's password, after action 16.
    pub fn login(&mut self, password: &str) -> Vec<u8> {
        pack(self.0.login(password))
    }

    /// Voice (SRM34): `now_ms` is the page's clock (Date.now()).
    #[wasm_bindgen(js_name = requestVoice)]
    pub fn request_voice(&mut self, now_ms: f64) -> Vec<u8> {
        pack(self.0.request_voice(now_ms as i64))
    }

    #[wasm_bindgen(js_name = answerVoice)]
    pub fn answer_voice(&mut self, accept: bool, now_ms: f64) -> Vec<u8> {
        pack(self.0.answer_voice(accept, now_ms as i64))
    }

    #[wasm_bindgen(js_name = endVoice)]
    pub fn end_voice(&mut self) -> Vec<u8> {
        pack(self.0.end_voice())
    }

    #[wasm_bindgen(js_name = audioFormat)]
    pub fn audio_format(&mut self, sample_rate: u32, channels: u32) -> Vec<u8> {
        pack(self.0.audio_format(sample_rate, channels))
    }

    #[wasm_bindgen(js_name = audioFrame)]
    pub fn audio_frame(&mut self, data: &[u8]) -> Vec<u8> {
        pack(self.0.audio_frame(data))
    }

    #[wasm_bindgen(js_name = videoReceived)]
    pub fn video_received(&mut self) -> Vec<u8> {
        pack(self.0.video_received())
    }

    #[wasm_bindgen(js_name = refreshVideo)]
    pub fn refresh_video(&mut self) -> Vec<u8> {
        pack(self.0.refresh_video())
    }

    #[wasm_bindgen(js_name = switchDisplay)]
    pub fn switch_display(&mut self, display: i32) -> Vec<u8> {
        pack(self.0.switch_display(display))
    }

    #[wasm_bindgen(js_name = captureDisplays)]
    pub fn capture_displays(&mut self, set: &[i32]) -> Vec<u8> {
        pack(self.0.capture_displays(set))
    }

    #[wasm_bindgen(js_name = refreshVideoDisplay)]
    pub fn refresh_video_display(&mut self, display: i32) -> Vec<u8> {
        pack(self.0.refresh_video_display(display))
    }

    pub fn mouse(&mut self, mask: i32, x: i32, y: i32, mods: u32) -> Vec<u8> {
        pack(self.0.mouse(mask, x, y, mods))
    }

    #[wasm_bindgen(js_name = keyControl)]
    pub fn key_control(&mut self, control_key: i32, down: bool, mods: u32) -> Vec<u8> {
        pack(self.0.key_control(control_key, down, mods))
    }

    #[wasm_bindgen(js_name = keyChar)]
    pub fn key_char(&mut self, chr: u32, down: bool, mods: u32) -> Vec<u8> {
        pack(self.0.key_char(chr, down, mods))
    }

    #[wasm_bindgen(js_name = keyText)]
    pub fn key_text(&mut self, text: &str) -> Vec<u8> {
        pack(self.0.key_text(text))
    }

    pub fn clipboard(&mut self, text: &str) -> Vec<u8> {
        pack(self.0.clipboard(text))
    }

    #[wasm_bindgen(js_name = rendezvousIn)]
    pub fn rendezvous_in(&mut self, frame: &[u8]) -> Vec<u8> {
        pack(self.0.rendezvous_in(frame))
    }

    #[wasm_bindgen(js_name = relayIn)]
    pub fn relay_in(&mut self, frame: &[u8]) -> Vec<u8> {
        pack(self.0.relay_in(frame))
    }

    #[wasm_bindgen(js_name = openTerminal)]
    pub fn open_terminal(&mut self, id: i32, rows: u32, cols: u32) -> Vec<u8> {
        pack(self.0.open_terminal(id, rows, cols))
    }

    #[wasm_bindgen(js_name = terminalInput)]
    pub fn terminal_input(&mut self, id: i32, data: &[u8]) -> Vec<u8> {
        pack(self.0.terminal_input(id, data))
    }

    #[wasm_bindgen(js_name = resizeTerminal)]
    pub fn resize_terminal(&mut self, id: i32, rows: u32, cols: u32) -> Vec<u8> {
        pack(self.0.resize_terminal(id, rows, cols))
    }

    #[wasm_bindgen(js_name = closeTerminal)]
    pub fn close_terminal(&mut self, id: i32) -> Vec<u8> {
        pack(self.0.close_terminal(id))
    }
}

fn pack_help(actions: Vec<crate::help::HelpAction>) -> Vec<u8> {
    use crate::help::HelpAction;
    let mut out = Vec::new();
    for action in actions {
        let (kind, payload): (u8, Vec<u8>) = match action {
            HelpAction::Send(f) => (3, f),
            HelpAction::Secure => (20, Vec::new()),
            HelpAction::Message(m) => (21, m),
            HelpAction::Closed(reason) => (22, reason.code().as_bytes().to_vec()),
        };
        out.push(kind);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
    }
    out
}

/// One end of a help pair (DESIGN.md §3.8): the page owns the relay's socket.
#[wasm_bindgen]
pub struct WebHelpChannel(crate::help::HelpChannel);

#[wasm_bindgen]
impl WebHelpChannel {
    /// `role` is `staff` (starts the exchange) or `visitor`; `uuid` and `secret` (base64url of
    /// 32 bytes) are the pair the provider gave this end.
    #[wasm_bindgen(constructor)]
    pub fn new(
        server_key: String,
        uuid: String,
        secret: String,
        role: String,
    ) -> Result<WebHelpChannel, JsValue> {
        let role = crate::help::Role::parse(&role).map_err(|e| JsValue::from_str(&e))?;
        crate::help::HelpChannel::new(&server_key, &uuid, &secret, role)
            .map(WebHelpChannel)
            .map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = pinServer)]
    pub fn pin_server(&mut self, pin: String) -> Result<(), JsValue> {
        self.0.pin_server(&pin).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = relayIn)]
    pub fn relay_in(&mut self, frame: &[u8]) -> Vec<u8> {
        pack_help(self.0.relay_in(frame))
    }

    /// The sealed frame of one message (the page's JSON), for the relay's socket.
    pub fn send(&mut self, message: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.0.send(message).map_err(|e| JsValue::from_str(&e))
    }

    pub fn end(&mut self) {
        self.0.end()
    }
}
