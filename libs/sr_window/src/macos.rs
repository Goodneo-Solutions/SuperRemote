//! macOS: the window list from Core Graphics, the picture from ScreenCaptureKit, focus and
//! resize through the Accessibility API.
//!
//! What it needs from the system:
//! - macOS 12.3 for the capture (ScreenCaptureKit). Nothing of ScreenCaptureKit is used
//!   before its classes were found at run time, and no symbol of it is imported (the one
//!   constant it needs is looked up with `dlsym`), so a binary that links the framework
//!   weakly still starts on an older system, where `supported()` is false.
//! - the Screen Recording permission for the capture and for window titles. It is only ever
//!   read (`CGPreflightScreenCaptureAccess`), never asked for: without it `supported()` is
//!   false, titles are empty and `Capturer::new` answers `PermissionDenied`.
//! - the Accessibility permission for `resize`, for raising one window in `focus`, and for
//!   exact `minimized` / `focused`. It is only read too (`AXIsProcessTrusted`). Without it
//!   `minimized` is "not on screen" and `focused` is the frontmost listed window.
//!
//! Nothing here needs the main thread or a run loop.

use super::{Frame, WindowId, WindowInfo};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
    sel, AllocAnyThread, ClassType, DefinedClass,
};
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_core_foundation::{CFArray, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen,
    kCGWindowLayer, kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
    kCGWindowSharingState, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGError,
    CGGetActiveDisplayList, CGPreflightScreenCaptureAccess, CGWindowListCopyWindowInfo,
    CGWindowListCreateDescriptionFromArray, CGWindowListOption,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    kCVPixelFormatType_32BGRA, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{ns_string, NSArray, NSDictionary, NSError, NSNumber, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamOutput, SCStreamOutputType,
};
use std::{
    collections::HashMap,
    ffi::{c_void, CStr},
    io,
    sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

// ---------------------------------------------------------------------------------------
// The pure parts
// ---------------------------------------------------------------------------------------

/// A window narrower or lower than this (in points) is not one a person picks: status
/// items, tool tips, the 1 x 1 helper windows many applications keep.
const MIN_SIDE: f64 = 64.0;

/// One entry of the system's window list, as far as the rules below need it.
#[derive(Debug, Clone, PartialEq)]
struct Raw {
    id: u32,
    pid: i32,
    layer: i64,
    owner: String,
    title: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    alpha: f64,
    /// `kCGWindowSharingState`: 0 means the window refuses to be read by others.
    sharing: i64,
    on_screen: bool,
}

/// Whether an entry is a window a person would pick.
///
/// - layer 0 only: menus, the Dock, the menu bar, tool tips and overlays live on others;
/// - an owner with a name and a process, and not this process;
/// - at least `MIN_SIDE` on both sides, visible at all (alpha) and readable (sharing);
/// - a window that is not on screen must have a title when titles can be read
///   (`titles_readable`: the Screen Recording permission): applications keep untitled
///   layer-0 windows that never show, and only the title tells them from a minimized
///   document or a window on another space. Without the permission no title is readable,
///   so these stay in the list.
fn wanted(w: &Raw, own_pid: i32, titles_readable: bool) -> bool {
    w.id != 0
        && w.layer == 0
        && w.pid > 0
        && w.pid != own_pid
        && !w.owner.is_empty()
        && w.width >= MIN_SIDE
        && w.height >= MIN_SIDE
        && w.alpha > 0.0
        && w.sharing != 0
        && (w.on_screen || !titles_readable || !w.title.is_empty())
}

/// Copies `height` rows of `row_bytes` bytes out of a picture whose rows are `src_stride`
/// bytes apart into `dst`, whose rows then follow each other without padding. Rows the
/// source is too short for are left out; returns the rows copied.
fn copy_rows(
    src: &[u8],
    src_stride: usize,
    row_bytes: usize,
    height: usize,
    dst: &mut Vec<u8>,
) -> usize {
    dst.clear();
    if row_bytes == 0 || src_stride < row_bytes {
        return 0;
    }
    dst.reserve(row_bytes * height);
    let mut rows = 0;
    for y in 0..height {
        let start = y * src_stride;
        match src.get(start..start + row_bytes) {
            Some(row) => dst.extend_from_slice(row),
            None => break,
        }
        rows += 1;
    }
    rows
}

/// Whether a picture whose rows are `src_stride` bytes apart shows exactly what `last`
/// (rows of `row_bytes` without padding) shows.
fn same_rows(src: &[u8], src_stride: usize, row_bytes: usize, height: usize, last: &[u8]) -> bool {
    if row_bytes == 0 || src_stride < row_bytes || last.len() != row_bytes * height {
        return false;
    }
    (0..height).all(|y| {
        src.get(y * src_stride..y * src_stride + row_bytes)
            == Some(&last[y * row_bytes..(y + 1) * row_bytes])
    })
}

/// A display: its place on the desktop in points and its pixels per point.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Display {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
}

/// The scale of the display the rectangle is mostly on; the first display's (the main one)
/// when it is on none; 1.0 without displays.
fn scale_for(displays: &[Display], x: f64, y: f64, width: f64, height: f64) -> f64 {
    let mut best = (0.0, displays.first().map(|d| d.scale).unwrap_or(1.0));
    for d in displays {
        let w = (x + width).min(d.x + d.width) - x.max(d.x);
        let h = (y + height).min(d.y + d.height) - y.max(d.y);
        if w > 0.0 && h > 0.0 && w * h > best.0 {
            best = (w * h, d.scale);
        }
    }
    best.1
}

/// The size of a window's picture in pixels.
fn pixel_size(width: f64, height: f64, scale: f64) -> (usize, usize) {
    (
        (width * scale).round().max(1.0) as usize,
        (height * scale).round().max(1.0) as usize,
    )
}

fn to_info(w: &Raw, app_id: String, scale: f64, minimized: bool, focused: bool) -> WindowInfo {
    WindowInfo {
        id: w.id as WindowId,
        pid: w.pid as u32,
        app: w.owner.clone(),
        app_id,
        title: w.title.clone(),
        x: w.x.round() as i32,
        y: w.y.round() as i32,
        width: w.width.round().max(0.0) as u32,
        height: w.height.round().max(0.0) as u32,
        scale,
        minimized,
        focused,
    }
}

// ---------------------------------------------------------------------------------------
// The window list
// ---------------------------------------------------------------------------------------

type Entry = NSDictionary<NSString, AnyObject>;

fn key(k: &'static objc2_core_foundation::CFString) -> &'static NSString {
    // CFString and NSString are the same object.
    unsafe { &*(k as *const objc2_core_foundation::CFString as *const NSString) }
}

fn number(entry: &Entry, k: &NSString) -> Option<Retained<AnyObject>> {
    entry
        .objectForKey(k)
        .filter(|v| v.downcast_ref::<NSNumber>().is_some())
}

fn int(entry: &Entry, k: &NSString) -> Option<i64> {
    number(entry, k).and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.longLongValue()))
}

