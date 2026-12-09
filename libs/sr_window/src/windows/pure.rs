//! The parts of the Windows code that touch no system call, so they are tested on any
//! machine (`tests/windows_pure.rs` includes this file on every platform).

use std::time::Duration;

// Extended window styles (winuser.h).
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

// Why the window manager hides a window that is otherwise visible (dwmapi.h).
pub const DWM_CLOAKED_APP: u32 = 1;
/// On another virtual desktop, or a suspended UWP application's frame. Not looked at by
/// the rule: a window cloaked for this reason alone is kept.
#[allow(dead_code)]
pub const DWM_CLOAKED_SHELL: u32 = 2;
pub const DWM_CLOAKED_INHERITED: u32 = 4;

/// The smallest side a window must have to be listed.
pub const MIN_SIDE: i32 = 8;

/// The frame window that hosts a UWP application's window.
pub const CLASS_APPLICATION_FRAME: &str = "ApplicationFrameWindow";
/// A UWP application's own window, a child of its frame while the application is shown.
pub const CLASS_CORE_WINDOW: &str = "Windows.UI.Core.CoreWindow";

/// Window classes of the shell itself and of its surfaces, never an application's window.
const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "Shell_InputSwitchTopLevelWindow",
    "TaskListThumbnailWnd",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "ApplicationManager_ImmersiveShellWindow",
    "ApplicationManager_DesktopShellWindow",
    "EdgeUiInputTopWndClass",
    "EdgeUiInputWndClass",
    "Windows.Internal.Shell.TabProxyWindow",
    "DV2ControlHost",
    "Dwm",
    "IME",
    "MSCTFIME UI",
    // A top-level core window is the start menu, search, the lock screen, or a UWP
    // application's window while its frame does not show it; the frame is the one listed.
    CLASS_CORE_WINDOW,
];

/// What the list rule looks at, read from one top-level window.
#[derive(Debug, Clone, PartialEq)]
pub struct Traits<'a> {
    /// `IsWindowVisible`. A minimized window is still visible in this sense.
    pub visible: bool,
    /// `DWMWA_CLOAKED`, 0 when the window is not cloaked.
    pub cloaked: u32,
    /// `GWL_EXSTYLE`.
    pub ex_style: u32,
    /// The window has an owner window (`GW_OWNER`).
    pub owned: bool,
    pub title: &'a str,
    pub class: &'a str,
    /// The window belongs to this process.
    pub own_process: bool,
    /// For an `ApplicationFrameWindow`: the hosted application's window was found.
    pub hosts_app: bool,
    pub width: i32,
    pub height: i32,
}

/// The list rule: whether a person would pick this window.
///
/// Kept: a visible (shown or minimized) top-level window with a title, of another process,
/// at least `MIN_SIDE` on each side, that the task bar would show - no tool window and no
/// owned or never-activated window unless it asks for a task bar button
/// (`WS_EX_APPWINDOW`) - and that is no surface of the shell.
///
/// Cloaking: a window cloaked by its application (`DWM_CLOAKED_APP`) or through its owner
/// (`DWM_CLOAKED_INHERITED`) is not on any desktop and is dropped. A window cloaked only by
/// the shell (`DWM_CLOAKED_SHELL`) is on another virtual desktop and is kept - except a UWP
/// frame without its application's window, which is the empty frame the shell keeps for a
/// suspended application.
pub fn keep_window(t: &Traits) -> bool {
    if t.own_process || !t.visible || t.title.trim().is_empty() {
        return false;
    }
    if t.width < MIN_SIDE || t.height < MIN_SIDE {
        return false;
    }
    if SHELL_CLASSES.contains(&t.class) {
        return false;
    }
    let app_window = t.ex_style & WS_EX_APPWINDOW != 0;
    if !app_window && (t.owned || t.ex_style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0) {
        return false;
    }
    if t.cloaked & (DWM_CLOAKED_APP | DWM_CLOAKED_INHERITED) != 0 {
        return false;
    }
    if t.class == CLASS_APPLICATION_FRAME && !t.hosts_app {
        return false;
    }
    true
}

