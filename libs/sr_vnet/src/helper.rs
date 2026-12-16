//! The privileged side of a link: the process that owns the virtual interface.
//!
//! Making an interface needs root or an administrator; the process that carries the session
//! has neither. So the interface lives in a helper - the same program started with
//! `--vnet-helper <file>` as root - which connects to the loopback port the unprivileged
//! process listens on, proves it is the one that process started (the token of the file),
//! makes the interface and then only moves packets: interface to connection, connection to
//! interface. It ends, and the interface with it, when the connection does.
//!
//! The helper is asked by a process with fewer rights than it has, so it decides nothing from
//! what it is told beyond which link of the fixed range to make (`Link::from_addresses`).

use crate::{frame, End, Link, MAX_PACKET};
use serde::{Deserialize, Serialize};
use std::{io, net::Ipv4Addr, path::Path};

/// What the unprivileged process writes for the helper it starts: a file of the user's own,
/// readable by no one else, or - where a root service starts the helper - its standard input.
/// The helper only reads it: a file named to a process with more rights is never removed or
/// changed by it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Config {
    /// The loopback port the helper connects to.
    pub port: u16,
    /// 32 random bytes in hex: sent first on the connection.
    pub token: String,
    pub controller: Ipv4Addr,
    pub device: Ipv4Addr,
    /// True on the device.
    pub device_end: bool,
}

impl Config {
    pub fn link(&self) -> Option<Link> {
        Link::from_addresses(self.controller, self.device)
    }

    pub fn end(&self) -> End {
        if self.device_end {
            End::Device
        } else {
            End::Controller
        }
    }

    /// Nothing that is not a link of the range, and no port that is not one.
    pub fn check(&self) -> io::Result<Link> {
        let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, what.to_owned());
        if self.port == 0 {
            return Err(bad("no port"));
        }
        if self.token.len() != 64 || !self.token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad("no token"));
        }
        self.link().ok_or_else(|| bad("not a link of the private range"))
    }
}

/// The first line the helper sends is the token; the second, once the interface is there,
/// `ok <interface name>` - or `error <why>` and nothing after it.
pub const OK: &str = "ok ";
pub const ERROR: &str = "error ";
pub const LINE_MAX: usize = 512;

/// The argument that means "the configuration is one line on standard input".
pub const STDIN: &str = "-";
/// A configuration is a few hundred bytes; nothing longer is read.
const CONFIG_MAX: u64 = 4096;

impl Config {
    pub fn parse(text: &str) -> io::Result<Config> {
        let config: Config = serde_json::from_str(text.trim())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not a private network configuration"))?;
        config.check()?;
        Ok(config)
    }

    /// From the file `source` names, or from standard input when it is `STDIN`.
    pub fn read(source: &str) -> io::Result<Config> {
        use std::io::Read;
        let mut text = String::new();
        if source == STDIN {
            std::io::stdin().take(CONFIG_MAX).read_to_string(&mut text)?;
        } else {
            std::fs::File::open(Path::new(source))?.take(CONFIG_MAX).read_to_string(&mut text)?;
        }
        Config::parse(&text)
    }
}

/// The helper's whole life.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub async fn run(config: Config) -> io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let link = config.check()?;
    // The connection first: a helper whose process is gone makes no interface.
    let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, config.port)).await?;
    stream.set_nodelay(true).ok();
    stream.write_all(format!("{}\n", config.token).as_bytes()).await?;
    let (local, peer) = config.end().addresses(link);
    let device = match device::open(local, peer) {
        Ok(device) => device,
        Err(e) => {
            let why = e.to_string().replace('\n', " ");
            let _ = stream.write_all(format!("{ERROR}{why}\n").as_bytes()).await;
            return Err(e);
        }
    };
    let name = device.name().unwrap_or_default();
    stream.write_all(format!("{OK}{name}\n").as_bytes()).await?;
    log::info!("private network interface {} up: {} <-> {}", name, local, peer);
    #[cfg(target_os = "windows")]
    device::mark_private(&name);
    relay(device, stream).await
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub async fn run(_config: Config) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "no private network on this system"))
}

