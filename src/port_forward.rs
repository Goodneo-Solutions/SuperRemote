use std::sync::{Arc, RwLock};

use crate::client::*;
use crate::port_forward_mux::{Claim, Tunnel, CHANNEL_WINDOW};
use hbb_common::{
    allow_err, bail,
    config::READ_TIMEOUT,
    futures::{SinkExt, StreamExt},
    log,
    protobuf::Message as _,
    rendezvous_proto::ConnType,
    tcp, timeout,
    tokio::{self, net::TcpStream, sync::mpsc},
    tokio_util::codec::{BytesCodec, Framed},
    ResultType, Stream,
};
use base::message_proto::*;

fn run_rdp(port: u16, name: &str) {
    std::process::Command::new("cmdkey")
        .arg("/delete:localhost")
        .output()
        .ok();
    let username = std::env::var("rdp_username").unwrap_or_default();
    let password = std::env::var("rdp_password").unwrap_or_default();
    if !username.is_empty() || !password.is_empty() {
        let mut args = vec!["/generic:localhost".to_owned()];
        if !username.is_empty() {
            args.push(format!("/user:{}", username));
        }
        if !password.is_empty() {
            args.push(format!("/pass:{}", password));
        }
        std::process::Command::new("cmdkey")
            .args(&args)
            .output()
            .ok();
    }
    // Keep using /v instead of a generated .rdp file: mstsc then preserves the
    // user's Default.rdp settings and avoids unsigned-file warnings or policies.
    match std::process::Command::new("mstsc")
        .arg(format!("/v:localhost:{}", port))
        .spawn()
    {
        Ok(child) => {
            #[cfg(windows)]
            crate::platform::set_rdp_window_title(child, name.to_owned());
            #[cfg(not(windows))]
            let _ = (child, name);
        }
        Err(err) => log::warn!("Failed to launch mstsc: {}", err),
    }
}

// Show the peer identity with its hostname, using the ID when no alias exists.
fn rdp_display_name(lc: &Arc<RwLock<LoginConfigHandler>>, id: &str) -> String {
    let lc = lc.read().unwrap();
    let alias = lc
        .options
        .get("alias")
        .map(|s| s.trim())
        .unwrap_or_default();
    let hostname = lc.info.hostname.trim();
    let identity = if !alias.is_empty() { alias } else { id };
    if hostname.is_empty() || hostname == identity {
        identity.to_owned()
    } else {
        format!("{} ({})", identity, hostname)
    }
}