/// A rectangle as Windows gives it: right and bottom are outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(&self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }
}

/// The widest invisible border Windows puts beside a window's visible frame. A larger
/// difference between the two rectangles means they are not in the same units (a process
/// that is not DPI aware) and is not trusted.
const MAX_BORDER: i32 = 64;

/// The window-rectangle size that gives a visible frame of `want_w` x `want_h`: a window's
/// rectangle (`GetWindowRect`) is larger than what is seen (`DWMWA_EXTENDED_FRAME_BOUNDS`)
/// by the invisible resize borders. Without a trustworthy `frame` the wanted size is used
/// as it is.
pub fn outer_size(want_w: u32, want_h: u32, window: Rect, frame: Option<Rect>) -> (i32, i32) {
    let (mut extra_w, mut extra_h) = (0, 0);
    if let Some(frame) = frame {
        let sides = [
            frame.left.saturating_sub(window.left),
            frame.top.saturating_sub(window.top),
            window.right.saturating_sub(frame.right),
            window.bottom.saturating_sub(frame.bottom),
        ];
        if sides.iter().all(|s| (0..=MAX_BORDER).contains(s)) {
            extra_w = sides[0] + sides[2];
            extra_h = sides[1] + sides[3];
        }
    }
    let clamp = |want: u32, extra: i32| -> i32 {
        i32::try_from(want)
            .unwrap_or(i32::MAX)
            .max(1)
            .saturating_add(extra)
    };
    (clamp(want_w, extra_w), clamp(want_h, extra_h))
}

/// Copies `height` rows of `width` BGRA pixels out of a mapped texture, whose rows are
/// `src_pitch` bytes apart (at least `width * 4`), into `dst` as rows of exactly
/// `width * 4` bytes. False, with `dst` empty, when `src` is too short for that.
pub fn copy_rows(
    src: &[u8],
    src_pitch: usize,
    width: usize,
    height: usize,
    dst: &mut Vec<u8>,
) -> bool {
    dst.clear();
    let Some(row) = width.checked_mul(4) else {
        return false;
    };
    if width == 0 || height == 0 || src_pitch < row {
        return false;
    }
    // The last row may end at its last pixel: the padding after it need not be there.
    let Some(needed) = src_pitch
        .checked_mul(height - 1)
        .and_then(|n| n.checked_add(row))
    else {
        return false;
    };
    if src.len() < needed {
        return false;
    }
    if src_pitch == row {
        dst.extend_from_slice(&src[..needed]);
    } else {
        dst.reserve(row * height);
        for y in 0..height {
            let start = y * src_pitch;
            dst.extend_from_slice(&src[start..start + row]);
        }
    }
    true
}

/// The least time between two frames handed out at `fps` frames a second (0 = no limit).
pub fn frame_interval(fps: u32) -> Duration {
    if fps == 0 {
        Duration::ZERO
    } else {
        Duration::from_nanos(1_000_000_000 / u64::from(fps))
    }
}

/// An executable's name as an application name: the file name without directory and
/// without `.exe`.
pub fn exe_stem(path: &str) -> &str {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".exe") && name.len() > 4 {
        &name[..name.len() - 4]
    } else {
        name
    }
}

