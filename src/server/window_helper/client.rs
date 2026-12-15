//! The device's process's side of the window helper: it starts the helper as the person at
//! the machine, asks it for the window work and reads the frames it writes.
//!
//! One helper for this process, started when first needed and used again. The helper leaves
//! when this process does, or by itself after some minutes without work; the next call
//! starts another. A helper that died or stopped answering fails the calls that wait on it
//! and the captures that read from it (the video service starts those again).
//!
//! Who may be the helper (the pipe is where another process could try to take its place):
//! - the pipe has a name nobody can foretell (this process's id and a random number), is
//!   owned by SYSTEM, and only SYSTEM may make instances of it (`ipc::new_listener`);
//! - the process that connects must be in this process's session and run this executable
//!   (`ipc::authorize_window_helper_ipc_connection`);
//! - it must give the token made for this start, which only the started helper was given, and
//!   once it has, the pipe takes nobody else.

use super::{
    frame::{Read, Region},
    protocol::{Message, Request, Response},
};
use crate::{
    ipc::{self, Connection, Data},
    portable_service::SharedMemory,
};
use hbb_common::{futures::StreamExt as _, log, tokio};
use sr_window::{WindowId, WindowInfo};
use std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// How long the pipe may take to be made.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a started helper may take to connect and prove itself.
const START_TIMEOUT: Duration = Duration::from_secs(15);
/// After a start that failed, calls fail at once for this long instead of trying again.
const RESTART_PAUSE: Duration = Duration::from_secs(5);
/// How long the person in the session is trusted to be the same without asking the system.
const PERSON_TTL: Duration = Duration::from_secs(1);
/// What a small request (one window's place, focus, resize) may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
/// What the list or the start of a capture may take.
const SLOW_CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a capture looks for a new frame while it waits.
const FRAME_POLL: Duration = Duration::from_millis(2);

/// The person in this process's session: the session's number and the account's name.
type Person = (u32, String);

enum Call {
    Request {
        request: Request,
        /// Where the answer goes; `None` when nobody waits for it.
        reply: Option<std_mpsc::Sender<Response>>,
    },
    Close,
}

/// A running helper.
struct Helper {
    calls: mpsc::UnboundedSender<Call>,
    alive: Arc<AtomicBool>,
    person: Person,
}

impl Helper {
    fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Ends the helper: its pipe is closed, at which it leaves.
    fn close(&self) {
        if self.alive.swap(false, Ordering::SeqCst) {
            let _ = self.calls.send(Call::Close);
        }
    }

    fn gone() -> io::Error {
        io::Error::new(io::ErrorKind::BrokenPipe, "the window helper is gone")
    }

    fn call(&self, request: Request, timeout: Duration) -> io::Result<Response> {
        if !self.alive() {
            return Err(Self::gone());
        }
        let what = format!("{request:?}");
        let (reply, answer) = std_mpsc::channel();
        self.calls
            .send(Call::Request {
                request,
                reply: Some(reply),
            })
            .map_err(|_| Self::gone())?;
        match answer.recv_timeout(timeout) {
            Ok(response) => Ok(response),
            // The pipe closed with the request unanswered.
            Err(std_mpsc::RecvTimeoutError::Disconnected) => Err(Self::gone()),
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                log::error!("window helper: no answer to {what} in {timeout:?}; it is ended");
                self.close();
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the window helper did not answer",
                ))
            }
        }
    }

    /// Sends a request nobody waits on.
    fn tell(&self, request: Request) {
        if self.alive() {
            let _ = self.calls.send(Call::Request {
                request,
                reply: None,
            });
        }
    }
}

#[derive(Default)]
struct State {
    helper: Option<Arc<Helper>>,
    /// When the last start failed.
    failed: Option<Instant>,
    /// The person in the session when last asked.
    person: Option<(Instant, Option<Person>)>,
    /// Whether that person's helper captures windows, once one has said.
    supported: Option<(Person, bool)>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

/// Whether window work goes through a helper: this process is SYSTEM and cannot capture
/// windows itself. Decided once.
pub fn wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    *WANTED.get_or_init(|| {
        let here = sr_window::supported();
        let system = crate::platform::is_root();
        let wanted = !here && system;
        if wanted {
            log::info!(
                "single windows: this process runs as SYSTEM and cannot capture them; a helper in the person's session does"
            );
        } else {
            log::info!(
                "single windows: in this process (capture available: {here}, running as SYSTEM: {system})"
            );
        }
        wanted
    })
}