fn float(entry: &Entry, k: &NSString) -> Option<f64> {
    number(entry, k).and_then(|v| v.downcast_ref::<NSNumber>().map(|n| n.doubleValue()))
}

fn string(entry: &Entry, k: &NSString) -> String {
    entry
        .objectForKey(k)
        .and_then(|v| v.downcast_ref::<NSString>().map(|s| s.to_string()))
        .unwrap_or_default()
}

fn raw(entry: &Entry) -> Option<Raw> {
    let (kn, kp, kl, ko, kt, kb, ka, ks, kv) = unsafe {
        (
            key(kCGWindowNumber),
            key(kCGWindowOwnerPID),
            key(kCGWindowLayer),
            key(kCGWindowOwnerName),
            key(kCGWindowName),
            key(kCGWindowBounds),
            key(kCGWindowAlpha),
            key(kCGWindowSharingState),
            key(kCGWindowIsOnscreen),
        )
    };
    let bounds = entry.objectForKey(kb)?;
    let bounds: &Entry = unsafe { &*(Retained::as_ptr(&bounds) as *const Entry) };
    if !unsafe { msg_send![bounds, isKindOfClass: NSDictionary::<NSString, AnyObject>::class()] } {
        return None;
    }
    Some(Raw {
        id: int(entry, kn)? as u32,
        pid: int(entry, kp)? as i32,
        layer: int(entry, kl)?,
        owner: string(entry, ko),
        title: string(entry, kt),
        x: float(bounds, ns_string!("X"))?,
        y: float(bounds, ns_string!("Y"))?,
        width: float(bounds, ns_string!("Width"))?,
        height: float(bounds, ns_string!("Height"))?,
        alpha: float(entry, ka).unwrap_or(1.0),
        sharing: int(entry, ks).unwrap_or(1),
        on_screen: int(entry, kv).unwrap_or(0) != 0,
    })
}

fn raw_list(option: CGWindowListOption, relative_to: u32) -> Option<Vec<Raw>> {
    let list = CGWindowListCopyWindowInfo(option, relative_to)?;
    // CFArray of CFDictionary = NSArray of NSDictionary.
    let list: &NSArray<Entry> = unsafe { &*(&*list as *const _ as *const NSArray<Entry>) };
    Some(list.iter().filter_map(|e| raw(&e)).collect())
}

/// One window by its number, whatever it is and wherever (minimized, on another space);
/// `None` once it is gone.
fn raw_one(id: u32) -> Option<Raw> {
    // The array holds the numbers themselves, not objects.
    let mut ids = [id as usize as *const c_void];
    let list = unsafe {
        let ids = CFArray::new(None, ids.as_mut_ptr(), 1, std::ptr::null())?;
        CGWindowListCreateDescriptionFromArray(Some(&ids))?
    };
    let list: &NSArray<Entry> = unsafe { &*(&*list as *const _ as *const NSArray<Entry>) };
    list.iter().filter_map(|e| raw(&e)).find(|w| w.id == id)
}

fn displays() -> Vec<Display> {
    let mut ids = [0u32; 32];
    let mut n = 0u32;
    if unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n) }
        != CGError::Success
    {
        return Vec::new();
    }
    ids[..(n as usize).min(ids.len())]
        .iter()
        .map(|&id| {
            let b = CGDisplayBounds(id);
            let scale = CGDisplayCopyDisplayMode(id)
                .map(|m| {
                    let (px, pt) = (
                        CGDisplayMode::pixel_width(Some(&m)),
                        CGDisplayMode::width(Some(&m)),
                    );
                    if px > 0 && pt > 0 {
                        px as f64 / pt as f64
                    } else {
                        1.0
                    }
                })
                .unwrap_or(1.0);
            Display {
                x: b.origin.x,
                y: b.origin.y,
                width: b.size.width,
                height: b.size.height,
                scale,
            }
        })
        .collect()
}

