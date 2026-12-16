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
    /// Where each window was when last asked (`None`: it was gone).
    infos: HashMap<WindowId, (Instant, Option<WindowInfo>)>,
}

/// The window work itself: done in this process where the system lets it capture windows,
/// and by the helper in the person's session where it does not (Windows, running as SYSTEM:
/// `window_helper`).
mod backend {
    #[cfg(windows)]
    use super::super::window_helper::client as helper;
    use sr_window::{WindowId, WindowInfo};
    use std::{io, time::Duration};

    pub fn supported() -> bool {
        #[cfg(windows)]
        if helper::wanted() {
            return helper::supported();
        }
        sr_window::supported()
    }

    pub fn list() -> Vec<WindowInfo> {
        #[cfg(windows)]
        if helper::wanted() {
            return helper::list();
        }
        sr_window::list().unwrap_or_default()
    }

    pub fn info(id: WindowId) -> Option<WindowInfo> {
        #[cfg(windows)]
        if helper::wanted() {
            return helper::info(id);
        }
        sr_window::info(id)
    }

    pub fn focus(id: WindowId) -> io::Result<()> {
        #[cfg(windows)]
        if helper::wanted() {
            return helper::focus(id);
        }
        sr_window::focus(id)
    }

    pub fn resize(id: WindowId, width: u32, height: u32) -> io::Result<()> {
        #[cfg(windows)]
        if helper::wanted() {
            return helper::resize(id, width, height);
        }
        sr_window::resize(id, width, height)
    }

    pub fn move_to(id: WindowId, x: i32, y: i32) -> io::Result<()> {
        #[cfg(windows)]
        if helper::wanted() {
            return helper::move_to(id, x, y);
        }
        sr_window::move_to(id, x, y)
    }

    pub enum Capturer {
        Here(sr_window::Capturer),
        #[cfg(windows)]
        Helper(helper::Capturer),
    }

    impl Capturer {
        pub fn new(_slot: usize, id: WindowId, fps: u32) -> io::Result<Self> {
            #[cfg(windows)]
            if helper::wanted() {
                return helper::Capturer::new(_slot, id, fps).map(Self::Helper);
            }
            sr_window::Capturer::new(id, fps).map(Self::Here)
        }

        pub fn size(&self) -> (usize, usize) {
            match self {
                Self::Here(c) => c.size(),
                #[cfg(windows)]
                Self::Helper(c) => c.size(),
            }
        }

        pub fn frame(&mut self, timeout: Duration) -> io::Result<sr_window::Frame<'_>> {
            match self {
                Self::Here(c) => c.frame(timeout),
                #[cfg(windows)]
                Self::Helper(c) => c.frame(timeout),
            }
        }
    }
}

lazy_static::lazy_static! {
    static ref SLOTS: Mutex<Slots> = Default::default();
}

pub fn is_slot(idx: usize) -> bool {
    idx >= SLOT_BASE
}

/// Whether this machine captures single windows.
pub fn supported() -> bool {
    backend::supported()
}

/// The windows offered to a controller.
pub fn list() -> Vec<WindowInfo> {
    backend::list()
}

/// The slot of a window, taking a free one if it has none. `None` when the window is gone
/// or every slot is taken.
pub fn slot_of(id: WindowId) -> Option<usize> {
    backend::info(id)?;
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
            return info.clone();
        }
    }
    // A window that is gone is remembered as such for the same moment: its place is asked
    // for with every pointer event, and asking may cross to another process.
    let info = backend::info(id);
    let mut slots = SLOTS.lock().unwrap();
    if slots.windows.get(&slot) == Some(&id) {
        slots.infos.insert(id, (Instant::now(), info.clone()));
    }
    info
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
    if let Err(err) = backend::focus(w.id) {
        log::warn!("window {} was not brought to the front: {err}", w.id);
    }
    SLOTS.lock().unwrap().infos.remove(&w.id);
}

