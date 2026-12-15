//! SuperRemote: the windows of this machine (docs/DESIGN.md 3.6, single-window sessions).
//!
//! Four things, the same on every platform that has them:
//! - the list of the windows a person would call windows (`list`, `info`);
//! - one window's picture, frame by frame, whether or not it is covered by another window
//!   (`Capturer`);
//! - bringing a window to the front (`focus`), since input reaches a window only there;
//! - resizing a window (`resize`).
//!
//! The picture is the window's own content, never a cut-out of the screen: what lies over
//! the window is not in it. A platform without such a capture has no `Capturer` at all
//! (`supported()` is false) rather than one that cuts the screen.
//!
//! No dependency on the rest of SuperRemote, so each platform's code is checked on its own.

use std::{io, time::Duration};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod unsupported;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use unsupported as imp;

/// A window's number: the `CGWindowID` on macOS, the `HWND` on Windows. It names the window
/// for as long as the window lives and is never reused while it does.
pub type WindowId = u64;

/// One window, as the list gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub id: WindowId,
    /// The process that owns it.
    pub pid: u32,
    /// The application's name as the system shows it ("Safari", "Notepad").
    pub app: String,
    /// What names the application across starts: the bundle identifier on macOS, the
    /// executable's full path on Windows. Empty when the system does not tell.
    pub app_id: String,
    pub title: String,
    /// Place and size on the desktop, in the units input events use on this platform
    /// (points on macOS, physical pixels on Windows), the origin at the main display's top
    /// left.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Pixels of the picture per unit of `width` (2.0 on a Retina display, 1.0 on Windows).
    pub scale: f64,
    pub minimized: bool,
    /// The window that has the keyboard.
    pub focused: bool,
}

/// One frame: BGRA, 8 bits each, top row first, `stride` bytes a row.
pub struct Frame<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub stride: usize,
}

/// Whether this machine can capture single windows at all (the platform, its version and,
/// where the system asks for one, the permission).
pub fn supported() -> bool {
    imp::supported()
}

/// The windows a person would pick from: top-level, titled or main windows of applications,
/// on any desktop or space, minimized ones included; no menus, tooltips, docks, task bars,
/// desktop icons, and none of this process's own. Front to back.
pub fn list() -> io::Result<Vec<WindowInfo>> {
    imp::list()
}

/// One window as it is now, or `None` once it is gone.
pub fn info(id: WindowId) -> Option<WindowInfo> {
    imp::info(id)
}

/// Brings the window to the front and gives it the keyboard, restoring it first if it is
/// minimized.
pub fn focus(id: WindowId) -> io::Result<()> {
    imp::focus(id)
}

/// Resizes the window to `width` x `height` (the units of `WindowInfo`), its top left corner
/// staying where it is. The window may refuse or settle on another size; `info` tells.
pub fn resize(id: WindowId, width: u32, height: u32) -> io::Result<()> {
    imp::resize(id, width, height)
}

/// Moves the window so that its top left corner is at `x`, `y` (the units and origin of
/// `WindowInfo`), its size staying what it is; a maximized window goes back to its normal
/// state first. The system may keep it elsewhere (under a menu bar, say); `info` tells.
pub fn move_to(id: WindowId, x: i32, y: i32) -> io::Result<()> {
    imp::move_to(id, x, y)
}

/// The picture of one window.
pub struct Capturer(imp::Capturer);

impl Capturer {
    /// Starts capturing the window. `fps` is the most frames a second the caller will take.
    pub fn new(id: WindowId, fps: u32) -> io::Result<Self> {
        imp::Capturer::new(id, fps).map(Self)
    }

    /// The size of the frames now, in pixels. It changes when the window is resized; the
    /// next frame has the new size.
    pub fn size(&self) -> (usize, usize) {
        self.0.size()
    }

    /// The next frame, waiting at most `timeout`.
    /// - `ErrorKind::WouldBlock`: nothing changed within the timeout (a still window sends
    ///   no frames);
    /// - `ErrorKind::NotFound`: the window is gone - the capture is over;
    /// - anything else: the capture failed.
    pub fn frame(&mut self, timeout: Duration) -> io::Result<Frame<'_>> {
        self.0.frame(timeout)
    }
}