fn bundle_id(pid: i32) -> String {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
        .and_then(|app| app.bundleIdentifier())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn own_pid() -> i32 {
    std::process::id() as i32
}

/// The listed windows of the system, on screen ones first (front to back, as the system
/// gives them), then the others.
fn wanted_list() -> io::Result<Vec<Raw>> {
    let all = raw_list(
        CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )
    .ok_or_else(|| io::Error::other("the system gave no window list"))?;
    let readable = CGPreflightScreenCaptureAccess();
    let own = own_pid();
    let mut list: Vec<Raw> = all
        .into_iter()
        .filter(|w| wanted(w, own, readable))
        .collect();
    // Stable: the system's order stays within each half.
    list.sort_by_key(|w| !w.on_screen);
    Ok(list)
}

/// What the Accessibility API tells, or what stands in for it.
struct States {
    /// The window with the keyboard.
    focused: Option<u32>,
    /// pid -> the minimized windows of that application; `None` when unknown.
    minimized: HashMap<i32, Option<Vec<u32>>>,
    trusted: bool,
}

impl States {
    fn new(list: &[Raw]) -> Self {
        let trusted = ax::trusted();
        let focused = trusted
            .then(ax::focused_window)
            .flatten()
            // The frontmost listed window: the first one on screen.
            .or_else(|| list.iter().find(|w| w.on_screen).map(|w| w.id));
        Self {
            focused,
            minimized: HashMap::new(),
            trusted,
        }
    }

    fn minimized(&mut self, w: &Raw) -> bool {
        if w.on_screen {
            return false;
        }
        if !self.trusted {
            return true;
        }
        match self
            .minimized
            .entry(w.pid)
            .or_insert_with(|| ax::minimized_windows(w.pid))
        {
            Some(ids) => ids.contains(&w.id),
            // The application did not answer: not on screen is all that is known.
            None => true,
        }
    }
}

pub fn supported() -> bool {
    sck_present() && CGPreflightScreenCaptureAccess()
}

pub fn list() -> io::Result<Vec<WindowInfo>> {
    let list = wanted_list()?;
    let displays = displays();
    let mut states = States::new(&list);
    let mut apps: HashMap<i32, String> = HashMap::new();
    Ok(list
        .iter()
        .map(|w| {
            let app_id = apps
                .entry(w.pid)
                .or_insert_with(|| bundle_id(w.pid))
                .clone();
            let scale = scale_for(&displays, w.x, w.y, w.width, w.height);
            let minimized = states.minimized(w);
            to_info(w, app_id, scale, minimized, states.focused == Some(w.id))
        })
        .collect())
}

pub fn info(id: WindowId) -> Option<WindowInfo> {
    let id = u32::try_from(id).ok()?;
    let w = raw_one(id)?;
    let mut states = States {
        focused: None,
        minimized: HashMap::new(),
        trusted: ax::trusted(),
    };
    states.focused = if states.trusted {
        ax::focused_window()
    } else {
        None
    };
    if states.focused.is_none() {
        // Without the Accessibility API the answer is in the order of the whole list.
        states.focused = wanted_list()
            .ok()
            .and_then(|l| l.iter().find(|w| w.on_screen).map(|w| w.id));
    }
    let scale = scale_for(&displays(), w.x, w.y, w.width, w.height);
    let minimized = states.minimized(&w);
    Some(to_info(
        &w,
        bundle_id(w.pid),
        scale,
        minimized,
        states.focused == Some(id),
    ))
}

fn gone() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "the window is gone")
}

fn no_accessibility() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "the Accessibility permission is not granted",
    )
}

/// Activates the owning application and, with the Accessibility permission, restores and
/// raises this one window. Without the permission the application is still activated (its
/// front window gets the keyboard) and the answer is `PermissionDenied`, since nothing can
/// make it this window.
pub fn focus(id: WindowId) -> io::Result<()> {
    let id = u32::try_from(id).map_err(|_| gone())?;
    let w = raw_one(id).ok_or_else(gone)?;
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(w.pid);
    let activate = || {
        if let Some(app) = &app {
            if app.isHidden() {
                app.unhide();
            }
            // "Ignoring other apps" is what lets a background process bring another
            // application forward; newer systems ignore the flag and decide themselves.
            #[allow(deprecated)]
            app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
        }
    };
    if !ax::trusted() {
        activate();
        return Err(no_accessibility());
    }
    let mut window = ax::window(w.pid, &w);
    if window.is_none() {
        // A window on another space is not among the application's Accessibility windows
        // until the system has moved to it: activating does that.
        activate();
        let until = Instant::now() + Duration::from_millis(800);
        while window.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
            window = raw_one(id).and_then(|w| ax::window(w.pid, &w));
        }
    }
    let Some(window) = window else {
        return Err(if raw_one(id).is_none() {
            gone()
        } else {
            io::Error::other("the application does not give the window to the Accessibility API")
        });
    };
    if ax::bool_attr(&window, ns_string!("AXMinimized")) == Some(true) {
        ax::set_bool(&window, ns_string!("AXMinimized"), false)?;
    }
    ax::perform(&window, ns_string!("AXRaise"))?;
    // Not every window takes "main" (panels); raised and activated is what counts.
    let _ = ax::set_bool(&window, ns_string!("AXMain"), true);
    let _ = ax::set_bool(&ax::application(w.pid), ns_string!("AXFrontmost"), true);
    activate();
    Ok(())
}

pub fn resize(id: WindowId, width: u32, height: u32) -> io::Result<()> {
    let id = u32::try_from(id).map_err(|_| gone())?;
    let w = raw_one(id).ok_or_else(gone)?;
    if !ax::trusted() {
        return Err(no_accessibility());
    }
    let window = ax::window(w.pid, &w).ok_or_else(|| {
        io::Error::other("the application does not give the window to the Accessibility API")
    })?;
    ax::set_size(&window, width as f64, height as f64)
}

pub fn move_to(id: WindowId, x: i32, y: i32) -> io::Result<()> {
    let id = u32::try_from(id).map_err(|_| gone())?;
    let w = raw_one(id).ok_or_else(gone)?;
    if !ax::trusted() {
        return Err(no_accessibility());
    }
    let window = ax::window(w.pid, &w).ok_or_else(|| {
        io::Error::other("the application does not give the window to the Accessibility API")
    })?;
    ax::set_position(&window, x as f64, y as f64)
}

// ---------------------------------------------------------------------------------------
// The Accessibility API (ApplicationServices), declared here: a handful of C functions.
// ---------------------------------------------------------------------------------------

mod ax {
    use super::*;

