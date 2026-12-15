//! Windows: the window list from the window manager, one window's picture from
//! Windows.Graphics.Capture (Windows 10 1903 and later).
//!
//! Units: everything is in physical pixels as long as the process is per-monitor DPI
//! aware. This file never changes the process's DPI awareness; in a process that is not
//! aware, `GetWindowRect` and `SetWindowPos` work in scaled units and the numbers no
//! longer match the picture.
//!
//! Threads: nothing here belongs to a thread. The capture objects are agile and the
//! process's multithreaded apartment is kept alive for the life of the process, so a
//! `Capturer` may be made on one thread and used or dropped on another - by one thread at
//! a time.

mod pure;

use super::{Frame, WindowId, WindowInfo};
use pure::{Rect, Traits};
use std::{
    collections::HashMap,
    ffi::c_void,
    io, mem,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{factory, IInspectable, Interface, BOOL, HSTRING, PCWSTR, PWSTR},
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{CloseHandle, HANDLE, HMODULE, HWND, LPARAM, RECT, WAIT_OBJECT_0},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
                ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
                D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
            },
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice,
            },
            Gdi::{GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST},
        },
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Com::CoIncrementMTAUsage,
            SystemInformation::OSVERSIONINFOW,
            Threading::{
                AttachThreadInput, CreateEventW, GetCurrentProcessId, GetCurrentThreadId,
                OpenProcess, QueryFullProcessImageNameW, SetEvent, WaitForSingleObject,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
                RoInitialize, RO_INIT_MULTITHREADED,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
                KEYEVENTF_KEYUP, VK_MENU,
            },
            WindowsAndMessaging::{
                BringWindowToTop, EnumWindows, FindWindowExW, GetAncestor, GetClassNameW,
                GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect,
                GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
                IsWindowVisible, IsZoomed, SetForegroundWindow, SetWindowPlacement, SetWindowPos,
                ShowWindow, GA_ROOTOWNER, GWL_EXSTYLE, GW_OWNER, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
                SWP_NOZORDER, SW_RESTORE, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WINDOWPLACEMENT,
                WS_EX_TOOLWINDOW,
            },
        },
    },
};

// ---------------------------------------------------------------------------------------
// Small things
// ---------------------------------------------------------------------------------------

fn hwnd_of(id: WindowId) -> HWND {
    HWND(id as usize as *mut c_void)
}

fn id_of(hwnd: HWND) -> WindowId {
    hwnd.0 as usize as WindowId
}

/// A system error as an `io::Error`: a Win32 error keeps its code (and so its kind), any
/// other failure keeps its message.
fn to_io(e: windows::core::Error) -> io::Error {
    let code = e.code().0 as u32;
    if code >> 16 == 0x8007 {
        io::Error::from_raw_os_error((code & 0xFFFF) as i32)
    } else {
        io::Error::other(format!("{} ({code:#010x})", e.message().trim()))
    }
}

fn gone() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "the window is gone")
}

