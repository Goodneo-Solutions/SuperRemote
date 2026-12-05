//! The page's side of the controller.
//!
//! Every call answers with the actions to take, packed one after another as
//! `[kind: u8][length: u32 LE][payload]`:
//! 1 frame for the rendezvous socket · 2 open the relay socket (payload: the relay the device
//! named) · 3 frame for the relay socket · 4 close the rendezvous socket · 5 connected (JSON) ·
//! 6 terminal opened (JSON) · 7 terminal output (4 bytes of terminal id LE, then the bytes) ·
//! 8 terminal closed (JSON) · 9 failed (text).

use crate::{Action, Config, Controller};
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
            Action::Connected { hostname, username, platform, post_quantum } => (
                5,
                format!(
                    "{{\"hostname\":{},\"username\":{},\"platform\":{},\"post_quantum\":{}}}",
                    json_text(&hostname),
                    json_text(&username),
                    json_text(&platform),
                    post_quantum
                )
                .into_bytes(),
            ),
            Action::TerminalOpened { id, success, message } => (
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
        Controller::new(Config { server_key, device_id, grant, my_name })
            .map(WebController)
            .map_err(|e| JsValue::from_str(&e))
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