/// Packets both ways until either side ends. A packet the interface will not take is dropped:
/// it is the interface's answer to that packet, not the end of the link.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
async fn relay(device: tun_rs::AsyncDevice, stream: tokio::net::TcpStream) -> io::Result<()> {
    let device = std::sync::Arc::new(device);
    let (mut from_parent, mut to_parent) = stream.into_split();
    let out = {
        let device = device.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_PACKET];
            loop {
                let n = device.recv(&mut buf).await?;
                if n == 0 || n > MAX_PACKET {
                    continue;
                }
                frame::write(&mut to_parent, &buf[..n]).await?;
            }
            #[allow(unreachable_code)]
            io::Result::Ok(())
        })
    };
    let result = async {
        let mut buf = Vec::with_capacity(MAX_PACKET);
        while let Some(n) = frame::read(&mut from_parent, &mut buf).await? {
            if let Err(e) = device.send(&buf[..n]).await {
                log::debug!("private network packet not taken by the interface: {}", e);
            }
        }
        io::Result::Ok(())
    }
    .await;
    out.abort();
    result
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod device {
    use crate::{MTU, PREFIX};
    use std::{io, net::Ipv4Addr};
    use tun_rs::{AsyncDevice, DeviceBuilder};

    /// The interface of one end: its address, the other end as its peer, the link's range
    /// routed to it by the system because it is the interface's own network.
    pub fn open(local: Ipv4Addr, peer: Ipv4Addr) -> io::Result<AsyncDevice> {
        let builder = DeviceBuilder::new().mtu(MTU);
        #[cfg(target_os = "macos")]
        let builder = builder.ipv4(local, PREFIX, Some(peer));
        #[cfg(target_os = "linux")]
        let builder = {
            let _ = peer;
            builder.name(name(local)).ipv4(local, PREFIX, None)
        };
        #[cfg(target_os = "windows")]
        let builder = {
            let _ = peer;
            let builder = builder.name(name(local)).ipv4(local, PREFIX, None);
            match wintun() {
                Some(file) => builder.wintun_file(file),
                None => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "wintun.dll is not beside the program",
                    ))
                }
            }
        };
        builder.build_async()
    }

    /// One name per link, so a second link of the machine does not take the first's.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn name(local: Ipv4Addr) -> String {
        let o = local.octets();
        if cfg!(target_os = "windows") {
            format!("SuperRemote {}.{}", o[2], o[3])
        } else {
            // At most 15 characters on Linux.
            format!("srnet{}x{}", o[2], o[3])
        }
    }

    /// Windows puts a new interface in the Public category, where firewall rules for private
    /// networks (OpenSSH's, file sharing, ...) do not apply. The link joins two machines whose
    /// owners both accepted it, so it is put in the Private category, as a home network is
    /// (docs/DESIGN.md 3.11). Windows names the interface's network a few seconds after it is up,
    /// so this tries for half a minute in a thread of its own; a failure leaves it Public.
    #[cfg(target_os = "windows")]
    pub fn mark_private(name: &str) {
        // The name is ours ("SuperRemote <n>.<n>"); anything else is never put in a command.
        if !name.starts_with("SuperRemote ")
            || !name["SuperRemote ".len()..].chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return;
        }
        let command = format!(
            "Set-NetConnectionProfile -InterfaceAlias '{name}' -NetworkCategory Private -ErrorAction Stop"
        );
        let name = name.to_owned();
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let powershell = std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| "C:\\Windows".into())
                .join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
            for _ in 0..30 {
                let done = std::process::Command::new(&powershell)
                    .args(["-NoProfile", "-NonInteractive", "-Command", &command])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                if done {
                    log::info!("private network interface {} in the Private category", name);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            log::warn!("private network interface {} left in the Public category", name);
        });
    }

    /// Wintun's library, only from the program's own folder: never from the search path, where
    /// another program could have put one.
    #[cfg(target_os = "windows")]
    fn wintun() -> Option<String> {
        let file = std::env::current_exe().ok()?.parent()?.join("wintun.dll");
        file.is_file().then(|| file.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            port: 50000,
            token: "ab".repeat(32),
            controller: "10.213.3.9".parse().unwrap(),
            device: "10.213.3.10".parse().unwrap(),
            device_end: false,
        }
    }

    #[test]
    fn the_helper_makes_only_a_link_of_the_range() {
        assert!(config().check().is_ok());
        assert_eq!(config().end(), End::Controller);
        let other_network = Config {
            controller: "192.168.1.1".parse().unwrap(),
            device: "192.168.1.2".parse().unwrap(),
            ..config()
        };
        assert!(other_network.check().is_err());
        // The message of a refusal says nothing of what was read.
        assert_eq!(
            Config::parse("root:x:0:0:secret").err().unwrap().to_string(),
            "not a private network configuration"
        );
        assert!(Config { port: 0, ..config() }.check().is_err());
        assert!(Config { token: "xyz".into(), ..config() }.check().is_err());
        assert!(Config { token: "g".repeat(64), ..config() }.check().is_err());
        let text = serde_json::to_string(&config()).unwrap();
        assert_eq!(Config::parse(&format!("{text}\n")).unwrap(), config());
        assert!(Config::parse(&serde_json::to_string(&other_network).unwrap()).is_err());
        assert!(Config::parse("root:x:0:0").is_err());
    }
}
