// SuperRemote (docs/DESIGN.md 3.10): the device's end of a mapping that runs the other way.
// The device listens on its own loopback port and opens a channel of the tunnel for every
// connection there; the controller connects each channel to the target of its own rule.
use super::connection::Sender;
use base::message_proto::PortForwardChannel;

/// The ports a controller may have the device listen on: none of the well-known ones, which
/// the device's own services expect to find free or already hold.
pub const MIN_PORT: i32 = 1024;
pub const MAX_PORT: i32 = 65535;

pub fn valid_port(port: i32) -> bool {
    (MIN_PORT..=MAX_PORT).contains(&port)
}

/// What the connection manager and the audit show for such a tunnel.
pub fn describe(port: i32) -> String {
    format!("listen 127.0.0.1:{}", port)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod listening {
    use super::*;
    use crate::port_forward_mux::{FrameSink, TunnelHandle};
    use hbb_common::{
        log,
        tokio::{self, net::TcpListener, task::JoinHandle},
    };
    use std::sync::Arc;

    pub struct ReverseForward {
        handle: Arc<TunnelHandle>,
        accept: JoinHandle<()>,
    }

    impl ReverseForward {
        /// Loopback only: the port is for programs on the device, not for its network.
        pub async fn listen(tx: Sender, port: i32) -> std::io::Result<Self> {
            if !valid_port(port) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "port out of range",
                ));
            }
            let listener = TcpListener::bind(("127.0.0.1", port as u16)).await?;
            let handle = TunnelHandle::over(FrameSink::Direct(tx));
            let opener = handle.clone();
            let accept = tokio::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((socket, addr)) => {
                            if let Err(e) = opener.open("", port, socket, Vec::new()) {
                                log::debug!("reverse forward :{} refused {:?}: {}", port, addr, e);
                            }
                        }
                        Err(e) => {
                            log::warn!("reverse forward :{} stopped accepting: {}", port, e);
                            break;
                        }
                    }
                }
            });
            Ok(Self { handle, accept })
        }

        pub fn on_frame(&self, ch: PortForwardChannel) {
            if let Some(refused) = self.handle.on_frame(ch) {
                log::info!("reverse forward channel refused by the controller: {}", refused);
            }
        }
    }

    impl Drop for ReverseForward {
        fn drop(&mut self) {
            // The port is free again and every channel ends with the tunnel.
            self.accept.abort();
            self.handle.close_all();
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
mod listening {
    use super::*;

    pub struct ReverseForward;

    impl ReverseForward {
        pub async fn listen(_tx: Sender, _port: i32) -> std::io::Result<Self> {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "not supported on this device",
            ))
        }

        pub fn on_frame(&self, _ch: PortForwardChannel) {}
    }
}

pub use listening::ReverseForward;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::port_forward_mux::PortForwardMux;
    use base::message_proto::message;
    use hbb_common::tokio::{
        self,
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        sync::mpsc,
    };

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    async fn free_port() -> i32 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port() as i32
    }

    fn channel(m: &base::message_proto::Message) -> PortForwardChannel {
        match &m.union {
            Some(message::Union::PortForwardChannel(ch)) => ch.clone(),
            other => panic!("unexpected {:?}", other),
        }
    }

    #[test]
    fn only_unprivileged_ports_are_listened_on() {
        assert!(!valid_port(0));
        assert!(!valid_port(22));
        assert!(!valid_port(1023));
        assert!(valid_port(1024));
        assert!(valid_port(65535));
        assert!(!valid_port(65536));
        assert!(!valid_port(-1));
        assert_eq!(describe(8080), "listen 127.0.0.1:8080");
    }

    /// The device's listener and the controller's connector, joined frame by frame as the
    /// tunnel joins them: a connection made on the device reaches the controller's target.
    #[test]
    fn a_connection_on_the_device_reaches_the_controllers_target() {
        rt().block_on(async {
            // The controller's target: answers every read in upper case.
            let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target_port = target.local_addr().unwrap().port();
            tokio::spawn(async move {
                loop {
                    let (mut s, _) = target.accept().await.unwrap();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        loop {
                            let n = s.read(&mut buf).await.unwrap_or(0);
                            if n == 0 {
                                return;
                            }
                            let up = buf[..n].to_ascii_uppercase();
                            if s.write_all(&up).await.is_err() {
                                return;
                            }
                        }
                    });
                }
            });

            let device_port = free_port().await;
            let (device_tx, mut device_rx) = mpsc::unbounded_channel();
            let (controller_tx, mut controller_rx) = mpsc::unbounded_channel();
            let device = ReverseForward::listen(device_tx, device_port).await.unwrap();
            let mut controller =
                PortForwardMux::to_fixed_target(controller_tx, format!("127.0.0.1:{}", target_port));
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        Some((_, m)) = device_rx.recv() => controller.handle(channel(&m), || true),
                        Some((_, m)) = controller_rx.recv() => device.on_frame(channel(&m)),
                        else => break,
                    }
                }
            });

            for word in ["ping", "again"] {
                let mut s = TcpStream::connect(("127.0.0.1", device_port as u16)).await.unwrap();
                s.write_all(word.as_bytes()).await.unwrap();
                let mut got = vec![0u8; word.len()];
                tokio::time::timeout(std::time::Duration::from_secs(5), s.read_exact(&mut got))
                    .await
                    .expect("no answer through the tunnel")
                    .unwrap();
                assert_eq!(got, word.to_ascii_uppercase().as_bytes());
            }
        });
    }

    /// The device names a target of its own in `open`; the controller's rule still decides.
    #[test]
    fn the_device_cannot_choose_the_target() {
        rt().block_on(async {
            let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target_port = target.local_addr().unwrap().port();
            let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let other_port = other.local_addr().unwrap().port();
            let (tx, mut rx) = mpsc::unbounded_channel();
            let mut controller =
                PortForwardMux::to_fixed_target(tx, format!("127.0.0.1:{}", target_port));
            let mut ch = PortForwardChannel::new();
            ch.set_open(base::message_proto::PortForwardOpen {
                channel_id: 1,
                host: "127.0.0.1".to_owned(),
                port: other_port as i32,
                window: crate::port_forward_mux::CHANNEL_WINDOW,
                ..Default::default()
            });
            controller.handle(ch, || true);
            let (_, m) = rx.recv().await.unwrap();
            match channel(&m).union {
                Some(base::message_proto::port_forward_channel::Union::Opened(o)) => assert!(o.success),
                other => panic!("unexpected {:?}", other),
            }
            // The rule's target took the connection; the one the device named took none.
            tokio::time::timeout(std::time::Duration::from_secs(5), target.accept())
                .await
                .expect("the rule's target was not reached")
                .unwrap();
            assert!(tokio::time::timeout(std::time::Duration::from_millis(100), other.accept())
                .await
                .is_err());
        });
    }

    #[test]
    fn a_port_that_is_taken_is_reported() {
        rt().block_on(async {
            let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = taken.local_addr().unwrap().port() as i32;
            let (tx, _rx) = mpsc::unbounded_channel();
            assert!(ReverseForward::listen(tx, port).await.is_err());
            let (tx, _rx) = mpsc::unbounded_channel();
            assert!(ReverseForward::listen(tx, 80).await.is_err());
        });
    }
}
