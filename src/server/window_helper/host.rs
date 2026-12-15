//! The window helper itself: this executable run as the person at the machine
//! (`--window-helper <pipe> <token>`), doing the window work the SYSTEM process asks for.
//!
//! It connects to the pipe it was given, which must be SYSTEM's (`ipc::connect` checks the
//! pipe's owner and that nobody but SYSTEM can make instances of it), gives its token, and
//! then serves requests until the pipe closes or it has had no work for `IDLE`.

use super::{
    frame::{self, Region, State},
    protocol::{Capture, Failure, Message, Request, Response},
};
use crate::{
    ipc::{self, Data},
    portable_service::SharedMemory,
};
use hbb_common::{log, tokio, ResultType};
use std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// The helper leaves after this long with no capture running and no request.
const IDLE: Duration = Duration::from_secs(120);
/// How long the pipe may take to be reached.
const CONNECT_TIMEOUT_MS: u64 = 5_000;
/// How long a capture may take to start.
const CAPTURE_START_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a capture waits on the system for a frame before it looks whether to stop.
const CAPTURE_WAIT: Duration = Duration::from_millis(100);

/// How long an ended capture keeps its region for a reader that has not stopped it.
const REGION_KEPT: Duration = Duration::from_secs(60);

/// A capture's thread, by the name of its region.
struct Running {
    stop: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

type Captures = Arc<Mutex<HashMap<String, Running>>>;

/// The helper's whole life. `args`: the pipe's postfix and the token.
pub fn run(args: &[String]) {
    // Window places must be real pixels, whatever the display's scaling: the executable's
    // manifest says so already; this is for a build without it. It fails when already set.
    unsafe {
        winapi::um::shellscalingapi::SetProcessDpiAwareness(2);
    }
    let [postfix, token] = args else {
        log::error!("window helper: started without its pipe and token");
        return;
    };
    if !super::is_ipc_postfix(postfix) {
        log::error!("window helper: started with a pipe that is not a helper's");
        return;
    }
    log::info!(
        "window helper: started, process {} in session {:?}, as SYSTEM: {}",
        std::process::id(),
        crate::platform::windows::get_current_process_session_id(),
        crate::platform::is_root()
    );
    match serve(postfix, token) {
        Ok(why) => log::info!("window helper: stopped: {why}"),
        Err(err) => log::error!("window helper: stopped: {err}"),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn serve(postfix: &str, token: &str) -> ResultType<&'static str> {
    let mut stream = ipc::connect(CONNECT_TIMEOUT_MS, postfix).await?;
    ipc::portable_service_ipc_handshake_as_client(&mut stream, token).await?;
    log::info!("window helper: connected to the device's process");

    let captures: Captures = Default::default();
    let (answers, mut answered) = mpsc::unbounded_channel::<(u64, Response)>();
    let mut last_work = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let why = loop {
        tokio::select! {
            message = stream.next() => match message {
                Ok(Some(Data::WindowHelper(Message::Request { id, request }))) => {
                    last_work = Instant::now();
                    let (answers, captures) = (answers.clone(), captures.clone());
                    // Requests are served side by side: a list takes its time, and a window's
                    // place is asked for with every pointer move meanwhile.
                    tokio::task::spawn_blocking(move || {
                        let _ = answers.send((id, handle(request, &captures)));
                    });
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break "the device's process closed the pipe",
            },
            Some((id, response)) = answered.recv() => {
                if stream.send(&Data::WindowHelper(Message::Response { id, response })).await.is_err() {
                    break "the pipe failed";
                }
            }
            _ = tick.tick() => {
                let mut captures = captures.lock().unwrap();
                captures.retain(|_, c| !c.done.load(Ordering::SeqCst));
                if !captures.is_empty() {
                    last_work = Instant::now();
                } else if last_work.elapsed() >= IDLE {
                    break "no work for some minutes";
                }
            }
        }
    };
    for capture in captures.lock().unwrap().values() {
        capture.stop.store(true, Ordering::SeqCst);
    }
    Ok(why)
}

fn handle(request: Request, captures: &Captures) -> Response {
    match request {
        Request::Supported => Response::Supported(sr_window::supported()),
        Request::List => Response::List(match sr_window::list() {
            Ok(windows) => windows.into_iter().map(Into::into).collect(),
            Err(err) => {
                log::warn!("window helper: no window list: {err}");
                Vec::new()
            }
        }),
        Request::Info(id) => Response::Info(sr_window::info(id).map(Into::into)),
        Request::Focus(id) => Response::Done(sr_window::focus(id).map_err(Into::into)),
        Request::Resize {
            window,
            width,
            height,
        } => Response::Done(sr_window::resize(window, width, height).map_err(Into::into)),
        Request::Move { window, x, y } => {
            Response::Done(sr_window::move_to(window, x, y).map_err(Into::into))
        }
        Request::Start { slot, window, fps } => {
            Response::Started(start(slot, window, fps, captures).map_err(Into::into))
        }
        Request::Stop { region } => {
            if let Some(capture) = captures.lock().unwrap().remove(&region) {
                capture.stop.store(true, Ordering::SeqCst);
            }
            Response::Done(Ok(()))
        }
    }
}

fn start(slot: u32, window: u64, fps: u32, captures: &Captures) -> io::Result<Capture> {
    let region = format!(
        "sr_window_{}_{:016x}",
        std::process::id(),
        hbb_common::rand::random::<u64>()
    );
    let running = Running {
        stop: Default::default(),
        done: Default::default(),
    };
    let (told, started) = std_mpsc::channel();
    {
        let (region, stop, done) = (region.clone(), running.stop.clone(), running.done.clone());
        std::thread::Builder::new()
            .name(format!("window-capture-{slot}"))
            .spawn(move || {
                capture(slot, window, fps.clamp(1, 240), &region, &stop, told);
                done.store(true, Ordering::SeqCst);
            })?;
    }
    match started.recv_timeout(CAPTURE_START_TIMEOUT) {
        Ok(Ok((width, height))) => {
            captures.lock().unwrap().insert(region.clone(), running);
            Ok(Capture {
                region,
                width: width as u32,
                height: height as u32,
            })
        }
        Ok(Err(failure)) => Err(failure.into()),
        Err(_) => {
            running.stop.store(true, Ordering::SeqCst);
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the capture did not start in time",
            ))
        }
    }
}

/// One capture, on its own thread from its start to its end: the system's capture of a
/// window is made and used on one thread.
fn capture(
    slot: u32,
    window: u64,
    fps: u32,
    region_name: &str,
    stop: &AtomicBool,
    told: std_mpsc::Sender<Result<(usize, usize), Failure>>,
) {
    let begin = || -> io::Result<(sr_window::Capturer, SharedMemory, Region, (usize, usize))> {
        let other = |what: String| io::Error::new(io::ErrorKind::Other, what);
        let capturer = sr_window::Capturer::new(window, fps)?;
        let (width, height) = capturer.size();
        let len = frame::region_len(width, height)
            .ok_or_else(|| other(format!("the window has no size to capture: {width}x{height}")))?;
        let memory =
            SharedMemory::create_by_os_id(region_name, len).map_err(|e| other(e.to_string()))?;
        // SAFETY: the mapping stays as long as `memory`, which this thread keeps to its end.
        let region = unsafe { Region::new(memory.as_ptr(), memory.len()) }?;
        region.init(width, height)?;
        Ok((capturer, memory, region, (width, height)))
    };
    let (mut capturer, _memory, region, (width, height)) = match begin() {
        Ok(begun) => begun,
        Err(err) => {
            log::warn!("window helper: slot {slot}, window {window}: no capture: {err}");
            let _ = told.send(Err(err.into()));
            return;
        }
    };
    log::info!("window helper: slot {slot}, window {window}: capturing {width}x{height} into {region_name}");
    if told.send(Ok((width, height))).is_err() {
        return;
    }
    let mut frames = 0u64;
    let why = loop {
        if stop.load(Ordering::SeqCst) {
            break "stopped".to_owned();
        }
        match capturer.frame(CAPTURE_WAIT) {
            Ok(f) => {
                if (f.width, f.height) != (width, height)
                    || !region.write_frame(f.data, f.width, f.height, f.stride)
                {
                    region.end(State::Resized, (f.width, f.height));
                    break format!("the window is now {}x{}", f.width, f.height);
                }
                frames += 1;
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                region.end(State::Gone, (0, 0));
                break "the window is gone".to_owned();
            }
            Err(err) => {
                region.end(State::Failed, (0, 0));
                break format!("the capture failed: {err}");
            }
        }
    };
    log::info!("window helper: slot {slot}, window {window}: capture over after {frames} frames: {why}");
    // The region stays until the device's process has let go of the capture (it may not have
    // opened it yet), though not for ever.
    let ended = Instant::now();
    while !stop.load(Ordering::SeqCst) && ended.elapsed() < REGION_KEPT {
        std::thread::sleep(CAPTURE_WAIT);
    }
}