    const SUCCESS: i32 = 0;
    const VALUE_CGPOINT: u32 = 1;
    const VALUE_CGSIZE: u32 = 2;
    /// How long one application may take to answer. An application that hangs must not
    /// hang the list.
    const TIMEOUT: f32 = 0.5;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXUIElementCreateApplication(pid: i32) -> *mut AnyObject;
        fn AXUIElementCreateSystemWide() -> *mut AnyObject;
        fn AXUIElementSetMessagingTimeout(element: *const AnyObject, seconds: f32) -> i32;
        fn AXUIElementCopyAttributeValue(
            element: *const AnyObject,
            attribute: *const NSString,
            value: *mut *mut AnyObject,
        ) -> i32;
        fn AXUIElementSetAttributeValue(
            element: *const AnyObject,
            attribute: *const NSString,
            value: *const AnyObject,
        ) -> i32;
        fn AXUIElementPerformAction(element: *const AnyObject, action: *const NSString) -> i32;
        fn AXUIElementGetPid(element: *const AnyObject, pid: *mut i32) -> i32;
        fn AXValueCreate(kind: u32, value: *const c_void) -> *mut AnyObject;
        fn AXValueGetValue(value: *const AnyObject, kind: u32, out: *mut c_void) -> u8;
    }

    /// `_AXUIElementGetWindow`: the window number of an Accessibility window. Not in the
    /// headers, so it is looked up by name; without it windows are matched by their frame.
    fn window_number(element: &AnyObject) -> Option<Option<u32>> {
        type F = unsafe extern "C" fn(*const AnyObject, *mut u32) -> i32;
        static F: OnceLock<Option<F>> = OnceLock::new();
        let f = (*F.get_or_init(|| {
            let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_AXUIElementGetWindow".as_ptr()) };
            (!p.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, F>(p) })
        }))?;
        let mut id = 0u32;
        Some((unsafe { f(element, &mut id) } == SUCCESS && id != 0).then_some(id))
    }

    pub fn trusted() -> bool {
        unsafe { AXIsProcessTrusted() != 0 }
    }

    /// Takes over an object a "Create" or "Copy" function returned.
    fn owned(p: *mut AnyObject) -> Option<Retained<AnyObject>> {
        // Every Core Foundation object is an Objective-C object as far as retain and
        // release go.
        unsafe { Retained::from_raw(p) }
    }

    pub fn application(pid: i32) -> Retained<AnyObject> {
        let app = owned(unsafe { AXUIElementCreateApplication(pid) })
            .expect("AXUIElementCreateApplication returns an element");
        unsafe { AXUIElementSetMessagingTimeout(&*app, TIMEOUT) };
        app
    }

    fn attr(element: &AnyObject, name: &NSString) -> Result<Retained<AnyObject>, i32> {
        let mut value = std::ptr::null_mut();
        let e = unsafe { AXUIElementCopyAttributeValue(element, name, &mut value) };
        if e != SUCCESS {
            return Err(e);
        }
        owned(value).ok_or(-1)
    }

    pub fn bool_attr(element: &AnyObject, name: &NSString) -> Option<bool> {
        attr(element, name)
            .ok()?
            .downcast_ref::<NSNumber>()
            .map(|n| n.boolValue())
    }

    fn error(what: &str, e: i32) -> io::Error {
        let kind = match e {
            -25211 => io::ErrorKind::PermissionDenied, // kAXErrorAPIDisabled
            -25202 => io::ErrorKind::NotFound,         // kAXErrorInvalidUIElement
            -25204 => io::ErrorKind::TimedOut,         // kAXErrorCannotComplete
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, format!("{what}: Accessibility error {e}"))
    }

    pub fn set_bool(element: &AnyObject, name: &NSString, value: bool) -> io::Result<()> {
        let v = NSNumber::numberWithBool(value);
        let v: &AnyObject = &v;
        match unsafe { AXUIElementSetAttributeValue(element, name, v) } {
            SUCCESS => Ok(()),
            e => Err(error(&name.to_string(), e)),
        }
    }

    pub fn perform(element: &AnyObject, action: &NSString) -> io::Result<()> {
        match unsafe { AXUIElementPerformAction(element, action) } {
            SUCCESS => Ok(()),
            e => Err(error(&action.to_string(), e)),
        }
    }

    pub fn set_size(window: &AnyObject, width: f64, height: f64) -> io::Result<()> {
        let size = CGSize { width, height };
        let value = owned(unsafe { AXValueCreate(VALUE_CGSIZE, &size as *const _ as *const _) })
            .ok_or_else(|| io::Error::other("AXValueCreate failed"))?;
        match unsafe { AXUIElementSetAttributeValue(window, ns_string!("AXSize"), &*value) } {
            SUCCESS => Ok(()),
            e => Err(error("AXSize", e)),
        }
    }

    pub fn set_position(window: &AnyObject, x: f64, y: f64) -> io::Result<()> {
        let point = CGPoint { x, y };
        let value = owned(unsafe { AXValueCreate(VALUE_CGPOINT, &point as *const _ as *const _) })
            .ok_or_else(|| io::Error::other("AXValueCreate failed"))?;
        match unsafe { AXUIElementSetAttributeValue(window, ns_string!("AXPosition"), &*value) } {
            SUCCESS => Ok(()),
            e => Err(error("AXPosition", e)),
        }
    }

    fn frame(window: &AnyObject) -> Option<CGRect> {
        let p = attr(window, ns_string!("AXPosition")).ok()?;
        let s = attr(window, ns_string!("AXSize")).ok()?;
        let mut rect = CGRect::default();
        let ok = unsafe {
            AXValueGetValue(
                &*p,
                VALUE_CGPOINT,
                &mut rect.origin as *mut CGPoint as *mut _,
            ) != 0
                && AXValueGetValue(&*s, VALUE_CGSIZE, &mut rect.size as *mut CGSize as *mut _) != 0
        };
        ok.then_some(rect)
    }

    /// The application's windows as the Accessibility API has them: those of the current
    /// space and the minimized ones. `None` when the application does not answer.
    fn windows(pid: i32) -> Option<Vec<Retained<AnyObject>>> {
        let list = attr(&application(pid), ns_string!("AXWindows")).ok()?;
        let list = list.downcast::<NSArray>().ok()?;
        Some(list.iter().collect())
    }

    /// The Accessibility window that is this window.
    pub fn window(pid: i32, w: &Raw) -> Option<Retained<AnyObject>> {
        let windows = windows(pid)?;
        // By number where the system tells it.
        let mut numbered = false;
        for win in &windows {
            match window_number(win) {
                Some(Some(id)) if id == w.id => return Some(win.clone()),
                Some(_) => numbered = true,
                None => {}
            }
        }
        if numbered {
            return None;
        }
        // Else by frame, and by title when more than one has that frame.
        let same: Vec<_> = windows
            .into_iter()
            .filter(|win| {
                frame(win).is_some_and(|f| {
                    (f.origin.x - w.x).abs() < 1.0
                        && (f.origin.y - w.y).abs() < 1.0
                        && (f.size.width - w.width).abs() < 1.0
                        && (f.size.height - w.height).abs() < 1.0
                })
            })
            .collect();
        if same.len() > 1 {
            if let Some(win) = same.iter().find(|win| {
                attr(win, ns_string!("AXTitle"))
                    .ok()
                    .and_then(|t| t.downcast_ref::<NSString>().map(|t| t.to_string()))
                    .is_some_and(|t| t == w.title)
            }) {
                return Some(win.clone());
            }
        }
        same.into_iter().next()
    }

    /// The minimized windows of an application, by number. `None` when the application
    /// does not answer or the numbers cannot be told.
    pub fn minimized_windows(pid: i32) -> Option<Vec<u32>> {
        let mut ids = Vec::new();
        for win in windows(pid)? {
            if bool_attr(&win, ns_string!("AXMinimized")) == Some(true) {
                ids.push(window_number(&win)??);
            }
        }
        Some(ids)
    }

    /// The window that has the keyboard.
    pub fn focused_window() -> Option<u32> {
        let system = owned(unsafe { AXUIElementCreateSystemWide() })?;
        unsafe { AXUIElementSetMessagingTimeout(&*system, TIMEOUT) };
        let app = attr(&system, ns_string!("AXFocusedApplication")).ok()?;
        let mut pid = 0;
        if unsafe { AXUIElementGetPid(&*app, &mut pid) } != SUCCESS {
            return None;
        }
        let window = attr(&application(pid), ns_string!("AXFocusedWindow")).ok()?;
        window_number(&window)?
    }
}

