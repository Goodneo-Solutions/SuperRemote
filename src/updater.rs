mod artifact;
mod download;
mod platform_signature;

pub use artifact::{
    current_update_artifact_query, get_update_download_file_from_url,
    verified_update_artifact_for_download_url, verified_update_artifact_for_release_page_url,
};
use base::config::keys;
use download::ensure_verified_update_artifact;
pub(crate) use download::remove_update_file;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) use platform_signature::verify as verify_platform_signature;
use hbb_common::{bail, config, log, ResultType};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{channel, Receiver, Sender},
        Mutex,
    },
    time::{Duration, Instant},
};

#[cfg(target_os = "windows")]
use std::path::PathBuf;

#[cfg(target_os = "macos")]
use std::os::{
    fd::AsRawFd,
    unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
};

#[cfg(target_os = "macos")]
struct MacUpdateLock {
    _file: std::fs::File,
}

#[cfg(target_os = "macos")]
fn acquire_mac_update_lock() -> ResultType<MacUpdateLock> {
    let path = std::path::PathBuf::from("/var/run/rustdesk-update.lock");
    let handle = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .custom_flags(hbb_common::libc::O_NOFOLLOW | hbb_common::libc::O_CLOEXEC)
        .open(&path)?;
    let metadata = handle.metadata()?;
    if !metadata.file_type().is_file() || metadata.uid() != 0 {
        bail!("[root-update] update lock is not a root-owned regular file");
    }
    handle.set_permissions(std::fs::Permissions::from_mode(0o600))?;

    // Keep the descriptor open through update preparation and detached-script
    // launch. O_CLOEXEC means this lock does not cover the detached bundle
    // swap; flock is released when this guard is dropped or the process exits.
    let lock_result = unsafe {
        hbb_common::libc::flock(
            handle.as_raw_fd(),
            hbb_common::libc::LOCK_EX | hbb_common::libc::LOCK_NB,
        )
    };
    if lock_result != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            bail!("[root-update] another update is already running");
        }
        return Err(err.into());
    }
    Ok(MacUpdateLock { _file: handle })
}

enum UpdateMsg {
    CheckUpdate,
    Exit,
}

lazy_static::lazy_static! {
    static ref TX_MSG : Mutex<Sender<UpdateMsg>> = Mutex::new(start_auto_update_check());
}

static CONTROLLING_SESSION_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Initial wait after startup before the first update check (SRM42: one minute).
pub const INITIAL_CHECK_DELAY: Duration = Duration::from_secs(60);

/// One full day: a version that failed to install is tried again at most once a day (SRM42).
pub const DUR_ONE_DAY: Duration = Duration::from_secs(60 * 60 * 24);

/// SuperRemote (SRM42): the list is asked every six hours, plus up to 30 minutes at random so
/// machines started together do not ask together.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60 * 6);
const CHECK_JITTER_SECS: u64 = 60 * 30;

/// After this many failed installs of one version, the app only shows the notice for it.
const MAX_INSTALL_FAILURES: u32 = 3;

fn next_check_interval() -> Duration {
    use hbb_common::rand::Rng;
    CHECK_INTERVAL + Duration::from_secs(hbb_common::rand::thread_rng().gen_range(0..=CHECK_JITTER_SECS))
}

/// Failed installs per version, kept while the process runs (SRM42).
#[derive(Default)]
struct InstallFailures {
    version: String,
    count: u32,
    last: Option<Instant>,
}

impl InstallFailures {
    /// Whether `version` may be tried now: never after three failures, else once a day.
    fn may_try(&self, version: &str) -> bool {
        if self.version != version {
            return true;
        }
        self.count < MAX_INSTALL_FAILURES && self.last.map_or(true, |last| last.elapsed() >= DUR_ONE_DAY)
    }

    fn failed(&mut self, version: &str) {
        if self.version != version {
            *self = Self { version: version.to_owned(), ..Default::default() };
        }
        self.count += 1;
        self.last = Some(Instant::now());
    }
}

lazy_static::lazy_static! {
    static ref INSTALL_FAILURES: Mutex<InstallFailures> = Mutex::new(InstallFailures::default());
}

