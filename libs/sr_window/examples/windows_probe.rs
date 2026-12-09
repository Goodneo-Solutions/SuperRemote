//! Tries `sr_window` on this machine by hand.
//!
//! ```text
//! cargo run -p sr_window --example windows_probe                      the list
//! cargo run -p sr_window --example windows_probe -- capture <id> <out.bmp>
//! cargo run -p sr_window --example windows_probe -- focus <id>
//! cargo run -p sr_window --example windows_probe -- resize <id> <width> <height>
//! ```
//!
//! `<id>` is the number in the first column of the list, decimal or 0x hexadecimal.

use sr_window::{Capturer, WindowId, WindowInfo};
use std::{
    env, fs,
    io::{self, ErrorKind},
    process::ExitCode,
    time::{Duration, Instant},
};

/// How long `capture` takes frames.
const CAPTURE_FOR: Duration = Duration::from_secs(2);
const CAPTURE_FPS: u32 = 30;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        [] => list(),
        ["capture", id, out] => parse_id(id).and_then(|id| capture(id, out)),
        ["focus", id] => parse_id(id).and_then(focus),
        ["resize", id, w, h] => match (parse_id(id), w.parse(), h.parse()) {
            (Ok(id), Ok(w), Ok(h)) => resize(id, w, h),
            (Err(e), _, _) => Err(e),
            _ => Err("width and height are whole numbers of pixels".into()),
        },
        _ => Err(
            "usage: windows_probe [capture <id> <out.bmp> | focus <id> | resize <id> <w> <h>]"
                .into(),
        ),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("FAILED: {message}");
            ExitCode::FAILURE
        }
    }
}

fn parse_id(text: &str) -> Result<WindowId, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => WindowId::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("\"{text}\" is not a window id (see the list's first column)"))
}

fn describe(w: &WindowInfo) -> String {
    format!(
        "{:>10} {:#010x}  {:>5}x{:<5} at {:>6},{:<6} scale {:<4} {}{} pid {:<6} [{}] \"{}\"\n{:>23}{}",
        w.id,
        w.id,
        w.width,
        w.height,
        w.x,
        w.y,
        w.scale,
        if w.minimized { "MINIMIZED " } else { "" },
        if w.focused { "FOCUSED " } else { "" },
        w.pid,
        w.app,
        w.title,
        "app_id: ",
        if w.app_id.is_empty() { "(not told)" } else { &w.app_id },
    )
}

fn list() -> Result<(), String> {
    println!("supported(): {}", sr_window::supported());
    let windows = sr_window::list().map_err(|e| format!("list(): {e} ({:?})", e.kind()))?;
    println!("list(): {} windows, front to back", windows.len());
    println!("        id   (hex)       size        place");
    for w in &windows {
        println!("{}", describe(w));
    }
    println!();
    println!("Check against the screen: every window of the task bar is there once, in");
    println!("front-to-back order, minimized ones marked; no task bar, desktop or menus;");
    println!("exactly one window is FOCUSED; sizes are the visible frames in pixels.");
    Ok(())
}

