//! Tries the crate by hand.
//!
//! ```text
//! windows                         whether windows can be captured here, and the list
//! windows capture <id> <out.bmp>  two seconds of frames, the last one written as a BMP
//! windows focus <id>
//! windows resize <id> <w> <h>
//! ```

use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] => list(),
        ["capture", id, out] => number(id).and_then(|id| capture(id, out)),
        ["focus", id] => number(id).and_then(sr_window::focus),
        ["resize", id, w, h] => number(id).and_then(|id| {
            sr_window::resize(id, number(w)? as u32, number(h)? as u32)?;
            // The window settles on a size of its own; give it a moment, then tell.
            std::thread::sleep(Duration::from_millis(300));
            match sr_window::info(id) {
                Some(w) => println!("now {} x {}", w.width, w.height),
                None => println!("the window is gone"),
            }
            Ok(())
        }),
        _ => {
            eprintln!("usage: windows | capture <id> <out.bmp> | focus <id> | resize <id> <w> <h>");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("failed: {e} ({:?})", e.kind());
        std::process::exit(1);
    }
}

fn number(text: &str) -> io::Result<u64> {
    text.parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, format!("not a number: {text}")))
}

fn list() -> io::Result<()> {
    println!("supported: {}", sr_window::supported());
    let started = Instant::now();
    let windows = sr_window::list()?;
    println!("{} windows ({:?})", windows.len(), started.elapsed());
    for w in windows {
        println!(
            "{:>8}  pid {:<6} {:>5},{:<5} {:>4}x{:<4} @{}{}{}  {} [{}]  {:?}",
            w.id,
            w.pid,
            w.x,
            w.y,
            w.width,
            w.height,
            w.scale,
            if w.minimized { " minimized" } else { "" },
            if w.focused { " focused" } else { "" },
            w.app,
            w.app_id,
            w.title,
        );
    }
    Ok(())
}

fn capture(id: u64, out: &str) -> io::Result<()> {
    let started = Instant::now();
    let mut capturer = sr_window::Capturer::new(id, 30)?;
    println!(
        "started in {:?}, size {:?}",
        started.elapsed(),
        capturer.size()
    );
    let started = Instant::now();
    let (mut frames, mut idle) = (0u32, 0u32);
    let mut size = capturer.size();
    let mut last: Option<(Vec<u8>, usize, usize, usize)> = None;
    while started.elapsed() < Duration::from_secs(2) {
        match capturer.frame(Duration::from_millis(100)) {
            Ok(frame) => {
                frames += 1;
                if (frame.width, frame.height) != size || frames == 1 {
                    size = (frame.width, frame.height);
                    println!(
                        "frame {frames}: {} x {}, stride {}, {} bytes, at {:?}",
                        frame.width,
                        frame.height,
                        frame.stride,
                        frame.data.len(),
                        started.elapsed()
                    );
                }
                last = Some((frame.data.to_vec(), frame.width, frame.height, frame.stride));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => idle += 1,
            Err(e) => return Err(e),
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    println!(
        "{frames} frames in {seconds:.2} s ({:.1} a second), {idle} waits without one, size {:?}",
        frames as f64 / seconds,
        capturer.size()
    );
    match last {
        Some((data, width, height, stride)) => {
            let lit = (0..data.len() / 4)
                .filter(|i| data[i * 4..i * 4 + 3] != [0, 0, 0])
                .count();
            println!(
                "last frame: {lit} of {} pixels are not black",
                width * height
            );
            write_bmp(out, &data, width, height, stride)?;
            println!("written to {out}");
        }
        None => println!("no frame: nothing written (a still window sends none)"),
    }
    Ok(())
}

/// A 32-bit BMP, top row first, the frame's bytes as they are (BGRA).
fn write_bmp(
    path: &str,
    data: &[u8],
    width: usize,
    height: usize,
    stride: usize,
) -> io::Result<()> {
    let row = width * 4;
    let size = 54 + row * height;
    let mut file = io::BufWriter::new(std::fs::File::create(path)?);
    file.write_all(b"BM")?;
    file.write_all(&(size as u32).to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    file.write_all(&54u32.to_le_bytes())?;
    file.write_all(&40u32.to_le_bytes())?;
    file.write_all(&(width as i32).to_le_bytes())?;
    // A negative height: the rows go from the top down.
    file.write_all(&(-(height as i32)).to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    file.write_all(&((row * height) as u32).to_le_bytes())?;
    file.write_all(&2835u32.to_le_bytes())?;
    file.write_all(&2835u32.to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    for y in 0..height {
        file.write_all(&data[y * stride..y * stride + row])?;
    }
    file.flush()
}