/// Resizes the slot's window so that its picture is `width` x `height` pixels.
pub fn resize_picture(slot: usize, width: u32, height: u32) -> io::Result<()> {
    let w = info(slot).ok_or(io::ErrorKind::NotFound)?;
    let scale = if w.scale > 0.0 { w.scale } else { 1.0 };
    let r = backend::resize(
        w.id,
        (width as f64 / scale).round().max(1.0) as u32,
        (height as f64 / scale).round().max(1.0) as u32,
    );
    SLOTS.lock().unwrap().infos.remove(&w.id);
    r
}

// ---------------------------------------------------------------------------------------
// A window dragged out of a desktop session (docs/DESIGN.md 3.6b).
// ---------------------------------------------------------------------------------------

/// A press of the left button in a desktop session: the window that was in front under the
/// pointer, as it was then, and where the pointer was (desktop positions).
#[derive(Debug, Clone, PartialEq)]
pub struct Press {
    pub window: WindowInfo,
    pub x: i32,
    pub y: i32,
}

fn contains(w: &WindowInfo, x: i32, y: i32) -> bool {
    x >= w.x
        && y >= w.y
        && (x as i64) < w.x as i64 + w.width as i64
        && (y as i64) < w.y as i64 + w.height as i64
}

/// The window in front at a desktop position; `windows` is front to back.
fn front_at(windows: &[WindowInfo], x: i32, y: i32) -> Option<&WindowInfo> {
    windows.iter().find(|w| !w.minimized && contains(w, x, y))
}

/// What a press of the left button at this desktop position took hold of, if a window.
pub fn press_at(x: i32, y: i32) -> Option<Press> {
    if !backend::supported() {
        return None;
    }
    let window = front_at(&backend::list(), x, y)?.clone();
    Some(Press { window, x, y })
}

/// Whether the pressed window has been following the pointer: it is somewhere else and has
/// the size it had. A window that is being resized by its edge changes its size, and one
/// whose content is dragged (a selection, a file) stays where it is.
fn follows(press: &Press, now: &WindowInfo) -> bool {
    !now.minimized
        && (now.x, now.y) != (press.window.x, press.window.y)
        && (now.width, now.height) == (press.window.width, press.window.height)
}

/// How deep the band along a window's top is that is taken for its title bar, in its picture's
/// pixels (DESIGN.md 3.6b).
const TITLE_BAND: f64 = 96.0;

/// Whether the press held the window by its title bar - the band along its top. Such a window is
/// taken although it did not move: a window as large as the screen, or one already at the top,
/// cannot go any further where the pointer takes it.
fn held_by_title(press: &Press, now: &WindowInfo) -> bool {
    let scale = if press.window.scale > 0.0 {
        press.window.scale
    } else {
        1.0
    };
    let depth = (press.y - press.window.y) as f64 * scale;
    !now.minimized
        && (0.0..=TITLE_BAND).contains(&depth)
        && (now.width, now.height) == (press.window.width, press.window.height)
}

/// A window as it is now, by its id.
pub fn by_id(id: WindowId) -> Option<WindowInfo> {
    backend::info(id)
}

/// The pressed window as it is now, when it has been following the pointer.
pub fn dragged(press: &Press) -> Option<WindowInfo> {
    let now = backend::info(press.window.id)?;
    (follows(press, &now) || held_by_title(press, &now)).then_some(now)
}

/// Where the pointer held the window, in its picture's pixels.
pub fn grab_point(press: &Press) -> (i32, i32) {
    let scale = if press.window.scale > 0.0 {
        press.window.scale
    } else {
        1.0
    };
    (
        ((press.x - press.window.x) as f64 * scale).round() as i32,
        ((press.y - press.window.y) as f64 * scale).round() as i32,
    )
}

/// How near its pressed place a window counts as back there. The look at a press takes a
/// moment, in which a window that is dragged at once has already moved a little: the place
/// the pointer brings it back to is the truer one.
const BACK_NEAR: i32 = 64;

fn is_back(press: &Press, now: &WindowInfo) -> bool {
    (now.x - press.window.x).abs() <= BACK_NEAR && (now.y - press.window.y).abs() <= BACK_NEAR
}

