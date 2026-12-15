//! SuperRemote (docs/DESIGN.md 3.11): the private network of a connection.
//!
//! A connection that logged in with `PortForward.network` carries the IP packets of a link
//! between the two machines: each has a virtual interface with one address of a /30, and what
//! one interface is given comes out of the other. Programs of either machine then reach the
//! other by its address - any port, either direction - while the connection lasts.
//!
//! The interface belongs to a privileged helper (`sr_vnet::helper`), the same program started
//! with `HELPER_ARG`. This module is the session's side: it chooses the link, starts the
//! helper with the rights the machine offers, and moves packets between the helper's loopback
//! connection and the session.

use base::message_proto::*;
use hbb_common::{
    bail, log,
    tokio::{self, sync::mpsc},
    ResultType,
};
use sr_vnet::{frame, helper, End, Link, Pending, MAX_PACKET};
use std::{net::Ipv4Addr, time::Duration};

pub const HELPER_ARG: &str = "--vnet-helper";

/// How long a machine's person has to allow the helper: an administrator's password is asked.
const HELPER_WAIT_ASKED: Duration = Duration::from_secs(120);
/// How long a helper that nobody has to allow may take to start.
const HELPER_WAIT: Duration = Duration::from_secs(20);
/// Packets waiting for the interface. A full queue drops the packet, as a network does.
const QUEUE: usize = 512;
/// A machine names at most this many networks; more are not read.
const NETWORKS_MAX: usize = 256;

/// The IPv4 networks this machine is on.
pub fn local_networks() -> Vec<(Ipv4Addr, u8)> {
    default_net::get_interfaces()
        .into_iter()
        .flat_map(|i| i.ipv4.into_iter().map(|n| (n.addr, n.prefix_len)))
        .filter(|(a, _)| !a.is_unspecified())
        .take(NETWORKS_MAX)
        .collect()
}

fn message(union: virtual_network::Union) -> Message {
    let mut msg = Message::new();
    msg.set_virtual_network(VirtualNetwork {
        union: Some(union),
        ..Default::default()
    });
    msg
}