// ---------------------------------------------------------------------------------------
// The capture
// ---------------------------------------------------------------------------------------

/// Whether ScreenCaptureKit is in this system (macOS 12.3).
fn sck_present() -> bool {
    static PRESENT: OnceLock<bool> = OnceLock::new();
    *PRESENT.get_or_init(|| {
        if AnyClass::get(c"SCStream").is_none() {
            // Linked weakly or not at all: load it, where it exists.
            unsafe {
                libc::dlopen(
                    c"/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit"
                        .as_ptr(),
                    libc::RTLD_LAZY | libc::RTLD_GLOBAL,
                );
            }
        }
        [
            "SCStream",
            "SCContentFilter",
            "SCStreamConfiguration",
            "SCShareableContent",
        ]
        .iter()
        .all(|name| {
            let name = std::ffi::CString::new(*name).unwrap_or_default();
            AnyClass::get(&name).is_some()
        })
    })
}

/// `SCStreamFrameInfoStatus`, the key of a frame's status among its attachments. Looked up
/// by name so that the binary imports no symbol of ScreenCaptureKit.
fn status_key() -> &'static NSString {
    struct Key(Retained<NSString>);
    // An immutable string, never released.
    unsafe impl Send for Key {}
    unsafe impl Sync for Key {}
    static KEY: OnceLock<Key> = OnceLock::new();
    &KEY.get_or_init(|| {
        let name: &CStr = c"SCStreamFrameInfoStatus";
        let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) } as *const *mut NSString;
        let found = (!p.is_null())
            .then(|| unsafe { Retained::retain(*p) })
            .flatten();
        // The constant's value since the framework exists.
        Key(found.unwrap_or_else(|| NSString::from_str("SCStreamUpdateFrameStatus")))
    })
    .0
}

/// What the stream's queue leaves for `frame()`.
#[derive(Default)]
struct State {
    /// The newest complete frame: rows of `width * 4` bytes. It stays here for the next
    /// frame to be compared with; `frame()` takes a copy.
    data: Vec<u8>,
    width: usize,
    height: usize,
    /// Set by the queue, cleared when `frame()` takes the frame.
    fresh: bool,
    /// The stream stopped by itself, with this description.
    stopped: Option<String>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    cond: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while the lock was held leaves nothing half-written that matters.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

define_class!(
    // The stream's output and delegate. Called on the capture's own dispatch queue.
    #[unsafe(super(NSObject))]
    #[name = "SRWindowCaptureSink"]
    #[ivars = Arc<Shared>]
    struct Sink;

    unsafe impl NSObjectProtocol for Sink {}

    unsafe impl SCStreamOutput for Sink {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                self.take(sample);
            }
        }
    }

    unsafe impl SCStreamDelegate for Sink {
        #[unsafe(method(stream:didStopWithError:))]
        unsafe fn stopped(&self, _stream: &SCStream, error: &NSError) {
            let shared = self.ivars();
            shared.lock().stopped = Some(describe(error));
            shared.cond.notify_all();
        }
    }
);

impl Sink {
    fn new(shared: Arc<Shared>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(shared);
        unsafe { msg_send![super(this), init] }
    }