fn capture(id: WindowId, out: &str) -> Result<(), String> {
    println!("supported(): {}", sr_window::supported());
    match sr_window::info(id) {
        Some(w) => println!("info():\n{}", describe(&w)),
        None => return Err(format!("info({id}): no such window")),
    }

    let started = Instant::now();
    let mut capturer = Capturer::new(id, CAPTURE_FPS)
        .map_err(|e| format!("Capturer::new: {e} ({:?})", e.kind()))?;
    println!(
        "Capturer::new: ok after {} ms, size() = {:?}, taking frames for {} s at up to {} a second",
        started.elapsed().as_millis(),
        capturer.size(),
        CAPTURE_FOR.as_secs(),
        CAPTURE_FPS
    );

    let started = Instant::now();
    let mut frames = 0u32;
    let mut still = 0u32;
    let mut first_after = None;
    let mut sizes: Vec<(usize, usize)> = Vec::new();
    let mut last: Option<(Vec<u8>, usize, usize)> = None;
    while started.elapsed() < CAPTURE_FOR {
        match capturer.frame(Duration::from_millis(200)) {
            Ok(frame) => {
                frames += 1;
                first_after.get_or_insert(started.elapsed());
                if sizes.last() != Some(&(frame.width, frame.height)) {
                    sizes.push((frame.width, frame.height));
                }
                if frame.stride < frame.width * 4 || frame.data.len() < frame.stride * frame.height
                {
                    return Err(format!(
                        "a frame breaks the contract: {}x{}, stride {}, {} bytes",
                        frame.width,
                        frame.height,
                        frame.stride,
                        frame.data.len()
                    ));
                }
                // Kept without the row padding.
                let mut pixels = Vec::with_capacity(frame.width * frame.height * 4);
                for row in frame.data.chunks(frame.stride).take(frame.height) {
                    pixels.extend_from_slice(&row[..frame.width * 4]);
                }
                last = Some((pixels, frame.width, frame.height));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => still += 1,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                println!("frame(): the window is gone (NotFound) after {frames} frames");
                break;
            }
            Err(e) => return Err(format!("frame(): {e} ({:?})", e.kind())),
        }
    }

    println!(
        "{frames} frames in {} ms ({still} waits of 200 ms without one), first after {}",
        started.elapsed().as_millis(),
        first_after.map_or("-".to_string(), |d| format!("{} ms", d.as_millis())),
    );
    println!(
        "frame sizes seen, in order: {sizes:?}; size() now = {:?}",
        capturer.size()
    );
    println!("A still window gives one frame and then none; move something in it for more.");

    let Some((pixels, width, height)) = last else {
        let minimized = sr_window::info(id).is_some_and(|w| w.minimized);
        return Err(if minimized {
            "no frame: the window is minimized, which gives no picture - run `focus` first".into()
        } else {
            "no frame at all within the time".to_string()
        });
    };
    let total = width * height;
    let (mut black, mut transparent) = (0usize, 0usize);
    for i in 0..total {
        let p = &pixels[i * 4..i * 4 + 4];
        black += usize::from(p[0] == 0 && p[1] == 0 && p[2] == 0);
        transparent += usize::from(p[3] == 0);
    }
    println!(
        "last frame {width}x{height}: {:.1} % black pixels, {:.1} % with alpha 0",
        black as f64 * 100.0 / total as f64,
        transparent as f64 * 100.0 / total as f64
    );
    write_bmp(out, &pixels, width, height).map_err(|e| format!("writing {out}: {e}"))?;
    println!("wrote {out}");
    println!("Open it: it must show the window's own content, also where another window");
    println!("covered it, with no mouse pointer in it.");
    Ok(())
}

fn focus(id: WindowId) -> Result<(), String> {
    let before = sr_window::info(id).ok_or(format!("info({id}): no such window"))?;
    println!("before:\n{}", describe(&before));
    let done = sr_window::focus(id);
    std::thread::sleep(Duration::from_millis(300));
    match sr_window::info(id) {
        Some(after) => {
            println!("after:\n{}", describe(&after));
            println!(
                "focused: {}, minimized: {} (wanted: true, false)",
                after.focused, after.minimized
            );
        }
        None => println!("after: the window is gone"),
    }
    done.map_err(|e| format!("focus(): {e} ({:?})", e.kind()))
}

fn resize(id: WindowId, width: u32, height: u32) -> Result<(), String> {
    let before = sr_window::info(id).ok_or(format!("info({id}): no such window"))?;
    println!("before:\n{}", describe(&before));
    let done = sr_window::resize(id, width, height);
    std::thread::sleep(Duration::from_millis(300));
    match sr_window::info(id) {
        Some(after) => {
            println!("after:\n{}", describe(&after));
            println!(
                "size {}x{} (wanted {width}x{height}; a window may settle on another size), \
                 top left moved by {},{} (wanted 0,0)",
                after.width,
                after.height,
                after.x - before.x,
                after.y - before.y
            );
        }
        None => println!("after: the window is gone"),
    }
    done.map_err(|e| format!("resize(): {e} ({:?})", e.kind()))
}

/// The bytes of a 24-bit BMP, bottom row first, from BGRA rows, top row first.
fn bmp(bgra: &[u8], width: usize, height: usize) -> Vec<u8> {
    let row = (width * 3).div_ceil(4) * 4;
    let image = row * height;
    let mut out = Vec::with_capacity(54 + image);
    // File header.
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + image) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER.
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..height).rev() {
        for x in 0..width {
            let pixel = (y * width + x) * 4;
            out.extend_from_slice(&bgra[pixel..pixel + 3]);
        }
        out.resize(out.len() + row - width * 3, 0);
    }
    out
}

fn write_bmp(path: &str, bgra: &[u8], width: usize, height: usize) -> io::Result<()> {
    fs::write(path, bmp(bgra, width, height))
}