fn is_window(hwnd: HWND) -> bool {
    !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn rect_of(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// Makes WinRT usable from this thread, whatever thread it is: the process's multithreaded
/// apartment is entered once and never left, so every thread without an apartment of its
/// own is in it and the capture objects outlive the thread that made them. A thread that
/// already has a single-threaded apartment keeps it; the objects used here are agile and
/// work from there too.
fn init_winrt() {
    static PROCESS_WIDE: OnceLock<bool> = OnceLock::new();
    // The cookie is never given back: the apartment stays for the life of the process.
    let process_wide = *PROCESS_WIDE.get_or_init(|| unsafe { CoIncrementMTAUsage() }.is_ok());
    if !process_wide {
        // "Already initialised" and "initialised as another kind of apartment" are both
        // fine, and a real failure shows in the first WinRT call.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    }
}

// ---------------------------------------------------------------------------------------
// supported
// ---------------------------------------------------------------------------------------

pub fn supported() -> bool {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // RtlGetVersion tells the real version whatever the executable's manifest says.
    if unsafe { RtlGetVersion(&mut version) }.is_err() {
        return false;
    }
    if !pure::build_captures_windows(version.dwMajorVersion, version.dwBuildNumber) {
        return false;
    }
    init_winrt();
    // An error here is a system without the capture classes at all.
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

// ---------------------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------------------

unsafe extern "system" fn collect_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the `&mut Vec<HWND>` that `top_level_windows` passes and that
    // lives until `EnumWindows` returns; the callback runs on the calling thread.
    let windows = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    windows.push(hwnd);
    true.into()
}

/// Every top-level window, front to back.
fn top_level_windows() -> io::Result<Vec<HWND>> {
    let mut windows: Vec<HWND> = Vec::with_capacity(256);
    unsafe {
        EnumWindows(
            Some(collect_window),
            LPARAM(&mut windows as *mut Vec<HWND> as isize),
        )
    }
    .map_err(to_io)?;
    Ok(windows)
}

fn window_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    // One more for the terminator; the text may have changed since, so trust the count
    // the copy returns.
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    let copied = (copied.max(0) as usize).min(buf.len());
    String::from_utf16_lossy(&buf[..copied])
}

fn class_name(hwnd: HWND) -> String {
    // A class name is at most 256 characters.
    let mut buf = [0u16; 257];
    let copied = unsafe { GetClassNameW(hwnd, &mut buf) };
    let copied = (copied.max(0) as usize).min(buf.len());
    String::from_utf16_lossy(&buf[..copied])
}

fn window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (thread != 0).then_some(pid)
}

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    Some(rect_of(rect))
}

/// The visible frame of a window: its rectangle without the invisible resize borders.
/// Always in physical pixels.
fn frame_rect(hwnd: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            mem::size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    let rect = rect_of(rect);
    (rect.width() > 0 && rect.height() > 0).then_some(rect)
}

/// Where a minimized window comes back to. The placement is in workspace coordinates
/// (the screen without the task bar) unless the window is a tool window; it is moved to
/// screen coordinates by the work area's offset on its monitor. It is the window's
/// rectangle, invisible borders included: the visible frame of a minimized window is not
/// known.
fn restored_rect(hwnd: HWND, ex_style: u32) -> Option<Rect> {
    let mut placement = WINDOWPLACEMENT {
        length: mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
    let mut rect = placement.rcNormalPosition;
    if ex_style & WS_EX_TOOLWINDOW.0 == 0 {
        let mut monitor = MONITORINFO {
            cbSize: mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let found = unsafe {
            let handle = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(handle, &mut monitor)
        };
        if found.as_bool() {
            let dx = monitor.rcWork.left - monitor.rcMonitor.left;
            let dy = monitor.rcWork.top - monitor.rcMonitor.top;
            rect.left += dx;
            rect.right += dx;
            rect.top += dy;
            rect.bottom += dy;
        }
    }
    Some(rect_of(rect))
}

fn cloaked(hwnd: HWND) -> u32 {
    let mut value = 0u32;
    let read = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut value as *mut u32 as *mut c_void,
            mem::size_of::<u32>() as u32,
        )
    };
    if read.is_ok() {
        value
    } else {
        0
    }
}

/// The process of the UWP application a frame window hosts: the owner of its core window,
/// which is a child of the frame while the application is shown and a top-level window of
/// the same title while it is minimized or on another desktop.
fn hosted_app_pid(frame: HWND, title: &str, frame_pid: u32) -> Option<u32> {
    let class = HSTRING::from(pure::CLASS_CORE_WINDOW);
    let child = unsafe { FindWindowExW(Some(frame), None, &class, PCWSTR::null()) }.ok();
    let core = child.or_else(|| {
        if title.is_empty() {
            return None;
        }
        let title = HSTRING::from(title);
        unsafe { FindWindowExW(None, None, &class, &title) }.ok()
    })?;
    window_pid(core).filter(|pid| *pid != 0 && *pid != frame_pid)
}