pub fn hello(networks: &[(Ipv4Addr, u8)]) -> Message {
    message(virtual_network::Union::Hello(virtual_network::Hello {
        networks: networks
            .iter()
            .map(|(a, p)| virtual_network::Net {
                address: u32::from(*a),
                prefix: *p as u32,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }))
}

pub fn networks_of(hello: &virtual_network::Hello) -> Vec<(Ipv4Addr, u8)> {
    hello
        .networks
        .iter()
        .take(NETWORKS_MAX)
        .map(|n| (Ipv4Addr::from(n.address), n.prefix.min(32) as u8))
        .collect()
}

pub fn ready(link: Link, interface: &str) -> Message {
    message(virtual_network::Union::Ready(virtual_network::Ready {
        controller: u32::from(link.controller),
        device: u32::from(link.device),
        interface: interface.to_owned(),
        ..Default::default()
    }))
}

pub fn error(why: &str) -> Message {
    message(virtual_network::Union::Error(why.to_owned()))
}

pub fn packet(bytes: Vec<u8>) -> Message {
    message(virtual_network::Union::Packet(bytes.into()))
}

/// The link a `ready` names, if it is one and this machine can take it: the other machine
/// chose it knowing only the networks it was told of.
pub fn link_of(ready: &virtual_network::Ready, local: &[(Ipv4Addr, u8)]) -> Option<Link> {
    let link = Link::from_addresses(Ipv4Addr::from(ready.controller), Ipv4Addr::from(ready.device))?;
    (!sr_vnet::conflicts(link, local)).then_some(link)
}

/// The device's choice: the first link of its ID that neither machine's networks cover.
pub fn choose(device_id: &str, own: &[(Ipv4Addr, u8)], theirs: &[(Ipv4Addr, u8)]) -> Option<Link> {
    let all: Vec<_> = own.iter().chain(theirs.iter()).cloned().collect();
    sr_vnet::first_free(device_id, &all)
}

/// A link that is up on this machine. Dropping it ends the helper, and the interface with it.
pub struct Up {
    pub interface: String,
    pub link: Link,
    to_helper: mpsc::Sender<Vec<u8>>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Up {
    /// A packet from the other machine, for this machine's interface.
    pub fn deliver(&self, packet: &[u8]) {
        if !packet.is_empty() && packet.len() <= MAX_PACKET {
            self.to_helper.try_send(packet.to_vec()).ok();
        }
    }
}

impl Drop for Up {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Makes this machine's end of `link`. `on_packet` is given each packet the interface sends;
/// `lost` is told once when the helper is gone.
pub async fn bring_up(
    link: Link,
    end: End,
    on_packet: impl Fn(Vec<u8>) + Send + 'static,
    lost: impl FnOnce() + Send + 'static,
) -> ResultType<Up> {
    let dir = helper_dir()?;
    let pending = Pending::prepare(&dir, link, end).await?;
    let path = pending.config_path().to_string_lossy().to_string();
    let config = std::fs::read_to_string(pending.config_path())?;
    let (asked, mut failed) = launch(end, path, config).await?;
    let wait = if asked { HELPER_WAIT_ASKED } else { HELPER_WAIT };
    let up = tokio::select! {
        up = pending.accept(wait) => match up {
            Ok(up) => up,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => bail!("private-network-helper-tip"),
            Err(e) => bail!("{}", e),
        },
        why = &mut failed => bail!(why.unwrap_or_else(|_| "private-network-helper-tip".to_owned())),
    };
    let (mut from_helper, mut to_helper_stream) = up.stream.into_split();
    let (to_helper, mut queue) = mpsc::channel::<Vec<u8>>(QUEUE);
    let reader = tokio::spawn(async move {
        let mut buf = Vec::with_capacity(MAX_PACKET);
        while let Ok(Some(n)) = frame::read(&mut from_helper, &mut buf).await {
            on_packet(buf[..n].to_vec());
        }
        lost();
    });
    let writer = tokio::spawn(async move {
        while let Some(packet) = queue.recv().await {
            if frame::write(&mut to_helper_stream, &packet).await.is_err() {
                break;
            }
        }
    });
    log::info!("private network up on {}: {:?}", up.interface, link);
    Ok(Up {
        interface: up.interface,
        link,
        to_helper,
        tasks: vec![reader, writer],
    })
}

/// Where the helper's file is written: a directory only this user reads. On macOS the helper
/// is started through a shell line, so the path must be one without spaces - the user's own
/// temporary directory is.
fn helper_dir() -> ResultType<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let dir = std::env::temp_dir();
    #[cfg(not(target_os = "macos"))]
    let dir = match hbb_common::config::Config::path("vnet").parent() {
        Some(dir) => dir.to_owned(),
        None => std::env::temp_dir(),
    };
    std::fs::create_dir_all(&dir).ok();
    Ok(dir)
}

/// Starts the helper with the rights this machine offers. Returns whether a person is asked,
/// and a channel that says why the start failed, if it does.
///
/// - This process is root or SYSTEM (an installed device on Windows, a login screen): the
///   helper is its child.
/// - A device on macOS or Linux: the installed root service starts it (`ipc::Data::VnetHelper`).
/// - A controller: the system's own question for an administrator (`platform::elevate`).
async fn launch(
    end: End,
    path: String,
    config: String,
) -> ResultType<(bool, tokio::sync::oneshot::Receiver<String>)> {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    if crate::platform::is_root() {
        spawn_helper(&config)?;
        // Nothing to report later: the helper's own answer comes on its connection.
        std::mem::forget(tx);
        return Ok((false, rx));
    }
    if end == End::Device {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let mut service = match crate::ipc::connect(1000, crate::POSTFIX_SERVICE).await {
                Ok(service) => service,
                Err(_) => bail!("private-network-install-tip"),
            };
            service.send(&crate::ipc::Data::VnetHelper(config)).await?;
            std::mem::forget(tx);
            return Ok((false, rx));
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (&path, &config);
            bail!("private-network-install-tip");
        }
    }
    let _ = &config;
    std::thread::spawn(move || {
        // On macOS and Linux this returns when the helper ends; on Windows as soon as the
        // question was answered.
        #[cfg(target_os = "macos")]
        let allowed = {
            if path.chars().any(|c| c.is_whitespace() || "\"'\\$`;&|<>()".contains(c)) {
                Ok(false)
            } else {
                let prompt = crate::lang::translate("private-network-admin-tip".to_owned()).replace('"', "'");
                crate::platform::elevate(vec![HELPER_ARG, &path], &prompt)
            }
        };
        #[cfg(target_os = "linux")]
        let allowed = crate::platform::elevate(vec![HELPER_ARG, &path]);
        #[cfg(target_os = "windows")]
        let allowed = crate::platform::elevate(&format!("{} \"{}\"", HELPER_ARG, path));
        match allowed {
            Ok(true) if cfg!(target_os = "windows") => std::mem::forget(tx),
            _ => {
                tx.send("private-network-refused-tip".to_owned()).ok();
            }
        }
    });
    Ok((true, rx))
}

/// The helper as a child of this - privileged - process, its configuration on standard input.
/// Refused unless it is a link of the private range: this may run as root at the word of a
/// process that is not.
pub fn spawn_helper(config: &str) -> ResultType<()> {
    use std::io::Write;
    helper::Config::parse(config)?;
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .arg(HELPER_ARG)
        .arg(helper::STDIN)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(config.trim().as_bytes())?;
    }
    std::thread::spawn(move || {
        child.wait().ok();
    });
    Ok(())
}

/// `superremote --vnet-helper <file | ->`: the helper's process.
pub fn helper_main(source: Option<&String>) {
    let Some(source) = source else {
        log::error!("private network helper: no configuration");
        return;
    };
    let config = match helper::Config::read(source) {
        Ok(config) => config,
        Err(e) => {
            log::error!("private network helper: {}", e);
            return;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            log::error!("private network helper: {}", e);
            return;
        }
    };
    match runtime.block_on(helper::run(config)) {
        Ok(()) => log::info!("private network helper: link closed"),
        Err(e) => log::error!("private network helper: {}", e),
    }
}

/// The device's end of a connection's private network.
pub struct DeviceEnd {
    up: std::sync::Arc<std::sync::Mutex<Option<Up>>>,
    task: tokio::task::JoinHandle<()>,
}

impl DeviceEnd {
    /// Answers the controller's `hello`: chooses the link, makes this machine's interface and
    /// says `ready` - or why not. `send` puts a message on the connection.
    pub fn start(
        hello: &virtual_network::Hello,
        device_id: String,
        send: impl Fn(Message) + Send + Sync + Clone + 'static,
    ) -> DeviceEnd {
        let theirs = networks_of(hello);
        let up = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = up.clone();
        let task = tokio::spawn(async move {
            let Some(link) = choose(&device_id, &local_networks(), &theirs) else {
                send(error("private-network-no-range-tip"));
                return;
            };
            let out = send.clone();
            let gone = send.clone();
            match bring_up(
                link,
                End::Device,
                move |p| out(packet(p)),
                move || gone(error("private-network-lost-tip")),
            )
            .await
            {
                Ok(up) => {
                    send(ready(link, &up.interface));
                    *slot.lock().unwrap() = Some(up);
                }
                Err(e) => {
                    log::warn!("private network not made on this device: {}", e);
                    send(error(&e.to_string()));
                }
            }
        });
        DeviceEnd { up, task }
    }

    pub fn deliver(&self, packet: &[u8]) {
        if let Some(up) = self.up.lock().unwrap().as_ref() {
            up.deliver(packet);
        }
    }
}

impl Drop for DeviceEnd {
    fn drop(&mut self) {
        self.task.abort();
        self.up.lock().unwrap().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn a_hello_carries_the_machines_networks() {
        let nets = vec![(a("192.168.1.20"), 24), (a("10.0.0.5"), 8)];
        let msg = hello(&nets);
        let Some(message::Union::VirtualNetwork(v)) = msg.union else { panic!() };
        let Some(virtual_network::Union::Hello(h)) = v.union else { panic!() };
        assert_eq!(networks_of(&h), nets);
        // A prefix no address has is read as the narrowest, never trusted as a shift.
        let mut wide = h.clone();
        wide.networks[0].prefix = 4000;
        assert_eq!(networks_of(&wide)[0], (a("192.168.1.20"), 32));
        let many = virtual_network::Hello {
            networks: vec![h.networks[0].clone(); NETWORKS_MAX + 50],
            ..Default::default()
        };
        assert_eq!(networks_of(&many).len(), NETWORKS_MAX);
    }

    #[test]
    fn the_device_avoids_both_machines_networks() {
        let id = "123456789";
        let all = sr_vnet::choices(id);
        assert_eq!(choose(id, &[], &[]), Some(all[0]));
        // The controller is on the first choice, the device on the second.
        assert_eq!(choose(id, &[(all[1].controller, 30)], &[(all[0].device, 30)]), Some(all[2]));
        assert_eq!(choose(id, &[], &[(a("10.1.2.3"), 8)]), None);
    }

    #[test]
    fn a_ready_is_taken_only_for_a_free_link_of_the_range() {
        let link = Link::number(77);
        let Some(message::Union::VirtualNetwork(v)) = ready(link, "utun5").union else { panic!() };
        let Some(virtual_network::Union::Ready(r)) = v.union else { panic!() };
        assert_eq!(r.interface, "utun5");
        assert_eq!(link_of(&r, &[(a("192.168.1.20"), 24)]), Some(link));
        // A range this machine is on, although the device was told so.
        assert_eq!(link_of(&r, &[(link.controller, 24)]), None);
        // Addresses of another network: a device cannot make the controller take them.
        let other = virtual_network::Ready {
            controller: u32::from(a("192.168.1.1")),
            device: u32::from(a("192.168.1.2")),
            ..Default::default()
        };
        assert_eq!(link_of(&other, &[]), None);
    }

    #[test]
    fn a_helper_is_started_only_for_a_link_of_the_range() {
        let config = r#"{"port":9,"token":"x","controller":"192.168.1.1","device":"192.168.1.2","device_end":true}"#;
        assert!(spawn_helper(config).is_err());
        assert!(spawn_helper("/etc/passwd").is_err());
    }

    /// Both ends of a link on this machine's loopback, with a stand-in for the helper: what
    /// the device's interface sends reaches the controller's, through the messages.
    #[tokio::test]
    async fn packets_go_from_one_interface_to_the_other_as_messages() {
        use tokio::io::AsyncWriteExt;
        let dir = std::env::temp_dir().join(format!("sr-vnet-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = Link::number(9);
        let pending = Pending::prepare(&dir, link, End::Device).await.unwrap();
        let config = helper::Config::read(pending.config_path().to_str().unwrap()).unwrap();
        let stand_in = tokio::spawn(async move {
            let mut s = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, config.port)).await.unwrap();
            s.write_all(format!("{}\nok test0\n", config.token).as_bytes()).await.unwrap();
            frame::write(&mut s, &[0x45, 1, 2, 3]).await.unwrap();
            let mut buf = Vec::new();
            let n = frame::read(&mut s, &mut buf).await.unwrap().unwrap();
            buf[..n].to_vec()
        });
        let accepted = pending.accept(Duration::from_secs(5)).await.unwrap();
        assert_eq!(accepted.interface, "test0");
        // The same tasks `bring_up` makes, on the accepted connection.
        let (mut from_helper, mut to_helper) = accepted.stream.into_split();
        let mut buf = Vec::new();
        let n = frame::read(&mut from_helper, &mut buf).await.unwrap().unwrap();
        let Some(message::Union::VirtualNetwork(v)) = packet(buf[..n].to_vec()).union else { panic!() };
        let Some(virtual_network::Union::Packet(bytes)) = v.union else { panic!() };
        assert_eq!(&bytes[..], &[0x45, 1, 2, 3]);
        frame::write(&mut to_helper, &[0x45, 9]).await.unwrap();
        assert_eq!(stand_in.await.unwrap(), [0x45, 9]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