/// The download center's newer version for this machine, or none (nothing newer, or this
/// version failed too often or too recently).
fn newer_update(query: crate::update_metadata::UpdateArtifactQuery<'_>) -> ResultType<Option<crate::update_metadata::VerifiedUpdateArtifact>> {
    match crate::update_metadata::fetch_verified_update(query) {
        Ok(artifact) => {
            if INSTALL_FAILURES.lock().unwrap().may_try(&artifact.version) {
                Ok(Some(artifact))
            } else {
                log::info!("Update {} failed before; not tried again now.", artifact.version);
                Ok(None)
            }
        }
        Err(e) if crate::update_metadata::is_not_newer(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

fn record_install_failure(version: &str) {
    INSTALL_FAILURES.lock().unwrap().failed(version);
}

/// Minimum interval between consecutive update checks (10 minutes).
pub const MIN_INTERVAL: Duration = Duration::from_secs(60 * 10);

/// Retry interval when an update check fails or a session is active (30 minutes).
pub const RETRY_INTERVAL: Duration = Duration::from_secs(60 * 30);

/// SuperRemote (SRM42): automatic update is on unless the machine turned it off.
pub fn auto_update_on() -> bool {
    config::Config::get_bool_option(keys::OPTION_ENABLE_AUTO_UPDATE)
}

pub fn update_controlling_session_count(count: usize) {
    CONTROLLING_SESSION_COUNT.store(count, Ordering::SeqCst);
}

#[allow(dead_code)]
pub fn start_auto_update() {
    let _sender = TX_MSG.lock().unwrap();
}

#[allow(dead_code)]
pub fn manually_check_update() -> ResultType<()> {
    let sender = TX_MSG.lock().unwrap();
    sender.send(UpdateMsg::CheckUpdate)?;
    Ok(())
}

#[allow(dead_code)]
pub fn stop_auto_update() {
    let sender = TX_MSG.lock().unwrap();
    sender.send(UpdateMsg::Exit).unwrap_or_default();
}

#[inline]
/// Returns true when there are no active incoming or outgoing connections.
/// Used to avoid updating while a remote session is in progress.
pub fn has_no_active_conns() -> bool {
    let conns = crate::Connection::alive_conns();
    conns.is_empty() && has_no_controlling_conns()
}

#[cfg(any(not(target_os = "windows"), feature = "flutter"))]
fn has_no_controlling_conns() -> bool {
    CONTROLLING_SESSION_COUNT.load(Ordering::SeqCst) == 0
}

#[cfg(not(any(not(target_os = "windows"), feature = "flutter")))]
fn has_no_controlling_conns() -> bool {
    let app_exe = format!("{}.exe", crate::get_app_name().to_lowercase());
    for arg in [
        "--connect",
        "--play",
        "--file-transfer",
        "--view-camera",
        "--port-forward",
        "--rdp",
    ] {
        if !crate::platform::get_pids_of_process_with_first_arg(&app_exe, arg).is_empty() {
            return false;
        }
    }
    true
}

/// Whether no session is open on this machine: the root service on Linux asks the servers.
fn no_session_open() -> bool {
    #[cfg(target_os = "linux")]
    if crate::platform::linux::is_root() {
        return has_no_active_conns_ipc();
    }
    has_no_active_conns()
}

/// SuperRemote (SRM42): an update that waits for the open session to end. Not a failure of the
/// version; the next try comes after RETRY_INTERVAL.
const WAITS_FOR_SESSION: &str = "A session is open; the update waits for the next check.";

fn waits_for_session(e: &hbb_common::anyhow::Error) -> bool {
    e.to_string() == WAITS_FOR_SESSION
}

fn log_check_error(e: &hbb_common::anyhow::Error) {
    if waits_for_session(e) {
        log::info!("{}", WAITS_FOR_SESSION);
    } else {
        log::error!("Error checking for updates: {}", e);
    }
}

fn start_auto_update_check() -> Sender<UpdateMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || start_auto_update_check_(rx));
    return tx;
}

fn start_auto_update_check_(rx_msg: Receiver<UpdateMsg>) {
    std::thread::sleep(INITIAL_CHECK_DELAY);
    // SuperRemote (SRM42): the first check waits for an open session like every later one, and a
    // check that did not finish is tried again after RETRY_INTERVAL, not after the next interval.
    let first = if no_session_open() {
        check_update(false)
    } else {
        Err(hbb_common::anyhow::anyhow!(WAITS_FOR_SESSION))
    };
    let mut check_interval = match first {
        Ok(()) => next_check_interval(),
        Err(e) => {
            log_check_error(&e);
            RETRY_INTERVAL
        }
    };
    let mut last_check_time = Instant::now();
    loop {
        let recv_res = rx_msg.recv_timeout(check_interval);
        match &recv_res {
            Ok(UpdateMsg::CheckUpdate) | Err(_) => {
                if last_check_time.elapsed() < MIN_INTERVAL {
                    // log::debug!("Update check skipped due to minimum interval.");
                    continue;
                }
                // Don't check update if there are alive connections.
                if !no_session_open() {
                    check_interval = RETRY_INTERVAL;
                    continue;
                }
                if let Err(e) = check_update(matches!(recv_res, Ok(UpdateMsg::CheckUpdate))) {
                    log_check_error(&e);
                    check_interval = RETRY_INTERVAL;
                } else {
                    last_check_time = Instant::now();
                    check_interval = next_check_interval();
                }
            }
            Ok(UpdateMsg::Exit) => break,
        }
    }
}

fn check_update(manually: bool) -> ResultType<()> {
    // On macOS, auto-update is handled by check_update_as_root() in the service process.
    // The shared check_update() path is only used for manual update checks from the GUI.
    #[cfg(target_os = "macos")]
    if !manually {
        return Ok(());
    }
    // SuperRemote (SRM42): the service's own temporary folder (C:\Windows\SystemTemp) keeps
    // every downloaded installer and its verified copy; only the main window cleaned its own
    // folder before. Files younger than an hour are left alone.
    #[cfg(target_os = "windows")]
    crate::platform::try_remove_temp_update_files();
    // SuperRemote (SRM42): with automatic update off, the interface still shows the notice
    // (`check_software_update`); nothing is downloaded or installed here.
    if !(manually || auto_update_on()) {
        return Ok(());
    }
    // A Linux machine is updated only when it was installed from the download center's .deb.
    #[cfg(target_os = "linux")]
    if !crate::platform::linux::installed_from_deb() {
        log::debug!("Not installed from the .deb; automatic update skipped.");
        return Ok(());
    }
    let Some(query) = crate::common::update_artifact_query() else {
        log::debug!("Automatic update is not supported on this platform.");
        return Ok(());
    };
    let Some(artifact) = newer_update(query)? else {
        log::debug!("No update available.");
        return Ok(());
    };
    let version = artifact.version.clone();
    let result = download_and_install(&artifact);
    if let Err(e) = &result {
        if !waits_for_session(e) {
            log::error!("Update to {} failed: {}", version, e);
            record_install_failure(&version);
        }
    }
    result
}

fn download_and_install(artifact: &crate::update_metadata::VerifiedUpdateArtifact) -> ResultType<()> {
    let download_url = artifact.url.as_str();
    log::debug!("New version available: {}", artifact.version);
    let Some(file_path) = get_update_download_file_from_url(download_url) else {
        bail!("Failed to get the file path from the URL: {}", download_url);
    };
    ensure_verified_update_artifact(download_url, &file_path, artifact.size, &artifact.sha256)?;
    // We have checked if the `conns` is empty before, but we need to check again.
    // The download is kept, so a later check installs it without downloading again.
    if !no_session_open() {
        bail!(WAITS_FOR_SESSION);
    }
    #[cfg(target_os = "windows")]
    if !update_new_version(false, &artifact.version, &file_path, &artifact.sha256) {
        bail!("The new version could not be started");
    }
    #[cfg(target_os = "macos")]
    {
        platform_signature::verify(&file_path)?;
        let Some(file_path) = file_path.to_str() else {
            bail!("Invalid UTF-8 path: {}", file_path.display());
        };
        crate::platform::macos::update_to_verified_dmg(file_path, &artifact.sha256, Some(artifact.size))?;
    }
    #[cfg(target_os = "linux")]
    {
        let result = crate::platform::linux::install_verified_deb(&file_path, &artifact.sha256);
        remove_update_file(&file_path);
        result?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn verified_update_path(
    p: &str,
    expected_sha256: &str,
    kind: &str,
    file_path: &Path,
) -> Option<(crate::platform::VerifiedUpdateFile, String)> {
    let update_file = match crate::platform::copy_and_verify_update_file_sha256(p, expected_sha256)
    {
        Ok(update_file) => update_file,
        Err(e) => {
            log::error!("Refusing to update from invalid {}: {}", kind, e);
            remove_update_file(file_path);
            return None;
        }
    };
    let update_path = match update_file.path_str() {
        Ok(path) => path.to_owned(),
        Err(e) => {
            log::error!("Failed to get verified {} path: {}", kind, e);
            update_file.cleanup();
            remove_update_file(file_path);
            return None;
        }
    };
    // SuperRemote (SRM42): Superroute's Authenticode signature on the copy that will run.
    if let Err(e) = platform_signature::verify(Path::new(&update_path)) {
        log::error!("Refusing to update from {}: {}", kind, e);
        update_file.cleanup();
        remove_update_file(file_path);
        return None;
    }
    Some((update_file, update_path))
}

#[cfg(target_os = "windows")]
/// Whether the new version was started (SRM42: a failure counts against that version).
/// SuperRemote builds only the .exe installer and carries no RustDesk custom-client
/// `custom.txt`, so neither the .msi nor the staging directory is handled.
fn update_new_version(update_msi: bool, version: &str, file_path: &PathBuf, expected_sha256: &str) -> bool {
    log::debug!(
        "New version is downloaded, update begin, update msi: {update_msi}, version: {version}, file: {:?}",
        file_path.to_str()
    );
    if update_msi {
        log::error!("SuperRemote has no .msi update");
        return false;
    }
    let Some(p) = file_path.to_str() else {
        log::error!("Failed to convert the file path to string: {}", file_path.display());
        return false;
    };
    let Some(session_id) = crate::platform::get_current_process_session_id() else {
        log::error!(
            "Failed to get the current process session id, Error {}",
            std::io::Error::last_os_error()
        );
        remove_update_file(file_path);
        return false;
    };
    let Some((update_file, update_path)) = verified_update_path(p, expected_sha256, "exe", file_path) else {
        return false;
    };
    // Clean up any residual staging directory of an earlier RustDesk custom client.
    let staging_dir = crate::platform::get_custom_client_staging_dir();
    hbb_common::allow_err!(crate::platform::remove_custom_client_staging_dir(&staging_dir));
    let update_launched =
        match crate::platform::launch_privileged_process(session_id, &format!("\"{}\" --update", update_path)) {
            Ok(h) => {
                if h.is_null() {
                    log::error!("Failed to update to the new version: {}", version);
                    false
                } else {
                    log::debug!("New version \"{}\" is launched.", version);
                    unsafe {
                        winapi::um::handleapi::CloseHandle(h);
                    }
                    true
                }
            }
            Err(e) => {
                log::error!("Failed to run the new version: {}", e);
                false
            }
        };
    if !update_launched {
        update_file.cleanup();
        remove_update_file(file_path);
    }
    update_launched
}

/// Queries all active connections (remote, file-transfer, port-forward, camera, terminal)
/// from every logged-in user's --server process via IPC.
/// The root service cannot read connection state directly since connections
/// live in user --server processes. Handles fast user switching by querying
/// all GUI users, including the login-window server at UID 0. Falls back to
/// false (assumes sessions active) on any IPC error to avoid updating during
/// an unknown session state.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn has_no_active_conns_ipc() -> bool {
    let result = match hbb_common::tokio::runtime::Runtime::new() {
        Ok(rt) => rt.block_on(query_no_active_conns_ipc()),
        Err(err) => Err(hbb_common::anyhow::anyhow!(
            "failed to create IPC runtime: {err}"
        )),
    };
    match result {
        Ok(no_active_conns) => no_active_conns,
        Err(err) => {
            log::warn!(
                "[root-update] Unable to determine active connection state; deferring update: {}",
                err
            );
            false
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn query_no_active_conns_ipc() -> ResultType<bool> {
    const IPC_TIMEOUT_MS: u64 = 1_000;
    // An empty GUI user set maps to UID 0 so LoginWindow must also confirm it is idle.
    #[cfg(target_os = "macos")]
    let uids = crate::platform::get_logged_in_uids();
    // SuperRemote (SRM42): on Linux the service runs `--server` as the desktop's user, or as
    // root without a desktop; a uid without the server's socket has no server.
    #[cfg(target_os = "linux")]
    let uids = {
        let mut uids = vec![0u32];
        if let Ok(uid) = crate::platform::linux::get_active_userid_fresh().parse::<u32>() {
            if uid != 0 {
                uids.push(uid);
            }
        }
        uids.retain(|uid| std::path::Path::new(&config::Config::ipc_path_for_uid(*uid, "")).exists());
        uids
    };
    for uid in uids {
        let mut conn = crate::ipc::connect_for_uid(IPC_TIMEOUT_MS, uid, "")
            .await
            .map_err(|err| {
                hbb_common::anyhow::anyhow!("IPC connection failed for uid {uid}: {err}")
            })?;
        conn.send(&crate::ipc::Data::HasNoActiveConns(None))
            .await
            .map_err(|err| hbb_common::anyhow::anyhow!("IPC send failed for uid {uid}: {err}"))?;
        match conn.next_timeout(IPC_TIMEOUT_MS).await {
            Ok(Some(crate::ipc::Data::HasNoActiveConns(Some(true)))) => {}
            Ok(Some(crate::ipc::Data::HasNoActiveConns(Some(false)))) => return Ok(false),
            Ok(Some(_)) => bail!("unexpected active-connection IPC response for uid {uid}"),
            Ok(None) => bail!("active-connection IPC closed for uid {uid}"),
            Err(err) => bail!("active-connection IPC failed for uid {uid}: {err}"),
        }
    }
    Ok(true)
}

#[cfg(target_os = "macos")]
fn wait_for_failed_update_retry() {
    const FAILURE_MARKER: &str = "/var/root/.rustdeskupdate_failed";
    let marker = std::path::Path::new(FAILURE_MARKER);
    if !marker.exists() {
        return;
    }

    // The updater script records failure immediately before launchd restarts
    // the old daemon. Preserve the retry deadline across that restart instead
    // of consuming the marker and retrying the same broken release in 30 sec.
    let remaining = std::fs::metadata(marker)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| {
            std::time::SystemTime::now()
                .duration_since(modified)
                .ok()
        })
        .map(|elapsed| RETRY_INTERVAL.saturating_sub(elapsed))
        .unwrap_or(RETRY_INTERVAL);
    if !remaining.is_zero() {
        log::info!(
            "[root-update] Previous update failed; retrying in {} seconds.",
            remaining.as_secs()
        );
        std::thread::sleep(remaining);
    }
    match std::fs::remove_file(marker) {
        Ok(()) => log::info!("[root-update] Previous update retry interval elapsed."),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => log::warn!("[root-update] Failed to clear failure marker: {}", err),
    }
}

/// Starts the background silent auto-update scheduler for macOS.
/// Called from `start_os_service()` which runs as root via LaunchDaemon.
#[cfg(target_os = "macos")]
pub fn start_auto_update_macos() {
    let spawn_result = std::thread::Builder::new()
        .name("rustdesk-auto-update".to_owned())
        .spawn(|| {
            log::info!("[root-update] Auto-update scheduler thread started.");
            std::thread::sleep(INITIAL_CHECK_DELAY);
            wait_for_failed_update_retry();
            loop {
                let interval;
                log::info!("[root-update] Running scheduled update check...");
                let no_active_conns = has_no_active_conns_ipc();
                if !no_active_conns {
                    log::info!("[root-update] Active session in progress, retrying in 10 min.");
                    interval = MIN_INTERVAL;
                } else {
                    match check_update_as_root() {
                        Ok(update_started) => {
                            if update_started {
                                // The replacement script is detached and may fail
                                // after this process returns. Always retry at the
                                // failure interval until the new daemon replaces us.
                                interval = RETRY_INTERVAL;
                            } else {
                                interval = next_check_interval();
                            }
                        }
                        Err(e) => {
                            log::error!("[root-update] Update check failed: {}", e);
                            interval = RETRY_INTERVAL;
                        }
                    }
                }
                std::thread::sleep(interval);
            }
        });
    if let Err(err) = spawn_result {
        log::error!("[root-update] Failed to start scheduler thread: {}", err);
    }
}

#[cfg(target_os = "macos")]
pub fn check_update_as_root() -> ResultType<bool> {
    let _update_lock = acquire_mac_update_lock()?;
    // Allow-auto-update setting
    if !auto_update_on() {
        log::info!("[root-update] Auto update is disabled, skipping.");
        return Ok(false);
    }
    // Clean up only old temp dirs from previous failed updates. The detached
    // installer keeps using its update directory after this process exits and
    // releases the advisory lock, so a newly-started daemon must not remove a
    // directory that still belongs to the active transaction.
    if let Ok(entries) = std::fs::read_dir("/tmp") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with(".rustdeskupdate-root-")
                || name_str.starts_with(".rustdeskdownload-")
            {
                let path = entry.path();
                let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                let mode = metadata.mode() & 0o7777;
                let is_stale = metadata
                    .modified()
                    .ok()
                    .and_then(|modified| std::time::SystemTime::now().duration_since(modified).ok())
                    .is_some_and(|age| age >= RETRY_INTERVAL);
                if metadata.file_type().is_dir() && metadata.uid() == 0 && mode == 0o700 && is_stale
                {
                    if let Err(err) = std::fs::remove_dir_all(&path) {
                        log::warn!(
                            "[root-update] Failed to remove stale temp dir {}: {}",
                            path.display(),
                            err
                        );
                    }
                }
            }
        }
    }
    let query = current_update_artifact_query(false);
    let artifact = match newer_update(query) {
        Ok(Some(artifact)) => artifact,
        Ok(None) => {
            log::info!("[root-update] No update available.");
            return Ok(false);
        }
        Err(e) => bail!("[root-update] Failed to check for software update: {}", e),
    };
    let version = artifact.version.clone();
    let result = install_as_root(artifact);
    if let Err(e) = &result {
        // A session that opened during the download is no failure of the version.
        if !e.to_string().contains("Active session") {
            record_install_failure(&version);
        }
    }
    result
}

#[cfg(target_os = "macos")]
fn install_as_root(artifact: crate::update_metadata::VerifiedUpdateArtifact) -> ResultType<bool> {
    let dmg_url = artifact.url.as_str();
    log::info!(
        "[root-update] New version: {}, downloading from {}",
        artifact.version,
        dmg_url
    );
    // Validate URL against the download center's address before downloading as root
    let Some(file_path_validated) = get_update_download_file_from_url(dmg_url) else {
        bail!("[root-update] URL failed allowlist check: {}", dmg_url);
    };
    drop(file_path_validated);
    // Use mktemp so a local user cannot pre-create a predictable path and
    // permanently deny updates for a reused service PID.
    let private_tmp_output = std::process::Command::new("/usr/bin/mktemp")
        .args(["-d", "/tmp/.rustdeskdownload-XXXXXX"])
        .output()?;
    if !private_tmp_output.status.success() {
        bail!(
            "[root-update] Failed to create private download directory: {}",
            String::from_utf8_lossy(&private_tmp_output.stderr).trim()
        );
    }
    let private_tmp = String::from_utf8(private_tmp_output.stdout)
        .map_err(|err| hbb_common::anyhow::anyhow!("[root-update] mktemp output error: {}", err))?
        .trim()
        .to_owned();
    if private_tmp.is_empty() {
        bail!("[root-update] mktemp returned an empty download directory");
    }
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&private_tmp, std::fs::Permissions::from_mode(0o700))?;
    }
    let file_path = Path::new(&private_tmp).join(&artifact.file_name);
    let tmp_path = file_path.to_string_lossy().to_string();
    if let Err(err) =
        ensure_verified_update_artifact(dmg_url, &file_path, artifact.size, &artifact.sha256)
    {
        if let Err(cleanup_err) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!(
                "[root-update] Failed to remove temp dir {}: {}",
                private_tmp,
                cleanup_err
            );
        }
        return Err(err);
    }
    log::info!("[root-update] Downloaded and verified at {}", tmp_path);
    // SuperRemote (SRM42): the DMG is Superroute's, signed by its Developer ID team.
    if let Err(err) = platform_signature::verify(&file_path) {
        if let Err(cleanup_err) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!("[root-update] Failed to remove temp dir {}: {}", private_tmp, cleanup_err);
        }
        return Err(err);
    }
    // Recheck active sessions before installing — download can take minutes
    if !has_no_active_conns_ipc() {
        if let Err(e) = std::fs::remove_dir_all(&private_tmp) {
            log::warn!("[root-update] Failed to remove temp dir {}: {}", private_tmp, e);
        }
        bail!("[root-update] Active session started during download, deferring update.");
    }
    // Install silently as root
    let result = crate::platform::update_from_dmg_as_root(&tmp_path, &artifact.version);
    // Clean up download directory
    if let Err(e) = std::fs::remove_dir_all(&private_tmp) {
        log::warn!(
            "[root-update] Failed to remove temp dir {}: {}",
            private_tmp,
            e
        );
    }
    result.map(|_| true)
}
