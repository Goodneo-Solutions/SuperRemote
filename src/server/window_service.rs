//! SuperRemote: single windows as a video source (docs/DESIGN.md 3.6).
//!
//! A window that is being captured takes a slot. The slot is what the video service is
//! named after (`window<slot>`) and what the controller knows as the display's index. Slots
//! start at `SLOT_BASE` so they never meet a display's or a camera's index.
//!
//! The controller is told a display at 0,0 of the picture's size in pixels, and sends pointer
//! positions in those pixels. `to_desktop` turns them into desktop positions from where the
//! window is at that moment.

use super::*;
use scrap::{Frame, PixelBuffer, TraitCapturer};
use sr_window::{WindowId, WindowInfo};
use std::{
    collections::HashMap,
    io,
    sync::Mutex,
    time::{Duration, Instant},
};

/// The first slot.
pub const SLOT_BASE: usize = 1000;
/// Slots a machine gives at one time.
const MAX_SLOTS: usize = 64;
/// The most frames a second asked of the system; the video service paces below it.
const CAPTURE_FPS: u32 = 60;
/// How long a window's place is trusted before it is asked for again.
const INFO_TTL: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Slots {
    /// Window by slot.
    windows: HashMap<usize, WindowId>,
    /// Where each window was when last asked.
    infos: HashMap<WindowId, (Instant, WindowInfo)>,
}

lazy_static::lazy_static! {
    static ref SLOTS: Mutex<Slots> = Default::default();
}

pub fn is_slot(idx: usize) -> bool {
    idx >= SLOT_BASE
}

/// Whether this machine captures single windows.
pub fn supported() -> bool {
    sr_window::supported()
}

/// The windows offered to a controller.
pub fn list() -> Vec<WindowInfo> {
    sr_window::list().unwrap_or_default()
}

/// The slot of a window, taking a free one if it has none. `None` when the window is gone
/// or every slot is taken.
pub fn slot_of(id: WindowId) -> Option<usize> {
    sr_window::info(id)?;
    let mut slots = SLOTS.lock().unwrap();
    if let Some((slot, _)) = slots.windows.iter().find(|(_, w)| **w == id) {
        return Some(*slot);
    }
    let slot = (SLOT_BASE..SLOT_BASE + MAX_SLOTS).find(|s| !slots.windows.contains_key(s))?;
    slots.windows.insert(slot, id);
    Some(slot)
}

pub fn window_of(slot: usize) -> Option<WindowId> {
    SLOTS.lock().unwrap().windows.get(&slot).copied()
}

/// Gives a slot back once nothing captures it.
pub fn release(slot: usize) {
    let mut slots = SLOTS.lock().unwrap();
    if let Some(id) = slots.windows.remove(&slot) {
        slots.infos.remove(&id);
    }
}

/// The window of a slot as it is now, or a moment ago.
pub fn info(slot: usize) -> Option<WindowInfo> {
    let id = window_of(slot)?;
    if let Some((at, info)) = SLOTS.lock().unwrap().infos.get(&id) {
        if at.elapsed() < INFO_TTL {
            return Some(info.clone());
        }
    }
    let info = sr_window::info(id)?;
    SLOTS
        .lock()
        .unwrap()
        .infos
        .insert(id, (Instant::now(), info.clone()));
    Some(info)
}

/// The size of a window's picture in pixels.
pub fn picture_size(w: &WindowInfo) -> (usize, usize) {
    (
        (w.width as f64 * w.scale).round() as usize,
        (w.height as f64 * w.scale).round() as usize,
    )
}

/// What the controller is told of the slot: a display at 0,0 of the picture's size.
pub fn display_info(slot: usize) -> Option<DisplayInfo> {
    let w = info(slot)?;
    let (width, height) = picture_size(&w);
    Some(DisplayInfo {
        x: 0,
        y: 0,
        width: width as _,
        height: height as _,
        name: if w.title.is_empty() {
            w.app.clone()
        } else {
            format!("{} - {}", w.app, w.title)
        },
        online: true,
        cursor_embedded: false,
        scale: w.scale,
        ..Default::default()
    })
}

/// A position in the picture's pixels as a desktop position, or `None` when it lies outside
/// the window (or the window is gone).
pub fn to_desktop(slot: usize, x: i32, y: i32) -> Option<(i32, i32)> {
    place(&info(slot)?, x, y)
}

fn place(w: &WindowInfo, x: i32, y: i32) -> Option<(i32, i32)> {
    let (pw, ph) = picture_size(w);
    if x < 0 || y < 0 || x as usize >= pw || y as usize >= ph || w.scale <= 0.0 {
        return None;
    }
    Some((
        w.x + (x as f64 / w.scale).floor() as i32,
        w.y + (y as f64 / w.scale).floor() as i32,
    ))
}