/// The full path of a process's executable, empty when the system does not tell (a
/// process of another user or a protected one).
fn process_path(pid: u32) -> String {
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return String::new();
    };
    let mut path = String::new();
    // An ordinary path first, then the longest a path can be.
    for capacity in [520usize, 32768] {
        let mut buf = vec![0u16; capacity];
        let mut len = capacity as u32;
        // SAFETY: `buf` has `len` characters; on success `len` is the count written,
        // without the terminator.
        let read = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        if read.is_ok() {
            path = String::from_utf16_lossy(&buf[..(len as usize).min(capacity)]);
            break;
        }
    }
    let _ = unsafe { CloseHandle(process) };
    path
}

/// The `FileDescription` of an executable's version resource ("Notepad", "Google
/// Chrome"), which is the name the task manager and the task bar show.
fn file_description(path: &str) -> Option<String> {
    let file = HSTRING::from(path);
    let size = unsafe { GetFileVersionInfoSizeW(&file, None) };
    if size == 0 {
        return None;
    }
    // In 16-bit units so that the strings inside are aligned.
    let mut data = vec![0u16; (size as usize).div_ceil(2)];
    let bytes = data.len() * 2;
    unsafe { GetFileVersionInfoW(&file, None, bytes as u32, data.as_mut_ptr().cast()) }.ok()?;

    // A value's place inside `data`, as a range of 16-bit units, checked to lie in it.
    let query = |key: &HSTRING| -> Option<(usize, u32)> {
        let mut value: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let found = unsafe { VerQueryValueW(data.as_ptr().cast(), key, &mut value, &mut len) };
        if !found.as_bool() || value.is_null() || len == 0 {
            return None;
        }
        let offset = (value as usize).checked_sub(data.as_ptr() as usize)?;
        (offset % 2 == 0 && offset < bytes).then_some((offset / 2, len))
    };

    // The languages the resource has (pairs of language and code page; the length is in
    // bytes), then the usual ones.
    let mut languages: Vec<(u16, u16)> = Vec::new();
    if let Some((start, len)) = query(&HSTRING::from("\\VarFileInfo\\Translation")) {
        let words = (len as usize / 2).min(data.len() - start);
        for pair in 0..words / 2 {
            languages.push((data[start + pair * 2], data[start + pair * 2 + 1]));
        }
    }
    languages.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)]);

    for (language, code_page) in languages {
        let key = HSTRING::from(format!(
            "\\StringFileInfo\\{language:04x}{code_page:04x}\\FileDescription"
        ));
        // A string's length is in characters, terminator included.
        if let Some((start, len)) = query(&key) {
            let chars = (len as usize).min(data.len() - start);
            let text = &data[start..start + chars];
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            let text = String::from_utf16_lossy(&text[..end]);
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

/// The application's name for an executable: its description, else its file name. Reading
/// a version resource opens the file, so the answers are remembered.
fn app_name(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    static NAMES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let names = NAMES.get_or_init(Default::default);
    if let Some(name) = lock(names).get(path) {
        return name.clone();
    }
    let name = file_description(path).unwrap_or_else(|| pure::exe_stem(path).to_string());
    let mut names = lock(names);
    if names.len() >= 1024 {
        names.clear();
    }
    names.insert(path.to_string(), name.clone());
    name
}

/// What is read from a window before deciding whether it is listed.
struct Seen {
    hwnd: HWND,
    pid: u32,
    /// The hosted UWP application's process, for a frame window.
    app_pid: Option<u32>,
    title: String,
    class: String,
    ex_style: u32,
    owned: bool,
    visible: bool,
    minimized: bool,
    cloaked: u32,
    bounds: Rect,
}

impl Seen {
    /// `skip_pid`: a process whose windows are not looked at any further. Reading the
    /// title of a window of this very process asks that window's thread for it, and that
    /// thread may be the one waiting for the list.
    fn read(hwnd: HWND, skip_pid: Option<u32>) -> Option<Self> {
        let pid = window_pid(hwnd)?;
        if skip_pid == Some(pid) {
            return None;
        }
        let title = window_text(hwnd);
        let class = class_name(hwnd);
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        let minimized = unsafe { IsIconic(hwnd) }.as_bool();
        let bounds = if minimized {
            restored_rect(hwnd, ex_style).or_else(|| window_rect(hwnd))
        } else {
            frame_rect(hwnd).or_else(|| window_rect(hwnd))
        }
        .unwrap_or_default();
        let app_pid = if class == pure::CLASS_APPLICATION_FRAME {
            hosted_app_pid(hwnd, &title, pid)
        } else {
            None
        };
        Some(Self {
            hwnd,
            pid,
            app_pid,
            ex_style,
            owned: unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok(),
            visible: unsafe { IsWindowVisible(hwnd) }.as_bool(),
            minimized,
            cloaked: cloaked(hwnd),
            bounds,
            title,
            class,
        })
    }

    fn listed(&self, own_pid: u32) -> bool {
        pure::keep_window(&Traits {
            visible: self.visible,
            cloaked: self.cloaked,
            ex_style: self.ex_style,
            owned: self.owned,
            title: &self.title,
            class: &self.class,
            own_process: self.pid == own_pid,
            hosts_app: self.app_pid.is_some(),
            width: self.bounds.width(),
            height: self.bounds.height(),
        })
    }

    fn into_info(self, foreground: HWND) -> WindowInfo {
        let pid = self.app_pid.unwrap_or(self.pid);
        let app_id = process_path(pid);
        WindowInfo {
            id: id_of(self.hwnd),
            pid,
            app: app_name(&app_id),
            app_id,
            title: self.title,
            x: self.bounds.left,
            y: self.bounds.top,
            width: self.bounds.width().max(0) as u32,
            height: self.bounds.height().max(0) as u32,
            scale: 1.0,
            minimized: self.minimized,
            focused: self.hwnd == foreground,
        }
    }
}

pub fn list() -> io::Result<Vec<WindowInfo>> {
    let own_pid = unsafe { GetCurrentProcessId() };
    let foreground = unsafe { GetForegroundWindow() };
    Ok(top_level_windows()?
        .into_iter()
        .filter_map(|hwnd| Seen::read(hwnd, Some(own_pid)))
        .filter(|seen| seen.listed(own_pid))
        .map(|seen| seen.into_info(foreground))
        .collect())
}

/// Any window that exists, listed or not: the caller names it, the list rule is for
/// choosing.
pub fn info(id: WindowId) -> Option<WindowInfo> {
    let hwnd = hwnd_of(id);
    if !is_window(hwnd) {
        return None;
    }
    let foreground = unsafe { GetForegroundWindow() };
    Seen::read(hwnd, None).map(|seen| seen.into_info(foreground))
}

// ---------------------------------------------------------------------------------------
// focus, resize
// ---------------------------------------------------------------------------------------

/// Whether the window, or a dialog it owns, has the keyboard.
fn in_front(hwnd: HWND) -> bool {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() {
        return false;
    }
    foreground == hwnd || unsafe { GetAncestor(foreground, GA_ROOTOWNER) } == hwnd
}

fn alt_key(flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MENU,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

pub fn focus(id: WindowId) -> io::Result<()> {
    let hwnd = hwnd_of(id);
    if !is_window(hwnd) {
        return Err(gone());
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        // Windows lets a process take the foreground only in some cases (it has it, it
        // received the last input, ...). The plain request first.
        let _ = SetForegroundWindow(hwnd);
        if !in_front(hwnd) {
            // Sharing the input state of the thread that has the foreground gives this
            // thread its right to hand the foreground on.
            let this_thread = GetCurrentThreadId();
            let foreground = GetForegroundWindow();
            let front_thread = if foreground.is_invalid() {
                0
            } else {
                GetWindowThreadProcessId(foreground, None)
            };
            if front_thread != 0
                && front_thread != this_thread
                && AttachThreadInput(this_thread, front_thread, true).as_bool()
            {
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                let _ = AttachThreadInput(this_thread, front_thread, false);
            }
        }
        if !in_front(hwnd) {
            // A key press makes this process the one that received the last input. ALT
            // alone types nothing; pressed and released it may show the menu bar of the
            // window that had the keyboard, which is why this comes last.
            let keys = [alt_key(KEYBD_EVENT_FLAGS(0)), alt_key(KEYEVENTF_KEYUP)];
            SendInput(&keys, mem::size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(hwnd);
        }
        let _ = BringWindowToTop(hwnd);
    }

    // The change is told to the window's own thread; give it a moment.
    let until = Instant::now() + Duration::from_millis(300);
    loop {
        if in_front(hwnd) {
            return Ok(());
        }
        if !is_window(hwnd) {
            return Err(gone());
        }
        if Instant::now() >= until {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the system did not let the window take the foreground",
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

pub fn move_to(id: WindowId, x: i32, y: i32) -> io::Result<()> {
    let hwnd = hwnd_of(id);
    if !is_window(hwnd) {
        return Err(gone());
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            // A minimized window stays minimized: the place it comes back to is changed.
            let mut placement = WINDOWPLACEMENT {
                length: mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(hwnd, &mut placement).map_err(to_io)?;
            let normal = rect_of(placement.rcNormalPosition);
            placement.rcNormalPosition.left = x;
            placement.rcNormalPosition.top = y;
            placement.rcNormalPosition.right = x.saturating_add(normal.width());
            placement.rcNormalPosition.bottom = y.saturating_add(normal.height());
            placement.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            return SetWindowPlacement(hwnd, &placement).map_err(to_io);
        }
        if IsZoomed(hwnd).as_bool() {
            // A maximized window has no place of its own; back to its normal state, without
            // taking the keyboard.
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let window = window_rect(hwnd).ok_or_else(gone)?;
        // `x`, `y` name the visible frame's corner; the window's own rectangle begins before
        // it by the invisible resize border.
        let (dx, dy) = match frame_rect(hwnd) {
            Some(frame) => (frame.left - window.left, frame.top - window.top),
            None => (0, 0),
        };
        SetWindowPos(
            hwnd,
            None,
            x.saturating_sub(dx),
            y.saturating_sub(dy),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .map_err(to_io)
    }
}

pub fn resize(id: WindowId, width: u32, height: u32) -> io::Result<()> {
    let hwnd = hwnd_of(id);
    if !is_window(hwnd) {
        return Err(gone());
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            // A minimized window stays minimized: the size it comes back to is changed.
            // Its invisible borders are not known while it is minimized, so the visible
            // frame comes out smaller by them (14 pixels wide and 7 high on Windows 10
            // and 11).
            let mut placement = WINDOWPLACEMENT {
                length: mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            GetWindowPlacement(hwnd, &mut placement).map_err(to_io)?;
            let normal = rect_of(placement.rcNormalPosition);
            let (w, h) = pure::outer_size(width, height, normal, None);
            placement.rcNormalPosition.right = normal.left.saturating_add(w);
            placement.rcNormalPosition.bottom = normal.top.saturating_add(h);
            placement.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            return SetWindowPlacement(hwnd, &placement).map_err(to_io);
        }
        if IsZoomed(hwnd).as_bool() {
            // A maximized window has no size of its own; back to its normal state, without
            // taking the keyboard.
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let window = window_rect(hwnd).ok_or_else(gone)?;
        let (w, h) = pure::outer_size(width, height, window, frame_rect(hwnd));
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .map_err(to_io)
    }
}

// ---------------------------------------------------------------------------------------
// Capture
// ---------------------------------------------------------------------------------------

const PIXEL_FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

/// Frames the pool owns. At most three are out at once: the one being copied, the newest
/// one waiting, and the one that is about to replace it. With fewer, a frame that arrives
/// while one is copied has no buffer and is lost - and if the window then stays still,
/// the picture handed out would stay behind the window.
const POOL_FRAMES: i32 = 3;

/// How long `frame` sleeps at most before looking again whether the window still exists.
const ALIVE_CHECK: Duration = Duration::from_millis(250);

/// An auto-reset event.
struct Event(HANDLE);

// SAFETY: an event handle may be signalled, waited on and closed from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new() -> io::Result<Self> {
        unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map(Self)
            .map_err(to_io)
    }

    fn set(&self) {
        let _ = unsafe { SetEvent(self.0) };
    }

    /// True when the event was signalled within `timeout`.
    fn wait(&self, timeout: Duration) -> bool {
        // Rounded up, so that a wait shorter than a millisecond is not a busy loop, and
        // below INFINITE.
        let ms = timeout
            .as_nanos()
            .div_ceil(1_000_000)
            .min(u32::MAX as u128 - 1) as u32;
        unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// What the capture's callbacks, which run on the system's threads, share with `frame`.
struct Shared {
    /// Signalled when `newest` got a frame or the window closed.
    wake: Event,
    closed: AtomicBool,
    /// The newest frame not yet handed out. The callback takes every frame out of the
    /// pool at once, so the pool never fills up with old ones.
    newest: Mutex<Option<Direct3D11CaptureFrame>>,
}

impl Shared {
    fn put(&self, frame: Direct3D11CaptureFrame) {
        let old = lock(&self.newest).replace(frame);
        if let Some(old) = old {
            let _ = old.Close();
        }
        self.wake.set();
    }

    fn take(&self) -> Option<Direct3D11CaptureFrame> {
        lock(&self.newest).take()
    }
}

pub struct Capturer {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: Option<GraphicsCaptureSession>,
    arrived_token: i64,
    closed_token: i64,
    shared: Arc<Shared>,
    /// The size of the pool's frames; the window's content may have another by now.
    pool_size: SizeInt32,
    /// The CPU-readable texture frames are copied to, and its size.
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    /// The last frame, rows of `size.0 * 4` bytes.
    buf: Vec<u8>,
    size: (usize, usize),
    interval: Duration,
    last: Option<Instant>,
}

// SAFETY: the Direct3D 11 interfaces and the capture classes are free-threaded or agile
// (the `windows` crate marks them `Send` itself); `IDirect3DDevice` is the agile WinRT
// wrapper of the DXGI device; `HWND` is a number. The immediate context is used only by
// the thread that calls `frame`, and the device is switched to multithread protection
// because the capture uses it from its own threads.
unsafe impl Send for Capturer {}

fn create_device(
    driver: D3D_DRIVER_TYPE,
) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    match (device, context) {
        (Some(device), Some(context)) => Ok((device, context)),
        _ => Err(windows::core::Error::empty()),
    }
}

impl Capturer {
    pub fn new(id: WindowId, fps: u32) -> io::Result<Self> {
        if !supported() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this Windows does not capture single windows (Windows 10 1903 or later)",
            ));
        }
        let hwnd = hwnd_of(id);
        if !is_window(hwnd) {
            return Err(gone());
        }

        // The graphics card, or the software device on a machine without a usable one.
        let (device, context) = create_device(D3D_DRIVER_TYPE_HARDWARE)
            .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP))
            .map_err(to_io)?;
        if let Ok(multithread) = device.cast::<ID3D11Multithread>() {
            let _ = unsafe { multithread.SetMultithreadProtected(true) };
        }
        let dxgi_device: IDXGIDevice = device.cast().map_err(to_io)?;
        let winrt_device: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device) }
                .and_then(|inspectable| inspectable.cast())
                .map_err(to_io)?;

        let interop: IGraphicsCaptureItemInterop =
            factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(to_io)?;
        let item: GraphicsCaptureItem = match unsafe { interop.CreateForWindow(hwnd) } {
            Ok(item) => item,
            Err(_) if !is_window(hwnd) => return Err(gone()),
            Err(e) => return Err(to_io(e)),
        };
        let mut pool_size = item.Size().map_err(to_io)?;
        pool_size.Width = pool_size.Width.max(1);
        pool_size.Height = pool_size.Height.max(1);

        let shared = Arc::new(Shared {
            wake: Event::new()?,
            closed: AtomicBool::new(false),
            newest: Mutex::new(None),
        });

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            PIXEL_FORMAT,
            POOL_FRAMES,
            pool_size,
        )
        .map_err(to_io)?;

        // The handlers hold only `shared`, never the pool or the item: no cycle keeps
        // the capture alive after the `Capturer` is dropped.
        let on_frame = {
            let shared = shared.clone();
            TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pool, _| {
                if let Some(pool) = pool.as_ref() {
                    // Every frame that waits, the last one kept. No frame is an error
                    // with an empty code here, and ends the loop like any other.
                    let mut newest: Option<Direct3D11CaptureFrame> = None;
                    while let Ok(frame) = pool.TryGetNextFrame() {
                        if let Some(older) = newest.replace(frame) {
                            let _ = older.Close();
                        }
                    }
                    if let Some(frame) = newest {
                        shared.put(frame);
                    }
                }
                Ok(())
            })
        };
        let arrived_token = match pool.FrameArrived(&on_frame) {
            Ok(token) => token,
            Err(e) => {
                let _ = pool.Close();
                return Err(to_io(e));
            }
        };

        let on_closed = {
            let shared = shared.clone();
            TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                shared.closed.store(true, Ordering::SeqCst);
                shared.wake.set();
                Ok(())
            })
        };
        let closed_token = match item.Closed(&on_closed) {
            Ok(token) => token,
            Err(e) => {
                let _ = pool.RemoveFrameArrived(arrived_token);
                let _ = pool.Close();
                return Err(to_io(e));
            }
        };

        // From here on dropping `capturer` undoes everything.
        let mut capturer = Self {
            hwnd,
            device,
            context,
            winrt_device,
            item,
            pool,
            session: None,
            arrived_token,
            closed_token,
            shared,
            pool_size,
            staging: None,
            buf: Vec::new(),
            size: (pool_size.Width as usize, pool_size.Height as usize),
            interval: pure::frame_interval(fps),
            last: None,
        };

        let session = capturer
            .pool
            .CreateCaptureSession(&capturer.item)
            .map_err(to_io)?;
        // The pointer is not part of a window's picture (Windows 10 2004 and later; before
        // that the property does not exist and the pointer is drawn).
        let _ = session.SetIsCursorCaptureEnabled(false);
        // No yellow border around the captured window, where the system lets a program
        // say so (Windows 11).
        let _ = session.SetIsBorderRequired(false);
        capturer.session = Some(session.clone());
        session.StartCapture().map_err(to_io)?;
        Ok(capturer)
    }

    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    fn check_alive(&self) -> io::Result<()> {
        if self.shared.closed.load(Ordering::SeqCst) || !is_window(self.hwnd) {
            Err(gone())
        } else {
            Ok(())
        }
    }

    pub fn frame(&mut self, timeout: Duration) -> io::Result<Frame<'_>> {
        let start = Instant::now();
        // `None`: a timeout too long to have an end.
        let deadline = start.checked_add(timeout);
        let time_left = |now: Instant| match deadline {
            Some(deadline) => deadline.saturating_duration_since(now),
            None => Duration::MAX,
        };

        // Not faster than the caller asked for: frames that arrive before the next one is
        // due replace each other in `shared`, and the newest is taken when it is.
        if let Some(due) = self.last.and_then(|last| last.checked_add(self.interval)) {
            let wait = due.saturating_duration_since(start);
            if wait > time_left(start) {
                thread::sleep(time_left(start));
                self.check_alive()?;
                return Err(io::ErrorKind::WouldBlock.into());
            }
            thread::sleep(wait);
        }

        loop {
            self.check_alive()?;
            if let Some(frame) = self.shared.take() {
                if self.read(frame)? {
                    self.last = Some(Instant::now());
                    return Ok(Frame {
                        data: &self.buf,
                        width: self.size.0,
                        height: self.size.1,
                        stride: self.size.0 * 4,
                    });
                }
                continue;
            }
            let left = time_left(Instant::now());
            if left.is_zero() {
                // Nothing changed - or the window is minimized, which sends no frames.
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.shared.wake.wait(left.min(ALIVE_CHECK));
        }
    }

    /// Copies a frame into `buf` and gives it back to the pool. False when the frame had
    /// no picture.
    fn read(&mut self, frame: Direct3D11CaptureFrame) -> io::Result<bool> {
        let copied = self.copy(&frame);
        // Back to the pool before the pool is touched, whatever happened.
        let _ = frame.Close();
        let (content, has_picture) = copied?;

        // The window was resized: frames of the new size from now on. This frame was
        // still of the old size and has been handed out cut to what both sizes share.
        if content != self.pool_size && content.Width > 0 && content.Height > 0 {
            self.pool
                .Recreate(&self.winrt_device, PIXEL_FORMAT, POOL_FRAMES, content)
                .map_err(to_io)?;
            self.pool_size = content;
        }
        Ok(has_picture)
    }

    fn copy(&mut self, frame: &Direct3D11CaptureFrame) -> io::Result<(SizeInt32, bool)> {
        let content = frame.ContentSize().map_err(to_io)?;
        let surface = frame.Surface().map_err(to_io)?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(to_io)?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(to_io)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };

        // The picture is the top left `content` of the texture, which may be larger
        // (the window shrank) or smaller (it grew) than the content.
        let width = (content.Width.max(0) as u32).min(desc.Width);
        let height = (content.Height.max(0) as u32).min(desc.Height);
        if width == 0 || height == 0 {
            return Ok((content, false));
        }
        let staging = self.staging(width, height)?;
        let (w, h) = (width as usize, height as usize);

        unsafe {
            let region = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: width,
                bottom: height,
                back: 1,
            };
            self.context
                .CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&region));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // Waits for the copy to be done.
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(to_io)?;
            // Mapped from here; nothing below returns before `Unmap`.
            let pitch = mapped.RowPitch as usize;
            let copied = if mapped.pData.is_null() || pitch < w * 4 {
                false
            } else {
                // SAFETY: a mapped `width` x `height` BGRA texture is `height` rows
                // `RowPitch` bytes apart, each at least `width * 4` bytes long; the last
                // row is not read past its last pixel.
                let rows =
                    std::slice::from_raw_parts(mapped.pData as *const u8, pitch * (h - 1) + w * 4);
                pure::copy_rows(rows, pitch, w, h, &mut self.buf)
            };
            self.context.Unmap(&staging, 0);
            if !copied {
                return Err(io::Error::other("the frame's texture could not be read"));
            }
        }
        self.size = (w, h);
        Ok((content, true))
    }

    /// The texture the processor can read, of exactly the size copied.
    fn staging(&mut self, width: u32, height: u32) -> io::Result<ID3D11Texture2D> {
        if let Some((texture, w, h)) = &self.staging {
            if (*w, *h) == (width, height) {
                return Ok(texture.clone());
            }
        }
        self.staging = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }.map_err(to_io)?;
        let texture =
            texture.ok_or_else(|| io::Error::other("no texture to read the frame from"))?;
        self.staging = Some((texture.clone(), width, height));
        Ok(texture)
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        // Stop the frames, take the handlers off, then give everything back. A handler
        // that is running right now holds its own reference to `shared` and finishes on
        // it; a frame it puts there after this is closed when `shared` goes.
        if let Some(session) = self.session.take() {
            let _ = session.Close();
        }
        let _ = self.pool.RemoveFrameArrived(self.arrived_token);
        let _ = self.item.RemoveClosed(self.closed_token);
        if let Some(frame) = self.shared.take() {
            let _ = frame.Close();
        }
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_capturer_moves_between_threads() {
        fn is_send<T: Send>() {}
        is_send::<Capturer>();
        is_send::<Arc<Shared>>();
    }

    #[test]
    fn window_numbers_keep_the_handle() {
        for id in [0u64, 1, 0x000A_0B0C, 0xFFFF_FFFF] {
            assert_eq!(id_of(hwnd_of(id)), id);
        }
    }

    #[test]
    fn win32_errors_keep_their_kind() {
        // E_ACCESSDENIED as a Win32 error in an HRESULT, and an HRESULT that is none.
        let denied = to_io(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x8007_0005_u32 as i32,
        )));
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        let other = to_io(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x8000_4005_u32 as i32,
        )));
        assert_eq!(other.kind(), io::ErrorKind::Other);
    }
}