    fn take(&self, sample: &CMSampleBuffer) {
        // Only complete frames carry a new picture; idle, blank, suspended ones do not.
        let complete = unsafe { sample.sample_attachments_array(false) }
            .and_then(|list| {
                let list: &NSArray<Entry> =
                    unsafe { &*(&*list as *const _ as *const NSArray<Entry>) };
                list.firstObject()
            })
            .and_then(|info| int(&info, status_key()))
            == Some(SCFrameStatus::Complete.0 as i64);
        if !complete {
            return;
        }
        let Some(buffer) = (unsafe { sample.image_buffer() }) else {
            return;
        };
        if CVPixelBufferGetPixelFormatType(&buffer) != kCVPixelFormatType_32BGRA {
            return;
        }
        let flags = CVPixelBufferLockFlags::ReadOnly;
        if unsafe { CVPixelBufferLockBaseAddress(&buffer, flags) } != 0 {
            return;
        }
        let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
        let (width, height, stride) = (
            CVPixelBufferGetWidth(&buffer),
            CVPixelBufferGetHeight(&buffer),
            CVPixelBufferGetBytesPerRow(&buffer),
        );
        if !base.is_null() && width > 0 && height > 0 && stride >= width * 4 {
            // The last row need not be padded to the stride.
            let src =
                unsafe { std::slice::from_raw_parts(base, stride * (height - 1) + width * 4) };
            let shared = self.ivars();
            let mut state = shared.lock();
            let state = &mut *state;
            // The system sends a window's picture at every interval, changed or not, and
            // calls each of them complete: a frame that shows what the last one showed is
            // not a frame.
            let still = (state.width, state.height) == (width, height)
                && same_rows(src, stride, width * 4, height, &state.data);
            if !still && copy_rows(src, stride, width * 4, height, &mut state.data) == height {
                state.width = width;
                state.height = height;
                state.fresh = true;
                shared.cond.notify_all();
            }
        }
        unsafe { CVPixelBufferUnlockBaseAddress(&buffer, flags) };
    }
}

fn describe(error: &NSError) -> String {
    format!(
        "{} ({} {})",
        error.localizedDescription(),
        error.domain(),
        error.code()
    )
}

fn sck_error(what: &str, error: &NSError) -> io::Error {
    let kind = match error.code() {
        -3801 => io::ErrorKind::PermissionDenied, // the user declined
        -3813 | -3815 => io::ErrorKind::NotFound, // no window list, no capture source
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, format!("{what}: {}", describe(error)))
}

/// Carries Objective-C objects from a completion handler's queue to the waiting thread.
/// The objects it is used for are immutable or made for use from any thread.
struct Carried<T>(T);
unsafe impl<T> Send for Carried<T> {}

/// How long the system may take to answer a request (the list of what can be captured,
/// start).
const ANSWER: Duration = Duration::from_secs(10);

fn timed_out(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, format!("{what}: no answer"))
}

/// ScreenCaptureKit's own object for the window.
fn content_filter(id: u32) -> io::Result<Retained<SCContentFilter>> {
    type Answer = io::Result<Carried<Retained<SCContentFilter>>>;
    let (tx, rx) = mpsc::sync_channel::<Answer>(1);
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let answer = match unsafe { content.as_ref() } {
                Some(content) => unsafe { content.windows() }
                    .iter()
                    .find(|w| unsafe { w.windowID() } == id)
                    .map(|w| unsafe {
                        Carried(SCContentFilter::initWithDesktopIndependentWindow(
                            SCContentFilter::alloc(),
                            &w,
                        ))
                    })
                    .ok_or_else(gone),
                None => Err(match unsafe { error.as_ref() } {
                    Some(e) => sck_error("the windows that can be captured", e),
                    None => io::Error::other("the system gave no windows to capture"),
                }),
            };
            let _ = tx.try_send(answer);
        },
    );
    unsafe {
        // Windows that are not on screen too: a minimized window can be captured once it
        // is restored, and one on another space at once.
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, false, &handler,
        );
    }
    rx.recv_timeout(ANSWER)
        .map_err(|_| timed_out("the windows that can be captured"))?
        .map(|c| c.0)
}

fn configuration(width: usize, height: usize, fps: u32) -> Retained<SCStreamConfiguration> {
    unsafe {
        let c = SCStreamConfiguration::new();
        c.setWidth(width);
        c.setHeight(height);
        c.setPixelFormat(kCVPixelFormatType_32BGRA);
        c.setColorSpaceName(kCGColorSpaceSRGB);
        c.setMinimumFrameInterval(CMTime {
            value: 1,
            timescale: fps.clamp(1, 240) as i32,
            flags: CMTimeFlags::Valid,
            epoch: 0,
        });
        // The remote cursor is drawn by the application itself.
        c.setShowsCursor(false);
        // The window as it is, not stretched: between a resize and the stream following
        // it, a frame is cut or has an empty edge rather than a wrong scale.
        c.setScalesToFit(false);
        c.setQueueDepth(3);
        // macOS 14: the window without its shadow around it, as on the systems before.
        if c.respondsToSelector(sel!(setIgnoreShadowsSingleWindow:)) {
            c.setIgnoreShadowsSingleWindow(true);
        }
        c
    }
}

/// How often `frame()` looks at the window itself (is it there, what size has it).
const LOOK: Duration = Duration::from_millis(100);
/// After a resize, frames of another size are dropped for this long; then the stream's
/// size is taken as it is.
const SETTLE: Duration = Duration::from_secs(1);

pub struct Capturer {
    id: u32,
    fps: u32,
    stream: Retained<SCStream>,
    sink: Retained<Sink>,
    // Kept for as long as the stream delivers to it.
    _queue: DispatchRetained<DispatchQueue>,
    shared: Arc<Shared>,
    /// The frame `frame()` handed out last.
    current: Vec<u8>,
    size: (usize, usize),
    resized: Option<Instant>,
    looked: Instant,
}

// The stream, its configuration and the queue are made to be used from any thread, the
// sink only touches `Shared`, and a `Capturer` is used by one thread at a time (`&mut`).
unsafe impl Send for Capturer {}