/// The person signed in to this process's session, or `None` at the sign-in screen.
fn person_now() -> Option<Person> {
    let session = crate::platform::windows::get_current_process_session_id()?;
    if crate::platform::is_prelogin() {
        return None;
    }
    let name = crate::platform::get_active_username();
    if name.is_empty() {
        return None;
    }
    Some((session, name))
}

fn person(state: &mut State) -> Option<Person> {
    if let Some((at, person)) = &state.person {
        if at.elapsed() < PERSON_TTL {
            return person.clone();
        }
    }
    let person = person_now();
    state.person = Some((Instant::now(), person.clone()));
    person
}

/// The helper of the person in the session, started if there is none.
fn helper() -> io::Result<Arc<Helper>> {
    let mut state = state().lock().unwrap();
    let person = person(&mut state);
    if let Some(helper) = state.helper.clone() {
        if helper.alive() && Some(&helper.person) == person.as_ref() {
            return Ok(helper);
        }
        if helper.alive() {
            log::info!(
                "window helper: the person in the session changed from {:?} to {:?}; the helper is ended",
                helper.person,
                person
            );
            helper.close();
        }
        state.helper = None;
    }
    let Some(person) = person else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "nobody is signed in to this session",
        ));
    };
    if state.failed.is_some_and(|at| at.elapsed() < RESTART_PAUSE) {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "the window helper did not start a moment ago",
        ));
    }
    // The lock is kept: whoever else needs the helper waits for this start.
    match start(person.clone()) {
        Ok(helper) => {
            state.failed = None;
            let helper = Arc::new(helper);
            state.helper = Some(helper.clone());
            Ok(helper)
        }
        Err(err) => {
            log::error!("window helper: failed to start for {person:?}: {err}");
            state.failed = Some(Instant::now());
            Err(err)
        }
    }
}

enum Started {
    Listening,
    Connected(u32),
}

fn start(person: Person) -> io::Result<Helper> {
    let other = |err: String| io::Error::new(io::ErrorKind::Other, err);
    let token = ipc::generate_one_time_ipc_token().map_err(|e| other(e.to_string()))?;
    let postfix = format!(
        "{}{}_{:08x}",
        super::IPC_POSTFIX_PREFIX,
        std::process::id(),
        hbb_common::rand::random::<u32>()
    );
    let (calls, calls_rx) = mpsc::unbounded_channel();
    let alive = Arc::new(AtomicBool::new(true));
    let (told, started) = std_mpsc::channel();
    {
        let (postfix, token, alive) = (postfix.clone(), token.clone(), alive.clone());
        std::thread::Builder::new()
            .name("window-helper-ipc".to_owned())
            .spawn(move || serve(postfix, token, calls_rx, alive, told))?;
    }
    let helper = Helper {
        calls,
        alive,
        person,
    };
    match started.recv_timeout(LISTEN_TIMEOUT) {
        Ok(Ok(Started::Listening)) => {}
        Ok(Ok(Started::Connected(_))) => {}
        Ok(Err(err)) => return Err(other(err)),
        Err(_) => {
            helper.close();
            return Err(other("the helper's pipe was not made".to_owned()));
        }
    }
    let begun = Instant::now();
    if let Err(err) =
        crate::platform::run_as_user(vec!["--window-helper", postfix.as_str(), token.as_str()])
    {
        helper.close();
        return Err(other(format!("the helper process was not started: {err}")));
    }
    match started.recv_timeout(START_TIMEOUT + Duration::from_secs(1)) {
        Ok(Ok(Started::Connected(pid))) => {
            log::info!(
                "window helper: started for {:?} in {:?}, process {}",
                helper.person,
                begun.elapsed(),
                pid
            );
            Ok(helper)
        }
        Ok(Ok(Started::Listening)) => {
            helper.close();
            Err(other("the helper's pipe answered out of turn".to_owned()))
        }
        Ok(Err(err)) => Err(other(err)),
        Err(_) => {
            helper.close();
            Err(other("the helper did not connect".to_owned()))
        }
    }
}