/// Brings the slot's window to the front unless it already has the keyboard.
pub fn ensure_focused(slot: usize) {
    let Some(w) = info(slot) else {
        return;
    };
    if w.focused && !w.minimized {
        return;
    }
    if let Err(err) = sr_window::focus(w.id) {
        log::warn!("window {} was not brought to the front: {err}", w.id);
    }
    SLOTS.lock().unwrap().infos.remove(&w.id);
}

/// Resizes the slot's window so that its picture is `width` x `height` pixels.
pub fn resize_picture(slot: usize, width: u32, height: u32) -> io::Result<()> {
    let w = info(slot).ok_or(io::ErrorKind::NotFound)?;
    let scale = if w.scale > 0.0 { w.scale } else { 1.0 };
    let r = sr_window::resize(
        w.id,
        (width as f64 / scale).round().max(1.0) as u32,
        (height as f64 / scale).round().max(1.0) as u32,
    );
    SLOTS.lock().unwrap().infos.remove(&w.id);
    r
}

/// The capturer of a slot, in the shape the video service takes.
pub struct WindowCapturer {
    inner: sr_window::Capturer,
    width: usize,
    height: usize,
}

// The window capture is made and used on the video service's own thread.
unsafe impl Send for WindowCapturer {}

impl WindowCapturer {
    pub fn new(slot: usize) -> io::Result<Self> {
        let id = window_of(slot).ok_or(io::ErrorKind::NotFound)?;
        let inner = sr_window::Capturer::new(id, CAPTURE_FPS)?;
        let (width, height) = inner.size();
        if width == 0 || height == 0 {
            return Err(io::Error::new(io::ErrorKind::Other, "the window has no size"));
        }
        Ok(Self {
            inner,
            width,
            height,
        })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }
}

impl TraitCapturer for WindowCapturer {
    fn frame<'a>(&'a mut self, timeout: Duration) -> io::Result<Frame<'a>> {
        let (width, height) = (self.width, self.height);
        let f = self.inner.frame(timeout)?;
        if (f.width, f.height) != (width, height) {
            // The encoder was made for the old size: the service starts again at the new one.
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "the window was resized from {width}x{height} to {}x{}",
                    f.width, f.height
                ),
            ));
        }
        #[cfg(target_os = "macos")]
        return Ok(Frame::PixelBuffer(PixelBuffer::with_bgra(
            f.data, f.width, f.height, f.stride,
        )));
        #[cfg(not(target_os = "macos"))]
        {
            // The pixel buffer takes its stride from the length, so no bytes past the rows.
            let len = (f.stride * f.height).min(f.data.len());
            Ok(Frame::PixelBuffer(PixelBuffer::new(
                &f.data[..len],
                scrap::Pixfmt::BGRA,
                f.width,
                f.height,
            )))
        }
    }

    #[cfg(windows)]
    fn is_gdi(&self) -> bool {
        false
    }

    #[cfg(windows)]
    fn set_gdi(&mut self) -> bool {
        false
    }

    #[cfg(feature = "vram")]
    fn device(&self) -> scrap::AdapterDevice {
        Default::default()
    }

    #[cfg(feature = "vram")]
    fn set_output_texture(&mut self, _texture: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(scale: f64) -> WindowInfo {
        WindowInfo {
            id: 7,
            pid: 1,
            app: "App".into(),
            app_id: String::new(),
            title: "Title".into(),
            x: 100,
            y: 50,
            width: 400,
            height: 300,
            scale,
            minimized: false,
            focused: true,
        }
    }

    #[test]
    fn picture_positions_become_desktop_positions() {
        let w = window(1.0);
        assert_eq!(place(&w, 0, 0), Some((100, 50)));
        assert_eq!(place(&w, 399, 299), Some((499, 349)));
        // A Retina picture has two pixels to the point.
        let w = window(2.0);
        assert_eq!(picture_size(&w), (800, 600));
        assert_eq!(place(&w, 799, 599), Some((499, 349)));
        assert_eq!(place(&w, 401, 3), Some((300, 51)));
    }

    #[test]
    fn positions_outside_the_window_are_refused() {
        let w = window(2.0);
        assert_eq!(place(&w, -1, 0), None);
        assert_eq!(place(&w, 0, -1), None);
        assert_eq!(place(&w, 800, 0), None);
        assert_eq!(place(&w, 0, 600), None);
    }

    #[test]
    fn slots_start_above_every_display() {
        assert!(!is_slot(0));
        assert!(!is_slot(SLOT_BASE - 1));
        assert!(is_slot(SLOT_BASE));
        // A window that does not exist takes no slot.
        assert_eq!(slot_of(u64::MAX - 3), None);
        assert_eq!(window_of(SLOT_BASE + MAX_SLOTS), None);
    }
}