impl Capturer {
    pub fn new(id: WindowId, fps: u32) -> io::Result<Self> {
        if !sck_present() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "single windows are captured from macOS 12.3 on",
            ));
        }
        // Asking ScreenCaptureKit without the permission would make the system prompt.
        if !CGPreflightScreenCaptureAccess() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the Screen Recording permission is not granted",
            ));
        }
        let id = u32::try_from(id).map_err(|_| gone())?;
        let w = raw_one(id).ok_or_else(gone)?;
        let size = pixel_size(
            w.width,
            w.height,
            scale_for(&displays(), w.x, w.y, w.width, w.height),
        );
        let filter = content_filter(id)?;
        let shared = Arc::new(Shared::default());
        let sink = Sink::new(shared.clone());
        let queue = DispatchQueue::new("sr_window.capture", None);
        let stream = unsafe {
            SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &configuration(size.0, size.1, fps),
                Some(ProtocolObject::from_ref(&*sink)),
            )
        };
        unsafe {
            stream.addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*sink),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
        }
        .map_err(|e| sck_error("the capture's output", &e))?;

        let (tx, rx) = mpsc::sync_channel::<Option<io::Error>>(1);
        let started = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.try_send(unsafe { error.as_ref() }.map(|e| sck_error("starting", e)));
        });
        unsafe { stream.startCaptureWithCompletionHandler(Some(&started)) };
        match rx.recv_timeout(ANSWER) {
            Ok(None) => {}
            Ok(Some(e)) => return Err(if raw_one(id).is_none() { gone() } else { e }),
            Err(_) => return Err(timed_out("starting the capture")),
        }
        Ok(Self {
            id,
            fps,
            stream,
            sink,
            _queue: queue,
            shared,
            current: Vec::new(),
            size,
            resized: None,
            looked: Instant::now(),
        })
    }

    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    /// Is the window there, and has it the size the stream has? A new size is given to the
    /// stream at once; the frames follow.
    fn look(&mut self) -> io::Result<()> {
        self.looked = Instant::now();
        let w = raw_one(self.id).ok_or_else(gone)?;
        let size = pixel_size(
            w.width,
            w.height,
            scale_for(&displays(), w.x, w.y, w.width, w.height),
        );
        if size != self.size {
            unsafe {
                self.stream.updateConfiguration_completionHandler(
                    &configuration(size.0, size.1, self.fps),
                    None,
                );
            }
            self.size = size;
            self.resized = Some(self.looked);
        }
        Ok(())
    }

    pub fn frame(&mut self, timeout: Duration) -> io::Result<Frame<'_>> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.looked.elapsed() >= LOOK {
                self.look()?;
            }
            let shared = self.shared.clone();
            let mut state = shared.lock();
            if !state.fresh && state.stopped.is_none() {
                let now = Instant::now();
                if now >= deadline {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                let wait = (deadline - now).min(LOOK);
                state = shared
                    .cond
                    .wait_timeout(state, wait)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            if state.fresh {
                state.fresh = false;
                let size = (state.width, state.height);
                if size != self.size {
                    if self.resized.is_some_and(|at| at.elapsed() < SETTLE) {
                        // A frame from before the stream followed the resize.
                        continue;
                    }
                    // The stream settled on another size than asked: its size is the fact.
                    self.size = size;
                }
                self.resized = None;
                self.current.clone_from(&state.data);
                break;
            }
            if let Some(why) = state.stopped.clone() {
                drop(state);
                return Err(if raw_one(self.id).is_none() {
                    gone()
                } else {
                    io::Error::other(format!("the capture stopped: {why}"))
                });
            }
        }
        Ok(Frame {
            data: &self.current,
            width: self.size.0,
            height: self.size.1,
            stride: self.size.0 * 4,
        })
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        unsafe {
            let _ = self.stream.removeStreamOutput_type_error(
                ProtocolObject::from_ref(&*self.sink),
                SCStreamOutputType::Screen,
            );
            self.stream.stopCaptureWithCompletionHandler(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> Raw {
        Raw {
            id: 7,
            pid: 100,
            layer: 0,
            owner: "TextEdit".into(),
            title: "Untitled".into(),
            x: 10.0,
            y: 40.0,
            width: 600.0,
            height: 400.0,
            alpha: 1.0,
            sharing: 1,
            on_screen: true,
        }
    }

    #[test]
    fn a_normal_window_is_listed() {
        assert!(wanted(&window(), 1, true));
        assert!(wanted(&window(), 1, false));
    }

    #[test]
    fn other_layers_and_own_windows_are_not() {
        for layer in [25, 24, 3, -2147483623, 101] {
            assert!(
                !wanted(&Raw { layer, ..window() }, 1, true),
                "layer {layer}"
            );
        }
        assert!(!wanted(&window(), 100, true), "this process's own window");
        assert!(!wanted(&Raw { pid: 0, ..window() }, 1, true));
        assert!(!wanted(&Raw { id: 0, ..window() }, 1, true));
        assert!(!wanted(
            &Raw {
                owner: String::new(),
                ..window()
            },
            1,
            true
        ));
    }

    #[test]
    fn small_invisible_and_unreadable_windows_are_not() {
        assert!(!wanted(
            &Raw {
                width: 63.0,
                ..window()
            },
            1,
            true
        ));
        assert!(!wanted(
            &Raw {
                height: 1.0,
                ..window()
            },
            1,
            true
        ));
        assert!(wanted(
            &Raw {
                width: 64.0,
                height: 64.0,
                ..window()
            },
            1,
            true
        ));
        assert!(!wanted(
            &Raw {
                alpha: 0.0,
                ..window()
            },
            1,
            true
        ));
        assert!(!wanted(
            &Raw {
                sharing: 0,
                ..window()
            },
            1,
            true
        ));
    }

    #[test]
    fn an_untitled_window_off_screen_is_listed_only_when_titles_cannot_be_read() {
        let hidden = Raw {
            on_screen: false,
            title: String::new(),
            ..window()
        };
        assert!(!wanted(&hidden, 1, true));
        assert!(wanted(&hidden, 1, false));
        // Minimized, or on another space, with its title.
        assert!(wanted(
            &Raw {
                on_screen: false,
                ..window()
            },
            1,
            true
        ));
        // On screen without a title: a main window of an application that names none.
        assert!(wanted(
            &Raw {
                title: String::new(),
                ..window()
            },
            1,
            true
        ));
    }

    #[test]
    fn rows_are_copied_without_their_padding() {
        // 2 pixels a row, 3 rows, 12 bytes from row to row.
        let (width, height, stride) = (2usize, 3usize, 12usize);
        let mut src = vec![0xEEu8; stride * height];
        for y in 0..height {
            for i in 0..width * 4 {
                src[y * stride + i] = (y * 10 + i) as u8;
            }
        }
        let mut dst = vec![1, 2, 3];
        assert_eq!(copy_rows(&src, stride, width * 4, height, &mut dst), 3);
        assert_eq!(dst.len(), width * 4 * height);
        assert_eq!(&dst[..8], &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(&dst[8..16], &[10, 11, 12, 13, 14, 15, 16, 17]);
        assert_eq!(&dst[16..], &[20, 21, 22, 23, 24, 25, 26, 27]);
        assert!(!dst.contains(&0xEE));
    }

    #[test]
    fn the_last_row_need_not_be_padded() {
        let (stride, row, height) = (12usize, 8usize, 2usize);
        let src = vec![5u8; stride * (height - 1) + row];
        let mut dst = Vec::new();
        assert_eq!(copy_rows(&src, stride, row, height, &mut dst), 2);
        assert_eq!(dst, vec![5u8; 16]);
    }

    #[test]
    fn a_short_or_senseless_source_copies_what_is_there() {
        let mut dst = Vec::new();
        assert_eq!(copy_rows(&[0u8; 20], 12, 8, 3, &mut dst), 2);
        assert_eq!(dst.len(), 16);
        assert_eq!(copy_rows(&[0u8; 20], 4, 8, 3, &mut dst), 0);
        assert!(dst.is_empty());
        assert_eq!(copy_rows(&[0u8; 20], 4, 0, 3, &mut dst), 0);
        // No padding at all.
        assert_eq!(copy_rows(&[9u8; 16], 8, 8, 2, &mut dst), 2);
        assert_eq!(dst, vec![9u8; 16]);
    }

    #[test]
    fn a_still_picture_is_told_from_a_changed_one() {
        let (stride, row, height) = (12usize, 8usize, 2usize);
        let mut src = vec![0xEEu8; stride * height];
        src[..row].fill(1);
        src[stride..stride + row].fill(2);
        let mut last = Vec::new();
        assert!(
            !same_rows(&src, stride, row, height, &last),
            "nothing before"
        );
        copy_rows(&src, stride, row, height, &mut last);
        assert!(same_rows(&src, stride, row, height, &last));
        // The padding is not the picture.
        src[row] = 0x11;
        assert!(same_rows(&src, stride, row, height, &last));
        // The last byte of the last row is.
        src[stride + row - 1] = 3;
        assert!(!same_rows(&src, stride, row, height, &last));
        // Another size is another picture.
        assert!(!same_rows(&src, stride, row, 1, &last));
        assert!(!same_rows(
            &src[..stride],
            stride,
            row,
            height,
            &last[..row * height]
        ));
    }

    #[test]
    fn the_scale_is_the_one_of_the_display_the_window_is_mostly_on() {
        let retina = Display {
            x: 0.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
            scale: 2.0,
        };
        let external = Display {
            x: 1512.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
            scale: 1.0,
        };
        let both = [retina, external];
        assert_eq!(scale_for(&both, 100.0, 100.0, 600.0, 400.0), 2.0);
        assert_eq!(scale_for(&both, 1600.0, 100.0, 600.0, 400.0), 1.0);
        // Across the edge: 112 points on the first, 488 on the second.
        assert_eq!(scale_for(&both, 1400.0, 100.0, 600.0, 400.0), 1.0);
        assert_eq!(scale_for(&both, 1000.0, 100.0, 600.0, 400.0), 2.0);
        // On no display (minimized windows keep odd places): the main display.
        assert_eq!(scale_for(&both, -5000.0, 9000.0, 600.0, 400.0), 2.0);
        assert_eq!(scale_for(&[], 0.0, 0.0, 600.0, 400.0), 1.0);
    }

    #[test]
    fn pixels_follow_points_and_scale() {
        assert_eq!(pixel_size(600.0, 400.0, 2.0), (1200, 800));
        assert_eq!(pixel_size(600.5, 400.0, 1.0), (601, 400));
        assert_eq!(pixel_size(0.0, 0.0, 2.0), (1, 1));
    }

    #[test]
    fn an_entry_becomes_a_window_info() {
        let info = to_info(&window(), "com.apple.TextEdit".into(), 2.0, false, true);
        assert_eq!(
            info,
            WindowInfo {
                id: 7,
                pid: 100,
                app: "TextEdit".into(),
                app_id: "com.apple.TextEdit".into(),
                title: "Untitled".into(),
                x: 10,
                y: 40,
                width: 600,
                height: 400,
                scale: 2.0,
                minimized: false,
                focused: true,
            }
        );
    }

    /// The calls that need no permission answer without one and without a run loop.
    #[test]
    fn the_system_answers_from_any_thread() {
        std::thread::spawn(|| {
            let _ = supported();
            let list = list().expect("the window list");
            for w in &list {
                assert!(w.width >= MIN_SIDE as u32 && w.height >= MIN_SIDE as u32);
                assert!(w.scale >= 1.0);
                assert_ne!(w.pid, std::process::id());
            }
            assert!(info(u64::MAX).is_none());
            assert!(info(0xFFFF_FFF0).is_none());
            assert_eq!(
                focus(0xFFFF_FFF0).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            assert_eq!(
                resize(0xFFFF_FFF0, 100, 100).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
            assert!(Capturer::new(0xFFFF_FFF0, 30).is_err());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_capturer_goes_to_another_thread() {
        fn sendable<T: Send>() {}
        sendable::<Capturer>();
    }
}