/// The pipe's thread: makes the pipe, takes the one helper, then carries requests and
/// answers until either side ends.
#[tokio::main(flavor = "current_thread")]
async fn serve(
    postfix: String,
    token: String,
    mut calls: mpsc::UnboundedReceiver<Call>,
    alive: Arc<AtomicBool>,
    told: std_mpsc::Sender<Result<Started, String>>,
) {
    let mut incoming = match ipc::new_listener(&postfix).await {
        Ok(incoming) => incoming,
        Err(err) => {
            alive.store(false, Ordering::SeqCst);
            let _ = told.send(Err(format!("the helper's pipe was not made: {err}")));
            return;
        }
    };
    let _ = told.send(Ok(Started::Listening));

    let accept = async {
        loop {
            let stream = match incoming.next().await {
                Some(Ok(stream)) => stream,
                Some(Err(err)) => {
                    log::warn!("window helper: a connection to the pipe failed: {err}");
                    continue;
                }
                None => return None,
            };
            let mut stream = Connection::new(stream);
            let Some(pid) = ipc::authorize_window_helper_ipc_connection(&stream, &postfix) else {
                continue;
            };
            // `false`: the wait for the token this handshake always had. RustDesk 1.5.5 added a
            // longer one for its own helper, which opens shared memory before it answers.
            let shaken = ipc::portable_service_ipc_handshake_as_server(&mut stream, false, |candidate| {
                ipc::constant_time_ipc_token_eq(&token, candidate)
            })
            .await;
            match shaken {
                Ok(()) => return Some((stream, pid)),
                Err(err) => log::warn!(
                    "window helper: a process without the token was turned away (process {pid}): {err}"
                ),
            }
        }
    };
    let accepted = tokio::select! {
        accepted = tokio::time::timeout(START_TIMEOUT, accept) => accepted.ok().flatten(),
        // Closed before anyone connected.
        _ = async { while !matches!(calls.recv().await, Some(Call::Close) | None) {} } => None,
    };
    // The helper is in: the pipe takes nobody else.
    drop(incoming);
    let Some((mut stream, pid)) = accepted else {
        alive.store(false, Ordering::SeqCst);
        let _ = told.send(Err("the helper did not connect in time".to_owned()));
        return;
    };
    let _ = told.send(Ok(Started::Connected(pid)));

    let mut waiting: HashMap<u64, std_mpsc::Sender<Response>> = HashMap::new();
    let mut next_id = 0u64;
    let why = loop {
        tokio::select! {
            call = calls.recv() => match call {
                None | Some(Call::Close) => break "closed by this process".to_owned(),
                Some(Call::Request { request, reply }) => {
                    next_id += 1;
                    if let Some(reply) = reply {
                        waiting.insert(next_id, reply);
                    }
                    let message = Message::Request { id: next_id, request };
                    if let Err(err) = stream.send(&Data::WindowHelper(message)).await {
                        break format!("the pipe failed: {err}");
                    }
                }
            },
            message = stream.next() => match message {
                Ok(Some(Data::WindowHelper(Message::Response { id, response }))) => {
                    if let Some(reply) = waiting.remove(&id) {
                        let _ = reply.send(response);
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => break "the helper closed the pipe".to_owned(),
                Err(err) => break format!("the helper closed the pipe: {err}"),
            },
        }
    };
    alive.store(false, Ordering::SeqCst);
    // Dropping `waiting` fails every call still unanswered.
    log::info!("window helper: stopped (process {pid}): {why}");
}

fn call(request: Request, timeout: Duration) -> io::Result<Response> {
    helper()?.call(request, timeout)
}

fn unexpected(response: Response) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the window helper answered something else: {response:?}"),
    )
}

/// Whether single windows are captured: somebody is signed in and their helper says so.
pub fn supported() -> bool {
    let person = {
        let mut state = state().lock().unwrap();
        let Some(person) = person(&mut state) else {
            return false;
        };
        if let Some((whose, supported)) = &state.supported {
            if *whose == person {
                return *supported;
            }
        }
        person
    };
    match call(Request::Supported, CALL_TIMEOUT) {
        Ok(Response::Supported(supported)) => {
            log::info!("window helper: single windows supported for {person:?}: {supported}");
            state().lock().unwrap().supported = Some((person, supported));
            supported
        }
        Ok(other) => {
            log::warn!("window helper: {}", unexpected(other));
            false
        }
        Err(err) => {
            log::warn!("window helper: whether windows are captured is not known: {err}");
            false
        }
    }
}

pub fn list() -> Vec<WindowInfo> {
    match call(Request::List, SLOW_CALL_TIMEOUT) {
        Ok(Response::List(windows)) => windows.into_iter().map(Into::into).collect(),
        Ok(other) => {
            log::warn!("window helper: {}", unexpected(other));
            Vec::new()
        }
        Err(err) => {
            log::warn!("window helper: no window list: {err}");
            Vec::new()
        }
    }
}

