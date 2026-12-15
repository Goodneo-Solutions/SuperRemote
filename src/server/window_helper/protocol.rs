//! What the device's process asks of the window helper, and what the helper answers.
//!
//! Every request carries a number and is answered by the response of that number; requests
//! are served side by side, so answers come in any order.

use serde_derive::{Deserialize, Serialize};
use sr_window::WindowInfo;
use std::io;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum Message {
    Request { id: u64, request: Request },
    Response { id: u64, response: Response },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum Request {
    /// Whether the helper captures single windows.
    Supported,
    List,
    Info(u64),
    Focus(u64),
    Resize {
        window: u64,
        width: u32,
        height: u32,
    },
    /// Puts the window's top left corner at `x`, `y`.
    Move { window: u64, x: i32, y: i32 },
    /// Starts capturing `window`. `slot` is only named in the helper's log.
    Start { slot: u32, window: u64, fps: u32 },
    /// Ends the capture that writes the region of this name.
    Stop { region: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c")]
pub enum Response {
    Supported(bool),
    List(Vec<Window>),
    Info(Option<Window>),
    Done(Result<(), Failure>),
    Started(Result<Capture, Failure>),
}

/// A capture that started: where its frames are and their size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Capture {
    /// The system's name of the shared memory (`frame` has its layout).
    pub region: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    /// The window is gone (`io::ErrorKind::NotFound`); any other failure otherwise.
    pub gone: bool,
    pub message: String,
}

impl From<io::Error> for Failure {
    fn from(err: io::Error) -> Self {
        Self {
            gone: err.kind() == io::ErrorKind::NotFound,
            message: err.to_string(),
        }
    }
}

impl From<Failure> for io::Error {
    fn from(f: Failure) -> Self {
        let kind = if f.gone {
            io::ErrorKind::NotFound
        } else {
            io::ErrorKind::Other
        };
        io::Error::new(kind, f.message)
    }
}

/// `sr_window::WindowInfo` as it crosses the pipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub id: u64,
    pub pid: u32,
    pub app: String,
    pub app_id: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub minimized: bool,
    pub focused: bool,
}

impl From<WindowInfo> for Window {
    fn from(w: WindowInfo) -> Self {
        Self {
            id: w.id,
            pid: w.pid,
            app: w.app,
            app_id: w.app_id,
            title: w.title,
            x: w.x,
            y: w.y,
            width: w.width,
            height: w.height,
            scale: w.scale,
            minimized: w.minimized,
            focused: w.focused,
        }
    }
}

impl From<Window> for WindowInfo {
    fn from(w: Window) -> Self {
        Self {
            id: w.id,
            pid: w.pid,
            app: w.app,
            app_id: w.app_id,
            title: w.title,
            x: w.x,
            y: w.y,
            width: w.width,
            height: w.height,
            scale: w.scale,
            minimized: w.minimized,
            focused: w.focused,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> Window {
        Window {
            // A window's number uses all 64 bits on some systems.
            id: u64::MAX - 5,
            pid: 4321,
            app: "Notepad".into(),
            app_id: "C:\\Windows\\System32\\notepad.exe".into(),
            title: "\u{65e0}\u{6807}\u{9898} - \"Notepad\"".into(),
            x: -1920,
            y: 40,
            width: 1280,
            height: 720,
            scale: 1.0,
            minimized: false,
            focused: true,
        }
    }

    fn round_trip(m: Message) {
        let text = serde_json::to_string(&m).unwrap();
        let back: Message = serde_json::from_str(&text).unwrap();
        assert_eq!(back, m, "{text}");
    }

    #[test]
    fn messages_survive_the_pipe() {
        let requests = [
            Request::Supported,
            Request::List,
            Request::Info(u64::MAX),
            Request::Focus(7),
            Request::Resize {
                window: 7,
                width: 800,
                height: 600,
            },
            Request::Move {
                window: u64::MAX - 2,
                x: -1920,
                y: 40,
            },
            Request::Start {
                slot: 1000,
                window: u64::MAX - 1,
                fps: 60,
            },
            Request::Stop {
                region: "sr_window_1_00000000000000ff".into(),
            },
        ];
        for (i, request) in requests.into_iter().enumerate() {
            round_trip(Message::Request {
                id: i as u64 + 1,
                request,
            });
        }
        let responses = [
            Response::Supported(true),
            Response::List(vec![window(), window()]),
            Response::List(vec![]),
            Response::Info(Some(window())),
            Response::Info(None),
            Response::Done(Ok(())),
            Response::Done(Err(Failure {
                gone: true,
                message: "the window is gone".into(),
            })),
            Response::Started(Ok(Capture {
                region: "sr_window_1_00000000000000ff".into(),
                width: 1280,
                height: 720,
            })),
            Response::Started(Err(Failure {
                gone: false,
                message: "no capture".into(),
            })),
        ];
        for (i, response) in responses.into_iter().enumerate() {
            round_trip(Message::Response {
                id: u64::MAX - i as u64,
                response,
            });
        }
    }

    #[test]
    fn a_window_is_the_same_on_both_sides() {
        let info: WindowInfo = window().into();
        assert_eq!(Window::from(info), window());
    }

    #[test]
    fn a_gone_window_stays_not_found() {
        let gone: Failure = io::Error::new(io::ErrorKind::NotFound, "gone").into();
        assert!(gone.gone);
        assert_eq!(io::Error::from(gone).kind(), io::ErrorKind::NotFound);
        let other: Failure = io::Error::new(io::ErrorKind::PermissionDenied, "no").into();
        assert!(!other.gone);
        assert_eq!(io::Error::from(other).kind(), io::ErrorKind::Other);
    }
}