/// Puts a window back where it was pressed, unless the pointer brought it there.
pub fn put_back(press: &Press) {
    let Some(now) = backend::info(press.window.id) else {
        return;
    };
    if is_back(press, &now) {
        return;
    }
    if let Err(err) = backend::move_to(now.id, press.window.x, press.window.y) {
        log::warn!("window {} was not put back: {err}", now.id);
    }
}

/// Puts a window's top left corner at a desktop position and brings it to the front.
pub fn place_at(id: WindowId, x: i32, y: i32) {
    if backend::info(id).is_none() {
        return;
    }
    if let Err(err) = backend::move_to(id, x, y) {
        log::warn!("window {id} was not moved: {err}");
    }
    if let Err(err) = backend::focus(id) {
        log::warn!("window {id} was not brought to the front: {err}");
    }
    SLOTS.lock().unwrap().infos.remove(&id);
}

/// The capturer of a slot, in the shape the video service takes.
pub struct WindowCapturer {
    inner: backend::Capturer,
    width: usize,
    height: usize,
}

// The window capture is made and used on the video service's own thread.
unsafe impl Send for WindowCapturer {}

impl WindowCapturer {
    pub fn new(slot: usize) -> io::Result<Self> {
        let id = window_of(slot).ok_or(io::ErrorKind::NotFound)?;
        let inner = backend::Capturer::new(slot, id, CAPTURE_FPS)?;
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
        #[cfg(not(any(target_os = "macos", target_os = "android")))]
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
        // Android captures no single window (`sr_window::supported()` is false there), so no
        // frame ever comes this far; its pixel buffer has its own shape.
        #[cfg(target_os = "android")]
        {
            let len = (f.stride * f.height).min(f.data.len());
            Ok(Frame::PixelBuffer(PixelBuffer::new(
                &f.data[..len],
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
    fn a_press_takes_the_window_in_front() {
        let mut back = window(1.0);
        back.id = 8;
        let mut hidden = window(1.0);
        hidden.id = 9;
        hidden.minimized = true;
        let windows = [hidden, window(1.0), back];
        assert_eq!(front_at(&windows, 100, 50).map(|w| w.id), Some(7));
        assert_eq!(front_at(&windows, 499, 349).map(|w| w.id), Some(7));
        assert_eq!(front_at(&windows, 500, 50), None);
        assert_eq!(front_at(&windows, 99, 50), None);
    }

    #[test]
    fn a_window_held_by_its_title_bar_is_taken_although_it_did_not_move() {
        // 10 units below its top in a Retina picture: 20 pixels, in the title band.
        let press = Press {
            window: window(2.0),
            x: 150,
            y: 60,
        };
        assert!(held_by_title(&press, &window(2.0)));
        // 60 units down: 120 pixels, below the band - its content, not its title bar.
        let low = Press {
            window: window(2.0),
            x: 150,
            y: 110,
        };
        assert!(!held_by_title(&low, &window(2.0)));
        let mut resized = window(2.0);
        resized.height = 200;
        assert!(!held_by_title(&press, &resized));
        let mut minimized = window(2.0);
        minimized.minimized = true;
        assert!(!held_by_title(&press, &minimized));
    }

    #[test]
    fn only_a_window_that_moved_whole_follows_the_pointer() {
        let press = Press {
            window: window(2.0),
            x: 150,
            y: 60,
        };
        // Where it was: its content is dragged, not the window.
        assert!(!follows(&press, &window(2.0)));
        let mut moved = window(2.0);
        moved.x = -200;
        assert!(follows(&press, &moved));
        // Dragged by its left edge: it moved and changed its size.
        let mut resized = moved.clone();
        resized.width = 700;
        assert!(!follows(&press, &resized));
        let mut minimized = moved.clone();
        minimized.minimized = true;
        assert!(!follows(&press, &minimized));
        // The pointer held it 50 x 10 units from its corner: twice that in a Retina picture.
        assert_eq!(grab_point(&press), (100, 20));
        // Brought back by the pointer to within a little of where the press saw it.
        let mut near = window(2.0);
        near.x += 12;
        near.y -= 30;
        assert!(is_back(&press, &near));
        assert!(!is_back(&press, &moved));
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