pub async fn listen(
    id: String,
    password: String,
    port: i32,
    interface: impl Interface,
    ui_receiver: mpsc::UnboundedReceiver<Data>,
    key: &str,
    token: &str,
    lc: Arc<RwLock<LoginConfigHandler>>,
    remote_host: String,
    remote_port: i32,
) -> ResultType<()> {
    let listener = tcp::new_listener(format!("127.0.0.1:{}", port), true).await?;
    let addr = listener.local_addr()?;
    log::info!("listening on port {:?}", addr);
    let is_rdp = port == 0;
    if is_rdp {
        run_rdp(addr.port(), &rdp_display_name(&lc, &id));
    }
    let mut ui_receiver = ui_receiver;
    // One tunnel per mapping; the listener drops it on its way out, and that
    // ends the tunnel.
    let tunnel = Tunnel::new();
    loop {
        tokio::select! {
            Ok((forward, addr)) = listener.accept() => {
                log::info!("new connection from {:?}", addr);
                // A multiplexed window takes the connection on the mapping's
                // tunnel, or probes for one on its first accept. Everything
                // else, the setting off or a peer without the feature, is the
                // raw pipe below, as it always was.
                let claim = if lc.read().unwrap().port_forward_mux { tunnel.claim() } else { Claim::Legacy };
                match claim {
                    Claim::Muxed(handle) => {
                        if let Err(e) = handle.open(&remote_host, remote_port, forward, Vec::new()) {
                            log::debug!("cannot open channel for {:?}: {}", addr, e);
                        }
                        continue;
                    }
                    Claim::Claimed => {
                        if establish_tunnel(&tunnel, &id, &password, &mut ui_receiver, &interface, forward, addr, key, token, is_rdp, &remote_host, remote_port).await {
                            break;
                        }
                        continue;
                    }
                    Claim::Legacy => {}
                }
                let id = id.clone();
                let password = password.clone();
                let mut forward = Framed::new(forward, BytesCodec::new());
                let mut close_port_forward = false;
                match connect_and_login(&id, &password, &mut ui_receiver, interface.clone(), &mut forward, key, token, is_rdp, &mut close_port_forward, &remote_host, remote_port).await {
                    Ok(Some((stream, kcp))) => {
                        let interface = interface.clone();
                        tokio::spawn(async move {
                            let _kcp = kcp;
                            if let Err(err) = run_forward(forward, stream).await {
                                interface.msgbox("error", "Error", &err.to_string(), "");
                            }
                            log::info!("connection from {:?} closed", addr);
                       });
                    }
                    _ if close_port_forward => {
                        break;
                    }
                    Err(err) => {
                        interface.on_establish_connection_error(err.to_string());
                    }
                    _ => {}
                }
            }
            d = ui_receiver.recv() => {
                match d {
                    Some(Data::Close) => {
                        break;
                    }
                    Some(Data::NewRDP) => {
                        println!("receive run_rdp from ui_receiver");
                        run_rdp(addr.port(), &rdp_display_name(&lc, &id));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

async fn connect_and_login(
    id: &str,
    password: &str,
    ui_receiver: &mut mpsc::UnboundedReceiver<Data>,
    interface: impl Interface,
    forward: &mut Framed<TcpStream, BytesCodec>,
    key: &str,
    token: &str,
    is_rdp: bool,
    close_port_forward: &mut bool,
    remote_host: &str,
    remote_port: i32,
) -> ResultType<Option<(Stream, Option<crate::kcp_stream::KcpStream>)>> {
    let conn_type = if is_rdp {
        ConnType::RDP
    } else {
        ConnType::PORT_FORWARD
    };
    let ((mut stream, direct, pk, kcp, _stream_type), (feedback, rendezvous_server)) =
        Client::start(id, key, token, conn_type, interface.clone()).await?;
    let mut trust = crate::trusted_devices::client::Session::new(
        &interface.get_lch().read().unwrap(), stream.is_secured(), pk.as_deref())?;
    interface.update_direct(Some(direct));
    if !stream.is_secured() && !crate::common::is_direct_ip_access(id) {
        if !confirm_insecure_connection(&interface, ui_receiver).await {
            *close_port_forward = true;
            return Ok(None);
        }
    }
    let mut buffer = Vec::new();
    let mut received = false;
    let mut challenge = None;
    let mut pending_login = None;

    let _keep_it = hc_connection(feedback, rendezvous_server, token).await;

    loop {
        tokio::select! {
            res = timeout(READ_TIMEOUT, stream.next()) => match res {
                Err(_) => {
                    bail!("Timeout");
                }
                Ok(Some(Ok(bytes))) => {
                    if !received {
                        received = true;
                        interface.update_received(true);
                    }
                    let msg_in = Message::parse_from_bytes(&bytes)?;
                    match msg_in.union {
                        Some(message::Union::Hash(hash)) => {
                            challenge = Some(hash.clone());
                            if !hash_arrived(&interface, password, hash, pending_login.take(), remote_host, remote_port, false, &mut trust, &mut stream).await {
                                return Ok(None);
                            }
                        }
                        Some(message::Union::LoginResponse(lr)) => match trust.respond(lr, &interface).await.union {
                            Some(login_response::Union::Error(err)) => {
                                if !interface.handle_login_error(&err) {
                                    return Ok(None);
                                }
                            }
                            Some(login_response::Union::PeerInfo(pi)) => {
                                interface.handle_peer_info(pi);
                                break;
                            }
                            _ => {}
                        }
                        Some(message::Union::TestDelay(t)) => {
                            interface.handle_test_delay(t, &mut stream).await;
                        }
                        _ => {}
                    }
                }
                Ok(Some(Err(err))) => {
                    bail!("Connection closed: {}", err);
                }
                _ => {
                    bail!("Reset by the peer");
                }
            },
            d = ui_receiver.recv() => {
                match d {
                    Some(Data::Login(login)) => match &challenge {
                        Some(hash) => login_from_ui(&interface, hash, login, remote_host, remote_port, false, &mut trust, &mut stream).await,
                        None => pending_login = Some(login),
                    },
                    // The Close is the listener's, which never sees it once the login has
                    // taken it: end the login and have the listener stop.
                    Some(Data::Close) => {
                        *close_port_forward = true;
                        return Ok(None);
                    }
                    Some(Data::Message(msg)) => {
                        let msg = trust.outgoing(msg);
                        allow_err!(stream.send(&msg).await);
                    }
                    _ => {}
                }
            },
            res = forward.next() => {
                if let Some(Ok(bytes)) = res {
                    buffer.extend(bytes);
                } else {
                    return Ok(None);
                }
            },
        }
    }
    stream.set_raw();
    if !buffer.is_empty() {
        allow_err!(stream.send_bytes(buffer.into()).await);
    }
    Ok(Some((stream, kcp)))
}


/// A mapping's login is built from the window's shared handler:
/// `create_login_msg` reads `port_forward` and `port_forward_multiplex`,
/// `handle_login_from_ui` reads `hash`. Mappings log in concurrently, so each
/// fills them and sends under the window's turn lock, or one login carried
/// another mapping's target or answered another's challenge.
async fn login_with_hash(
    interface: &impl Interface,
    password: &str,
    hash: Hash,
    remote_host: &str,
    remote_port: i32,
    ask: impl Into<Ask>,
    trust: &mut crate::trusted_devices::client::Session,
    stream: &mut Stream,
) -> bool {
    let lc = interface.get_lch();
    let turn = lc.read().unwrap().port_forward_login_turn.clone();
    let _turn = turn.lock().await;
    ask.into().fill(&mut lc.write().unwrap(), remote_host, remote_port);
    interface.handle_hash(password, hash, trust, stream).await
}

type UiLogin = (String, String, String, bool);

/// What a mapping's login asks the device for: the raw pipe, the tunnel of channels, or -
/// SuperRemote (docs/DESIGN.md 3.10) - a tunnel whose channels the device opens.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ask {
    Pipe,
    Tunnel,
    Reverse,
    /// SuperRemote (docs/DESIGN.md 3.11): no port, a private network link.
    Network,
}

impl From<bool> for Ask {
    fn from(mux: bool) -> Self {
        if mux { Ask::Tunnel } else { Ask::Pipe }
    }
}

impl Ask {
    fn fill(self, lc: &mut LoginConfigHandler, host: &str, port: i32) {
        lc.port_forward = (host.to_owned(), port);
        lc.port_forward_multiplex = self != Ask::Pipe;
        lc.port_forward_reverse = self == Ask::Reverse;
        lc.port_forward_network = self == Ask::Network;
    }
}

/// This connection's `Hash`. The window's password prompt is broadcast to
/// every mapping and can reach this one first, so a password typed while
/// the `Hash` was on its way is kept and answers it now, rather than being
/// dropped in the hope that the mapping which prompted has already stored
/// it in the shared handler.
async fn hash_arrived(
    interface: &impl Interface,
    password: &str,
    hash: Hash,
    pending_login: Option<UiLogin>,
    remote_host: &str,
    remote_port: i32,
    ask: impl Into<Ask>,
    trust: &mut crate::trusted_devices::client::Session,
    stream: &mut Stream,
) -> bool {
    match pending_login {
        Some(login) => {
            login_from_ui(interface, &hash, login, remote_host, remote_port, ask, trust, stream).await;
            true
        }
        None => login_with_hash(interface, password, hash, remote_host, remote_port, ask, trust, stream).await,
    }
}

/// The window's password prompt is broadcast to every mapping; this one
/// answers it with its own challenge.
async fn login_from_ui(
    interface: &impl Interface,
    hash: &Hash,
    login: UiLogin,
    remote_host: &str,
    remote_port: i32,
    ask: impl Into<Ask>,
    trust: &mut crate::trusted_devices::client::Session,
    stream: &mut Stream,
) {
    let lc = interface.get_lch();
    let turn = lc.read().unwrap().port_forward_login_turn.clone();
    let _turn = turn.lock().await;
    {
        let mut lc = lc.write().unwrap();
        ask.into().fill(&mut lc, remote_host, remote_port);
        lc.set_hash(hash.clone());
    }
    let (os_username, os_password, password, remember) = login;
    interface
        .handle_login_from_ui(os_username, os_password, password, remember, trust, stream)
        .await;
}

/// The first accept of a multiplexed mapping. It logs in asking for the
/// tunnel, and the peer's answer fixes this listener's mode until it closes:
/// a peer with the feature gets a tunnel every later accept joins, one
/// without gets today's raw pipe for this connection and `Legacy` for the
/// rest. Re-adding the mapping is how a user picks up an upgraded peer;
/// nothing switches modes underneath live connections. Returns `true` when
/// the listener should stop.
async fn establish_tunnel(
    tunnel: &Tunnel,
    id: &str,
    password: &str,
    ui_receiver: &mut mpsc::UnboundedReceiver<Data>,
    interface: &impl Interface,
    forward: TcpStream,
    addr: std::net::SocketAddr,
    key: &str,
    token: &str,
    is_rdp: bool,
    remote_host: &str,
    remote_port: i32,
) -> bool {
    let mut forward = Framed::new(forward, BytesCodec::new());
    let mut close_port_forward = false;
    match connect_and_login_mux(id, password, ui_receiver, interface.clone(), Some(&mut forward), key, token, is_rdp, &mut close_port_forward, remote_host, remote_port, Ask::Tunnel).await {
        Ok(Some(outcome)) if outcome.mux => {
            let handle = tunnel.set_muxed(outcome.stream, outcome.kcp, interface.clone());
            if !outcome.local_eof {
                let (socket, prebuf) = take_socket(forward, outcome.prebuf);
                if let Err(e) = handle.open(remote_host, remote_port, socket, prebuf) {
                    log::debug!("cannot open channel for {:?}: {}", addr, e);
                }
            }
        }
        Ok(Some(outcome)) => {
            tunnel.set_legacy();
            if outcome.local_eof {
                log::debug!("legacy peer and local {:?} already gone", addr);
            } else {
                run_legacy(outcome, forward, addr, interface.clone());
            }
        }
        _ if close_port_forward => {
            tunnel.set_failed();
            return true;
        }
        Err(err) => {
            tunnel.set_failed();
            interface.on_establish_connection_error(err.to_string());
        }
        _ => tunnel.set_failed(),
    }
    false
}

/// `connect_and_login` for a mapping that wants the tunnel: the pre-read
/// stops at one window rather than growing without bound, and a local EOF
/// no longer ends the login, since the tunnel may still be wanted. It
/// reports what the peer answered rather than a raw stream, because the
/// caller's next step depends on it. The login itself is the raw pipe's,
/// told to ask for the tunnel.
async fn connect_and_login_mux(
    id: &str,
    password: &str,
    ui_receiver: &mut mpsc::UnboundedReceiver<Data>,
    interface: impl Interface,
    mut forward: Option<&mut Framed<TcpStream, BytesCodec>>,
    key: &str,
    token: &str,
    is_rdp: bool,
    close_port_forward: &mut bool,
    remote_host: &str,
    remote_port: i32,
    ask: Ask,
) -> ResultType<Option<LoginOutcome>> {
    let conn_type = if is_rdp {
        ConnType::RDP
    } else {
        ConnType::PORT_FORWARD
    };
    let ((mut stream, direct, pk, kcp, _stream_type), (feedback, rendezvous_server)) =
        Client::start(id, key, token, conn_type, interface.clone()).await?;
    let mut trust = crate::trusted_devices::client::Session::new(
        &interface.get_lch().read().unwrap(), stream.is_secured(), pk.as_deref())?;
    interface.update_direct(Some(direct));
    if !stream.is_secured() && !crate::common::is_direct_ip_access(id) {
        if !confirm_insecure_connection(&interface, ui_receiver).await {
            *close_port_forward = true;
            return Ok(None);
        }
    }
    let mut buffer = Vec::new();
    let mut local_eof = false;
    let mux;
    let reverse;
    let network;
    let mut received = false;
    let mut challenge = None;
    let mut pending_login = None;

    let _keep_it = hc_connection(feedback, rendezvous_server, token).await;

    loop {
        tokio::select! {
            res = timeout(READ_TIMEOUT, stream.next()) => match res {
                Err(_) => {
                    bail!("Timeout");
                }
                Ok(Some(Ok(bytes))) => {
                    if !received {
                        received = true;
                        interface.update_received(true);
                    }
                    let msg_in = Message::parse_from_bytes(&bytes)?;
                    match msg_in.union {
                        Some(message::Union::Hash(hash)) => {
                            challenge = Some(hash.clone());
                            if !hash_arrived(&interface, password, hash, pending_login.take(), remote_host, remote_port, ask, &mut trust, &mut stream).await {
                                return Ok(None);
                            }
                        }
                        Some(message::Union::LoginResponse(lr)) => match trust.respond(lr, &interface).await.union {
                            Some(login_response::Union::Error(err)) => {
                                if !interface.handle_login_error(&err) {
                                    return Ok(None);
                                }
                            }
                            Some(login_response::Union::PeerInfo(pi)) => {
                                mux = peer_supports_mux(&pi);
                                reverse = pi.features.as_ref().map(|f| f.port_forward_reverse).unwrap_or(false);
                                network = pi.features.as_ref().map(|f| f.private_network).unwrap_or(false);
                                interface.handle_peer_info(pi);
                                break;
                            }
                            _ => {}
                        }
                        Some(message::Union::TestDelay(t)) => {
                            interface.handle_test_delay(t, &mut stream).await;
                        }
                        _ => {}
                    }
                }
                Ok(Some(Err(err))) => {
                    bail!("Connection closed: {}", err);
                }
                _ => {
                    bail!("Reset by the peer");
                }
            },
            d = ui_receiver.recv() => {
                match d {
                    Some(Data::Login(login)) => match &challenge {
                        Some(hash) => login_from_ui(&interface, hash, login, remote_host, remote_port, ask, &mut trust, &mut stream).await,
                        None => pending_login = Some(login),
                    },
                    // The Close is the listener's, which never sees it once the login has
                    // taken it: end the login and have the listener stop.
                    Some(Data::Close) => {
                        *close_port_forward = true;
                        return Ok(None);
                    }
                    Some(Data::Message(msg)) => {
                        let msg = trust.outgoing(msg);
                        allow_err!(stream.send(&msg).await);
                    }
                    _ => {}
                }
            },
            // Stop pulling once the pre-read buffer is a window deep; the
            // rest waits in the kernel until the channel opens. A local EOF
            // no longer aborts the login: the tunnel may still be wanted.
            res = next_local(&mut forward), if !local_eof && buffer.len() < CHANNEL_WINDOW as usize => {
                if let Some(Ok(bytes)) = res {
                    buffer.extend(bytes);
                } else {
                    local_eof = true;
                }
            },
        }
    }
    Ok(Some(LoginOutcome {
        stream,
        kcp,
        mux,
        reverse,
        network,
        prebuf: buffer,
        local_eof,
    }))
}

/// The local connection's next bytes; a login with no local connection never has any.
async fn next_local(
    forward: &mut Option<&mut Framed<TcpStream, BytesCodec>>,
) -> Option<Result<hbb_common::bytes::BytesMut, std::io::Error>> {
    match forward {
        Some(forward) => forward.next().await,
        None => std::future::pending().await,
    }
}

/// SuperRemote (docs/DESIGN.md 3.10): a mapping that runs the other way. The device listens on
/// its own `127.0.0.1:device_port`; each connection there comes up the tunnel as a channel and
/// is connected, on this machine, to `local_host:local_port` - the rule this machine's person
/// made, and the only place a channel can reach. Unlike `listen`, the tunnel is made at once:
/// the device cannot listen before it is there.
pub async fn serve_reverse(
    id: String,
    password: String,
    device_port: i32,
    interface: impl Interface,
    ui_receiver: mpsc::UnboundedReceiver<Data>,
    key: &str,
    token: &str,
    local_host: String,
    local_port: i32,
) -> ResultType<()> {
    let target = reverse_target(&local_host, local_port);
    let mut ui_receiver = ui_receiver;
    loop {
        let mut close = false;
        let outcome = connect_and_login_mux(&id, &password, &mut ui_receiver, interface.clone(), None, key, token, false, &mut close, "", device_port, Ask::Reverse).await;
        let outcome = match outcome {
            Ok(Some(outcome)) => outcome,
            // Closed from the window, or the login was refused and already reported.
            Ok(None) => return Ok(()),
            Err(err) => bail!(err),
        };
        if !outcome.reverse {
            bail!("reverse-forward-unsupported-tip");
        }
        let up = tokio::time::Instant::now();
        let Some(lost) = run_reverse_tunnel(outcome.stream, outcome.kcp, &target, &mut ui_receiver, &interface).await else {
            return Ok(());
        };
        // A tunnel that held is made again; one that fell at once would only fall again.
        if up.elapsed() < REVERSE_HELD {
            bail!(lost);
        }
        log::info!("reverse forward :{} lost ({}), connecting again", device_port, lost);
        tokio::time::sleep(REVERSE_AGAIN_AFTER).await;
    }
}

const REVERSE_HELD: std::time::Duration = std::time::Duration::from_secs(10);
const REVERSE_AGAIN_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// Where a reverse mapping's channels end on this machine.
fn reverse_target(local_host: &str, local_port: i32) -> String {
    let host = local_host.trim();
    format!("{}:{}", if host.is_empty() { "localhost" } else { host }, local_port)
}

/// The controller's end of the tunnel: the only task on the stream. `None` when the window
/// closed it, else why it was lost.
async fn run_reverse_tunnel(
    mut stream: Stream,
    // Drives a KCP stream's UDP I/O; dropping it kills the stream.
    kcp: Option<crate::kcp_stream::KcpStream>,
    target: &str,
    ui_receiver: &mut mpsc::UnboundedReceiver<Data>,
    interface: &impl Interface,
) -> Option<String> {
    use crate::server::port_forward_mux::PortForwardMux;
    crate::port_forward_mux::cap_packet_size(&mut stream);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut mux = PortForwardMux::to_fixed_target(tx, target.to_owned());
    let lost = loop {
        tokio::select! {
            Some((_, msg)) = rx.recv() => {
                if let Err(e) = stream.send(&*msg).await {
                    break Some(format!("send failed: {}", e));
                }
            }
            res = stream.next_timeout(READ_TIMEOUT) => match res {
                Some(Ok(bytes)) => {
                    let Ok(msg) = Message::parse_from_bytes(&bytes) else { continue };
                    match msg.union {
                        Some(message::Union::PortForwardChannel(ch)) => mux.handle(ch, || true),
                        Some(message::Union::TestDelay(t)) => {
                            interface.handle_test_delay(t, &mut stream).await;
                        }
                        Some(message::Union::Misc(misc)) => {
                            if let Some(misc::Union::CloseReason(r)) = misc.union {
                                break Some(format!("closed by the device: {}", r));
                            }
                        }
                        _ => {}
                    }
                }
                Some(Err(e)) => break Some(format!("read failed: {}", e)),
                None => break Some("timeout or reset by the device".to_owned()),
            },
            d = ui_receiver.recv() => match d {
                Some(Data::Close) | None => break None,
                _ => {}
            },
        }
    };
    mux.close_all();
    if lost.is_none() && kcp.is_some() {
        // KCP sends no FIN of its own once its handle is dropped: say so first.
        let mut misc = Misc::new();
        misc.set_close_reason("kcp".to_owned());
        let mut msg = Message::new();
        msg.set_misc(misc);
        let _ = tokio::time::timeout(std::time::Duration::from_millis(30), stream.send(&msg)).await;
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    lost
}

/// SuperRemote (docs/DESIGN.md 3.11): the private network with the device. One connection of
/// its own; `on_state` is told, as JSON, how far the link is: `connecting`, `waiting` (for the
/// device), `asking` (this machine's administrator), `up` with the two addresses.
///
/// A lost link is not made again by itself: making it asks this machine's administrator, and
/// that question is only ever the answer to a person's own action.
pub async fn serve_network(
    id: String,
    password: String,
    interface: impl Interface,
    ui_receiver: mpsc::UnboundedReceiver<Data>,
    key: &str,
    token: &str,
    on_state: impl Fn(String) + Send + Sync,
) -> ResultType<()> {
    let mut ui_receiver = ui_receiver;
    let mut close = false;
    on_state(network_state("connecting", None));
    let outcome = connect_and_login_mux(&id, &password, &mut ui_receiver, interface.clone(), None, key, token, false, &mut close, "", 0, Ask::Network).await;
    let outcome = match outcome {
        Ok(Some(outcome)) => outcome,
        // Closed from the window, or the login was refused and already reported.
        Ok(None) => return Ok(()),
        Err(err) => bail!(err),
    };
    if !outcome.network {
        bail!("private-network-unsupported-tip");
    }
    match run_network(outcome.stream, outcome.kcp, &mut ui_receiver, &interface, &on_state).await {
        None => Ok(()),
        Some(lost) => bail!(lost),
    }
}

/// What the window is told of the link.
fn network_state(state: &str, up: Option<&crate::vnet::Up>) -> String {
    let mut json = serde_json::json!({ "state": state });
    if let Some(up) = up {
        let (local, remote) = sr_vnet::End::Controller.addresses(up.link);
        json["local"] = local.to_string().into();
        json["remote"] = remote.to_string().into();
        json["interface"] = up.interface.clone().into();
    }
    json.to_string()
}

/// Packets of this machine's interface waiting for the connection; a full queue drops the
/// packet, as a network does.
const NETWORK_QUEUE: usize = 512;

/// The controller's end of the link: the only task on the stream. `None` when the window
/// closed it, else why there is no link (any more).
async fn run_network(
    mut stream: Stream,
    // Drives a KCP stream's UDP I/O; dropping it kills the stream.
    kcp: Option<crate::kcp_stream::KcpStream>,
    ui_receiver: &mut mpsc::UnboundedReceiver<Data>,
    interface: &impl Interface,
    on_state: &(impl Fn(String) + Send + Sync),
) -> Option<String> {
    use crate::vnet;
    use virtual_network::Union as V;
    crate::port_forward_mux::cap_packet_size(&mut stream);
    let local = vnet::local_networks();
    if let Err(e) = stream.send(&vnet::hello(&local)).await {
        return Some(format!("send failed: {}", e));
    }
    on_state(network_state("waiting", None));
    let (packets, mut from_interface) = mpsc::channel::<Vec<u8>>(NETWORK_QUEUE);
    let (helper_gone, mut helper_lost) = mpsc::unbounded_channel::<()>();
    let mut up: Option<vnet::Up> = None;
    let mut making: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ResultType<vnet::Up>> + Send>>> = None;
    let lost = loop {
        tokio::select! {
            Some(packet) = from_interface.recv() => {
                if let Err(e) = stream.send(&vnet::packet(packet)).await {
                    break Some(format!("send failed: {}", e));
                }
            }
            made = async { making.as_mut().unwrap().await }, if making.is_some() => {
                making = None;
                match made {
                    Ok(link) => {
                        if let Err(e) = stream.send(&vnet::ready(link.link, &link.interface)).await {
                            break Some(format!("send failed: {}", e));
                        }
                        on_state(network_state("up", Some(&link)));
                        up = Some(link);
                    }
                    Err(e) => {
                        let why = e.to_string();
                        let _ = stream.send(&vnet::error(&why)).await;
                        break Some(why);
                    }
                }
            }
            Some(()) = helper_lost.recv() => break Some("private-network-lost-tip".to_owned()),
            res = stream.next_timeout(READ_TIMEOUT) => match res {
                Some(Ok(bytes)) => {
                    let Ok(msg) = Message::parse_from_bytes(&bytes) else { continue };
                    match msg.union {
                        Some(message::Union::VirtualNetwork(v)) => match v.union {
                            Some(V::Packet(packet)) => {
                                if let Some(up) = up.as_ref() {
                                    up.deliver(&packet);
                                }
                            }
                            // The device's interface is up: now this machine's, once.
                            Some(V::Ready(ready)) if up.is_none() && making.is_none() => {
                                let Some(link) = vnet::link_of(&ready, &local) else {
                                    let _ = stream.send(&vnet::error("private-network-no-range-tip")).await;
                                    break Some("private-network-no-range-tip".to_owned());
                                };
                                on_state(network_state("asking", None));
                                let packets = packets.clone();
                                let helper_gone = helper_gone.clone();
                                making = Some(Box::pin(vnet::bring_up(
                                    link,
                                    sr_vnet::End::Controller,
                                    move |packet| {
                                        packets.try_send(packet).ok();
                                    },
                                    move || {
                                        helper_gone.send(()).ok();
                                    },
                                )));
                            }
                            Some(V::Error(why)) => break Some(why),
                            _ => {}
                        },
                        Some(message::Union::TestDelay(t)) => {
                            interface.handle_test_delay(t, &mut stream).await;
                        }
                        Some(message::Union::Misc(misc)) => {
                            if let Some(misc::Union::CloseReason(r)) = misc.union {
                                break Some(format!("closed by the device: {}", r));
                            }
                        }
                        _ => {}
                    }
                }
                Some(Err(e)) => break Some(format!("read failed: {}", e)),
                None => break Some("timeout or reset by the device".to_owned()),
            },
            d = ui_receiver.recv() => match d {
                Some(Data::Close) | Some(Data::PrivateNetwork(false)) | None => break None,
                _ => {}
            },
        }
    };
    // This machine's interface goes with the link, whoever ended it.
    drop(making);
    drop(up);
    if lost.is_none() && kcp.is_some() {
        // KCP sends no FIN of its own once its handle is dropped: say so first.
        let mut misc = Misc::new();
        misc.set_close_reason("kcp".to_owned());
        let mut msg = Message::new();
        msg.set_misc(misc);
        let _ = tokio::time::timeout(std::time::Duration::from_millis(30), stream.send(&msg)).await;
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
    lost
}

/// Today's raw pipe, for peers without multiplexing.
fn run_legacy(
    outcome: LoginOutcome,
    forward: Framed<TcpStream, BytesCodec>,
    addr: std::net::SocketAddr,
    interface: impl Interface,
) {
    let mut stream = outcome.stream;
    let prebuf = outcome.prebuf;
    let kcp = outcome.kcp;
    tokio::spawn(async move {
        let _kcp = kcp;
        stream.set_raw();
        if !prebuf.is_empty() {
            allow_err!(stream.send_bytes(prebuf.into()).await);
        }
        if let Err(err) = run_forward(forward, stream).await {
            interface.msgbox("error", "Error", &err.to_string(), "");
        }
        log::info!("connection from {:?} closed", addr);
    });
}

struct LoginOutcome {
    stream: Stream,
    // Drives a KCP stream's UDP I/O; dropping it kills the stream.
    kcp: Option<crate::kcp_stream::KcpStream>,
    mux: bool,
    /// SuperRemote: the device listens for this tunnel (docs/DESIGN.md 3.10).
    reverse: bool,
    /// SuperRemote: the device makes a private network on this connection (3.11).
    network: bool,
    prebuf: Vec<u8>,
    local_eof: bool,
}

fn peer_supports_mux(pi: &PeerInfo) -> bool {
    pi.features.as_ref().map(|f| f.port_forward_mux).unwrap_or(false)
}

/// `into_inner()` would drop bytes the codec pulled but never yielded.
fn take_socket(forward: Framed<TcpStream, BytesCodec>, mut prebuf: Vec<u8>) -> (TcpStream, Vec<u8>) {
    let parts = forward.into_parts();
    prebuf.extend_from_slice(&parts.read_buf);
    (parts.io, prebuf)
}

/// The controlling side's `enable-port-forward-mux`: on unless set to `N`.
pub fn mux_enabled() -> bool {
    use hbb_common::config::{option2bool, LocalConfig};
    use base::config::keys;
    option2bool(
        keys::OPTION_ENABLE_PORT_FORWARD_MUX,
        &LocalConfig::get_option(keys::OPTION_ENABLE_PORT_FORWARD_MUX),
    )
}

/// The port-forward window's last step, called right before its io_loop
/// returns (`ui_session_interface.rs`).
///
/// Why wait 100ms: that io_loop runs on a current_thread runtime that is
/// dropped the moment it returns, and every task still on it (the mappings,
/// their tunnels) is dropped with it, never polled again. A KCP tunnel tells
/// its peer it is closing from its own task,
/// `port_forward_mux::send_kcp_close_reason`: a send bounded by 30ms, then a
/// 30ms flush, because KCP only queues the message and its FIN dies with the
/// KCP handle. Without this wait that never runs, and the peer holds the
/// connection until its own timeout. 100ms is those 60ms plus room for the
/// listeners to act on the Close; it is a bound, not a measurement, and
/// missing it is no worse than not waiting. Which mappings ran over KCP is
/// not known there, so every port-forward window waits; waiting on the tasks
/// themselves instead would mean keeping all their handles.
pub async fn wait_for_tunnel_close_reasons() {
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
}

async fn run_forward(forward: Framed<TcpStream, BytesCodec>, stream: Stream) -> ResultType<()> {
    log::info!("new port forwarding connection started");
    let mut forward = forward;
    let mut stream = stream;
    loop {
        tokio::select! {
            res = forward.next() => {
                if let Some(Ok(bytes)) = res {
                    allow_err!(stream.send_bytes(bytes.into()).await);
                } else {
                    break;
                }
            },
            res = stream.next() => {
                if let Some(Ok(bytes)) = res {
                    allow_err!(forward.send(bytes).await);
                } else {
                    break;
                }
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod login_tests {
    use super::*;
    use async_trait::async_trait;
    use hbb_common::{
        tcp::FramedStream,
        tokio::time::{sleep, Duration},
    };
    use sha2::{Digest, Sha256};

    /// A window's interface over its shared handler. `handle_hash` can pause
    /// before building the login, where the real one looks passwords up.
    #[derive(Clone)]
    struct Ui {
        lc: Arc<RwLock<LoginConfigHandler>>,
        pause: Duration,
    }

    #[async_trait]
    impl Interface for Ui {
        fn send(&self, _data: Data) {}
        fn msgbox(&self, _msgtype: &str, _title: &str, _text: &str, _link: &str) {}
        fn handle_login_error(&self, _err: &str) -> bool {
            false
        }
        fn handle_peer_info(&self, _pi: PeerInfo) {}
        fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}
        async fn handle_hash(&self, pass: &str, hash: Hash, trust: &mut crate::trusted_devices::client::Session, peer: &mut Stream) -> bool {
            sleep(self.pause).await;
            crate::client::handle_hash(self.lc.clone(), pass, hash, self, trust, peer).await
        }
        async fn handle_login_from_ui(
            &self,
            os_username: String,
            os_password: String,
            password: String,
            remember: bool,
            trust: &mut crate::trusted_devices::client::Session,
            peer: &mut Stream,
        ) {
            crate::client::handle_login_from_ui(
                self.lc.clone(),
                os_username,
                os_password,
                password,
                remember,
                trust,
                peer,
            )
            .await.unwrap();
        }
        async fn handle_test_delay(&self, _t: TestDelay, _peer: &mut Stream) {}
        fn get_lch(&self) -> Arc<RwLock<LoginConfigHandler>> {
            self.lc.clone()
        }
    }

    fn window() -> Ui {
        let mut lc = LoginConfigHandler::default();
        lc.conn_type = ConnType::PORT_FORWARD;
        Ui {
            lc: Arc::new(RwLock::new(lc)),
            pause: Duration::ZERO,
        }
    }

    /// (our end, the peer's end) of one connection.
    async fn loopback() -> (Stream, Stream) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        let client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (server, _) = l.accept().await.unwrap();
        (
            Stream::Tcp(FramedStream::from(client, addr)),
            Stream::Tcp(FramedStream::from(server, addr)),
        )
    }

    async fn login_at(peer: &mut Stream) -> LoginRequest {
        let bytes = peer.next().await.unwrap().unwrap();
        Message::parse_from_bytes(&bytes)
            .unwrap()
            .login_request()
            .clone()
    }

    fn target(lr: &LoginRequest) -> (String, i32) {
        (lr.port_forward().host.clone(), lr.port_forward().port)
    }

    fn hash(challenge: &str) -> Hash {
        Hash {
            salt: "salt".to_owned(),
            challenge: challenge.to_owned(),
            ..Default::default()
        }
    }

    /// What the peer expects for password `pw` under `hash(challenge)`.
    fn digest(challenge: &str) -> Vec<u8> {
        let mut h = Sha256::new();
        h.update("pw");
        h.update("salt");
        let salted = h.finalize();
        let mut h2 = Sha256::new();
        h2.update(&salted[..]);
        h2.update(challenge);
        h2.finalize()[..].to_vec()
    }

    #[test]
    fn mappings_logging_in_at_once_each_carry_their_own_target() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut ui = window();
            ui.pause = Duration::from_millis(50);
            let (mut a, mut a_peer) = loopback().await;
            let (mut b, mut b_peer) = loopback().await;
            let (mut a_trust, mut b_trust) = Default::default();
            tokio::join!(
                login_with_hash(&ui, "pw", hash("a"), "a", 1, false, &mut a_trust, &mut a),
                login_with_hash(&ui, "pw", hash("b"), "b", 2, false, &mut b_trust, &mut b),
            );
            assert_eq!(target(&login_at(&mut a_peer).await), ("a".to_owned(), 1));
            assert_eq!(target(&login_at(&mut b_peer).await), ("b".to_owned(), 2));
        });
    }

    #[test]
    fn a_mapping_answers_the_prompt_with_its_own_challenge() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ui = window();
            let (mut a, mut a_peer) = loopback().await;
            let (mut b, mut b_peer) = loopback().await;
            // A's hash arrived last, so it is the one the handler holds.
            assert!(login_with_hash(&ui, "pw", hash("a"), "a", 1, false, &mut Default::default(), &mut a).await);
            login_at(&mut a_peer).await;
            let typed = (String::new(), String::new(), "pw".to_owned(), false);
            login_from_ui(&ui, &hash("b"), typed, "b", 2, false, &mut Default::default(), &mut b).await;
            let lr = login_at(&mut b_peer).await;
            assert_eq!(lr.password, digest("b"));
            assert_eq!(target(&lr), ("b".to_owned(), 2));
        });
    }

    #[test]
    fn a_probing_login_asks_for_the_tunnel() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ui = window();
            let (mut a, mut a_peer) = loopback().await;
            assert!(login_with_hash(&ui, "pw", hash("a"), "a", 1, true, &mut Default::default(), &mut a).await);
            assert!(login_at(&mut a_peer).await.port_forward().multiplex);
        });
    }

    /// SuperRemote (docs/DESIGN.md 3.10): a reverse mapping's login names the device's port
    /// and nothing of this machine, and the logins after it ask for nothing of the kind.
    #[test]
    fn a_reverse_login_names_only_the_devices_port() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ui = window();
            let (mut a, mut a_peer) = loopback().await;
            assert!(login_with_hash(&ui, "pw", hash("a"), "", 8080, Ask::Reverse, &mut Default::default(), &mut a).await);
            let lr = login_at(&mut a_peer).await;
            assert!(lr.port_forward().reverse);
            assert!(lr.port_forward().multiplex);
            assert_eq!(target(&lr), ("".to_owned(), 8080));
            let (mut b, mut b_peer) = loopback().await;
            assert!(login_with_hash(&ui, "pw", hash("b"), "b", 2, true, &mut Default::default(), &mut b).await);
            let lr = login_at(&mut b_peer).await;
            assert!(!lr.port_forward().reverse);
            assert!(lr.port_forward().multiplex);
            assert_eq!(reverse_target("", 3000), "localhost:3000");
            assert_eq!(reverse_target(" 10.0.0.5 ", 22), "10.0.0.5:22");
        });
    }
}