/// Whether Windows.Graphics.Capture captures windows on this build of Windows: from
/// Windows 10 1903 (build 18362), where a window is turned into a capture item without the
/// system's picker.
pub fn build_captures_windows(major: u32, build: u32) -> bool {
    major > 10 || (major == 10 && build >= 18362)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notepad() -> Traits<'static> {
        Traits {
            visible: true,
            cloaked: 0,
            ex_style: 0x0000_0100, // WS_EX_WINDOWEDGE
            owned: false,
            title: "Untitled - Notepad",
            class: "Notepad",
            own_process: false,
            hosts_app: false,
            width: 800,
            height: 600,
        }
    }

    #[test]
    fn an_ordinary_window_is_listed() {
        assert!(keep_window(&notepad()));
    }

    #[test]
    fn hidden_untitled_own_and_tiny_windows_are_not() {
        assert!(!keep_window(&Traits {
            visible: false,
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            title: "",
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            title: "  ",
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            own_process: true,
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            width: 1,
            height: 1,
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            height: MIN_SIDE - 1,
            ..notepad()
        }));
        assert!(keep_window(&Traits {
            width: MIN_SIDE,
            height: MIN_SIDE,
            ..notepad()
        }));
    }

    #[test]
    fn tool_owned_and_never_activated_windows_need_the_task_bar_style() {
        for (ex_style, owned) in [
            (WS_EX_TOOLWINDOW, false),
            (WS_EX_NOACTIVATE, false),
            (0, true),
            (WS_EX_TOOLWINDOW, true),
        ] {
            assert!(!keep_window(&Traits {
                ex_style,
                owned,
                ..notepad()
            }));
            assert!(keep_window(&Traits {
                ex_style: ex_style | WS_EX_APPWINDOW,
                owned,
                ..notepad()
            }));
        }
    }

    #[test]
    fn the_shell_is_not_listed() {
        for class in [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            CLASS_CORE_WINDOW,
        ] {
            assert!(!keep_window(&Traits {
                class,
                title: "Program Manager",
                ..notepad()
            }));
        }
    }

    #[test]
    fn cloaking() {
        // Another virtual desktop.
        assert!(keep_window(&Traits {
            cloaked: DWM_CLOAKED_SHELL,
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            cloaked: DWM_CLOAKED_APP,
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            cloaked: DWM_CLOAKED_INHERITED,
            ..notepad()
        }));
        assert!(!keep_window(&Traits {
            cloaked: DWM_CLOAKED_SHELL | DWM_CLOAKED_APP,
            ..notepad()
        }));
    }

    #[test]
    fn a_uwp_frame_is_listed_only_with_its_application() {
        let frame = Traits {
            class: CLASS_APPLICATION_FRAME,
            title: "Calculator",
            ..notepad()
        };
        assert!(!keep_window(&frame));
        assert!(keep_window(&Traits {
            hosts_app: true,
            ..frame.clone()
        }));
        assert!(keep_window(&Traits {
            hosts_app: true,
            cloaked: DWM_CLOAKED_SHELL,
            ..frame.clone()
        }));
        assert!(!keep_window(&Traits {
            cloaked: DWM_CLOAKED_SHELL,
            ..frame
        }));
    }

    #[test]
    fn outer_size_adds_the_invisible_borders() {
        // Windows 10 / 11: 7 pixels left, right and below, none above.
        let window = Rect {
            left: 93,
            top: 100,
            right: 907,
            bottom: 707,
        };
        let frame = Rect {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        assert_eq!((window.width(), window.height()), (814, 607));
        assert_eq!(outer_size(800, 600, window, Some(frame)), (814, 607));
        assert_eq!(outer_size(1024, 768, window, Some(frame)), (1038, 775));
        // No frame known, or a window without invisible borders.
        assert_eq!(outer_size(1024, 768, window, None), (1024, 768));
        assert_eq!(outer_size(1024, 768, frame, Some(frame)), (1024, 768));
    }

    #[test]
    fn outer_size_distrusts_rectangles_in_different_units() {
        // A process that is not DPI aware at 150 %: the window rectangle is scaled, the
        // frame is not.
        let window = Rect {
            left: 62,
            top: 67,
            right: 605,
            bottom: 471,
        };
        let frame = Rect {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        assert_eq!(outer_size(800, 600, window, Some(frame)), (800, 600));
        // A frame outside the window.
        let inside = Rect {
            left: 110,
            top: 100,
            right: 900,
            bottom: 700,
        };
        assert_eq!(outer_size(800, 600, inside, Some(frame)), (800, 600));
    }

    #[test]
    fn outer_size_never_gives_nothing_or_overflows() {
        let r = Rect::default();
        assert_eq!(outer_size(0, 0, r, None), (1, 1));
        assert_eq!(outer_size(u32::MAX, 5, r, None), (i32::MAX, 5));
        let window = Rect {
            left: -7,
            top: 0,
            right: 107,
            bottom: 107,
        };
        let frame = Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        assert_eq!(outer_size(u32::MAX, 5, window, Some(frame)), (i32::MAX, 12));
    }

    #[test]
    fn rows_are_copied_without_their_padding() {
        // 2 x 3 pixels, 12 bytes a row: 8 of picture, 4 of padding.
        let mut src = Vec::new();
        for y in 0..3u8 {
            src.extend((0..8).map(|x| y * 10 + x));
            src.extend([0xEE; 4]);
        }
        let mut dst = vec![1, 2, 3];
        assert!(copy_rows(&src, 12, 2, 3, &mut dst));
        assert_eq!(dst.len(), 24);
        assert_eq!(&dst[..8], &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(&dst[8..16], &[10, 11, 12, 13, 14, 15, 16, 17]);
        assert_eq!(&dst[16..], &[20, 21, 22, 23, 24, 25, 26, 27]);
        assert!(!dst.contains(&0xEE));

        // The last row's padding is missing.
        assert!(copy_rows(&src[..32], 12, 2, 3, &mut dst));
        assert_eq!(dst.len(), 24);
        assert_eq!(dst[23], 27);
    }

    #[test]
    fn rows_without_padding_are_copied_whole() {
        let src: Vec<u8> = (0..24).collect();
        let mut dst = Vec::new();
        assert!(copy_rows(&src, 8, 2, 3, &mut dst));
        assert_eq!(dst, src);
    }

    #[test]
    fn rows_that_are_not_there_are_refused() {
        let src = vec![0u8; 31];
        let mut dst = vec![9];
        assert!(!copy_rows(&src, 12, 2, 3, &mut dst), "one byte short");
        assert!(dst.is_empty());
        assert!(!copy_rows(&src, 4, 2, 3, &mut dst), "pitch below a row");
        assert!(!copy_rows(&src, 12, 0, 3, &mut dst));
        assert!(!copy_rows(&src, 12, 2, 0, &mut dst));
        assert!(!copy_rows(&src, usize::MAX, 2, 3, &mut dst));
        assert!(!copy_rows(&src, 12, usize::MAX, 3, &mut dst));
    }

    #[test]
    fn frame_intervals() {
        assert_eq!(frame_interval(0), Duration::ZERO);
        assert_eq!(frame_interval(1), Duration::from_secs(1));
        assert_eq!(frame_interval(30), Duration::from_nanos(33_333_333));
        assert_eq!(frame_interval(1000), Duration::from_millis(1));
    }

    #[test]
    fn executable_names() {
        assert_eq!(exe_stem(r"C:\Windows\System32\notepad.exe"), "notepad");
        assert_eq!(exe_stem(r"C:\Program Files\App\App.EXE"), "App");
        assert_eq!(exe_stem("C:/tools/a.b.exe"), "a.b");
        assert_eq!(exe_stem(r"C:\tools\tool"), "tool");
        assert_eq!(exe_stem(".exe"), ".exe");
        assert_eq!(exe_stem(""), "");
    }

    #[test]
    fn windows_builds() {
        assert!(!build_captures_windows(6, 9600));
        assert!(!build_captures_windows(10, 17763));
        assert!(build_captures_windows(10, 18362));
        assert!(build_captures_windows(10, 22631));
        assert!(build_captures_windows(11, 0));
    }
}