pub fn info(id: WindowId) -> Option<WindowInfo> {
    match call(Request::Info(id), CALL_TIMEOUT) {
        Ok(Response::Info(window)) => window.map(Into::into),
        Ok(other) => {
            log::warn!("window helper: {}", unexpected(other));
            None
        }
        Err(err) => {
            hbb_common::throttled_log!(
                Duration::from_secs(5),
                warn,
                "window helper: window {id} was not asked after: {err}"
            );
            None
        }
    }
}

fn done(response: io::Result<Response>) -> io::Result<()> {
    match response? {
        Response::Done(result) => result.map_err(Into::into),
        other => Err(unexpected(other)),
    }
}

pub fn focus(id: WindowId) -> io::Result<()> {
    done(call(Request::Focus(id), CALL_TIMEOUT))
}

pub fn resize(id: WindowId, width: u32, height: u32) -> io::Result<()> {
    done(call(
        Request::Resize {
            window: id,
            width,
            height,
        },
        CALL_TIMEOUT,
    ))
}

pub fn move_to(id: WindowId, x: i32, y: i32) -> io::Result<()> {
    done(call(Request::Move { window: id, x, y }, CALL_TIMEOUT))
}

/// One window's picture, read from the region its capture in the helper writes.
pub struct Capturer {
    helper: Arc<Helper>,
    region_name: String,
    // Declared before the memory it points into, so it is dropped first.
    region: Region,
    _memory: SharedMemory,
    width: usize,
    height: usize,
    /// The number of the last frame taken.
    last: u64,
    frame: Vec<u8>,
}

impl Capturer {
    pub fn new(slot: usize, id: WindowId, fps: u32) -> io::Result<Self> {
        let helper = helper()?;
        let response = helper.call(
            Request::Start {
                slot: slot as u32,
                window: id,
                fps,
            },
            SLOW_CALL_TIMEOUT,
        )?;
        let capture = match response {
            Response::Started(result) => result.map_err(io::Error::from)?,
            other => return Err(unexpected(other)),
        };
        let opened = Self::open(helper.clone(), &capture);
        if opened.is_err() {
            helper.tell(Request::Stop {
                region: capture.region,
            });
        }
        opened
    }

    fn open(helper: Arc<Helper>, capture: &super::protocol::Capture) -> io::Result<Self> {
        let invalid = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
        if !super::is_region_name(&capture.region) {
            return Err(invalid("the window helper named no region".to_owned()));
        }
        let memory = SharedMemory::open_by_os_id(&capture.region)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
        // SAFETY: the mapping stays as long as `_memory`, which outlives `region`.
        let region = unsafe { Region::new(memory.as_ptr(), memory.len()) }?;
        let (width, height) = region.check()?;
        if (width, height) != (capture.width as usize, capture.height as usize) {
            return Err(invalid(format!(
                "the region is for {width}x{height}, the capture for {}x{}",
                capture.width, capture.height
            )));
        }
        Ok(Self {
            helper,
            region_name: capture.region.clone(),
            region,
            _memory: memory,
            width,
            height,
            last: 0,
            frame: Vec::new(),
        })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// As `sr_window::Capturer::frame`. A helper that is gone is `ErrorKind::BrokenPipe`.
    pub fn frame(&mut self, timeout: Duration) -> io::Result<sr_window::Frame<'_>> {
        let (width, height) = (self.width, self.height);
        let until = Instant::now() + timeout;
        loop {
            match self.region.read_frame(&mut self.last, &mut self.frame) {
                Read::Frame { width: w, height: h } => {
                    if (w, h) != (width, height) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "the window helper wrote a frame of another size",
                        ));
                    }
                    break;
                }
                Read::Gone => return Err(io::ErrorKind::NotFound.into()),
                Read::Resized { width: w, height: h } => {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        format!("the window was resized from {width}x{height} to {w}x{h}"),
                    ))
                }
                Read::Failed => {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        "the capture in the window helper failed",
                    ))
                }
                Read::Invalid => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the window helper's region is not valid",
                    ))
                }
                Read::Unchanged | Read::Busy => {}
            }
            // A dead helper writes no more frames and says no more about the window.
            if !self.helper.alive() {
                return Err(Helper::gone());
            }
            let now = Instant::now();
            if now >= until {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            std::thread::sleep(FRAME_POLL.min(until - now));
        }
        Ok(sr_window::Frame {
            data: &self.frame,
            width,
            height,
            stride: width * 4,
        })
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        self.helper.tell(Request::Stop {
            region: std::mem::take(&mut self.region_name),
        });
    }
}
