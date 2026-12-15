//! The helper on a real interface. Needs root and /dev/net/tun, so it is ignored by default
//! and run in a container:
//!
//! ```sh
//! docker run --rm --cap-add NET_ADMIN --device /dev/net/tun -v "$PWD":/src:ro \
//!   -e CARGO_TARGET_DIR=/target rust:1 \
//!   sh -c 'cd /src && cargo test --test linux_link -- --ignored --nocapture'
//! ```
#![cfg(target_os = "linux")]

use sr_vnet::{frame, helper, End, Link, Pending};
use std::{net::Ipv4Addr, time::Duration};

fn checksum(header: &[u8]) -> u16 {
    let mut sum = 0u32;
    for pair in header.chunks(2) {
        sum += u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// An IPv4 packet carrying one UDP datagram; the UDP checksum is left out, as IPv4 allows.
fn udp_packet(from: (Ipv4Addr, u16), to: (Ipv4Addr, u16), payload: &[u8]) -> Vec<u8> {
    let total = 20 + 8 + payload.len();
    let mut p = vec![0u8; 20];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    p[8] = 64;
    p[9] = 17;
    p[12..16].copy_from_slice(&from.0.octets());
    p[16..20].copy_from_slice(&to.0.octets());
    let sum = checksum(&p);
    p[10..12].copy_from_slice(&sum.to_be_bytes());
    p.extend_from_slice(&from.1.to_be_bytes());
    p.extend_from_slice(&to.1.to_be_bytes());
    p.extend_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0]);
    p.extend_from_slice(payload);
    p
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs root and /dev/net/tun"]
async fn packets_cross_the_interface_both_ways() {
    let link = Link::number(1234);
    let dir = std::env::temp_dir().join("sr-vnet-linux-link");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pending = Pending::prepare(&dir, link, End::Controller).await.unwrap();
    let path = pending.config_path().to_owned();
    let config = helper::Config::read(path.to_str().unwrap()).unwrap();
    let helper = tokio::spawn(async move { helper::run(config).await });
    let mut up = pending.accept(Duration::from_secs(20)).await.expect("the interface");
    println!("interface {}", up.interface);
    assert!(up.interface.starts_with("srnet"));

    // The system's own view: the address is on the interface, the range is routed to it.
    let addresses = std::process::Command::new("ip").args(["-4", "addr", "show", &up.interface]).output();
    if let Ok(out) = addresses {
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        println!("{text}");
        assert!(text.contains(&format!("{}/30", link.controller)), "{text}");
        assert!(text.contains("mtu 1280"), "{text}");
    }

    // Out: a datagram this machine sends to the other end comes up the helper's connection.
    let socket = tokio::net::UdpSocket::bind((link.controller, 4001)).await.unwrap();
    socket.send_to(b"to the device", (link.device, 4000)).await.unwrap();
    let mut buf = Vec::new();
    let out = loop {
        let n = tokio::time::timeout(Duration::from_secs(5), frame::read(&mut up.stream, &mut buf))
            .await
            .expect("no packet came up")
            .unwrap()
            .expect("the helper closed");
        // IPv4, UDP: anything else the system sends on a new interface is passed over.
        if buf[0] >> 4 == 4 && buf[9] == 17 {
            break buf[..n].to_vec();
        }
    };
    assert_eq!(&out[12..16], &link.controller.octets());
    assert_eq!(&out[16..20], &link.device.octets());
    assert!(out.ends_with(b"to the device"));

    // In: a packet the other end would have sent comes out of this machine's socket.
    let packet = udp_packet((link.device, 4000), (link.controller, 4001), b"to the controller");
    frame::write(&mut up.stream, &packet).await.unwrap();
    let mut got = [0u8; 64];
    let (n, from) = tokio::time::timeout(Duration::from_secs(5), socket.recv_from(&mut got))
        .await
        .expect("the packet did not arrive")
        .unwrap();
    assert_eq!(&got[..n], b"to the controller");
    assert_eq!(from, (link.device, 4000).into());

    // The link ends with the connection, and the interface with the helper.
    let name = up.interface.clone();
    drop(up);
    let ended = tokio::time::timeout(Duration::from_secs(5), helper).await.expect("the helper stays");
    assert!(ended.unwrap().is_ok());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!std::path::Path::new(&format!("/sys/class/net/{name}")).exists(), "{name} is still there");
}

#[tokio::test]
#[ignore = "needs root and /dev/net/tun"]
async fn a_link_outside_the_range_is_never_made() {
    let dir = std::env::temp_dir().join("sr-vnet-linux-refused");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let config = helper::Config {
        port: 9,
        token: "ab".repeat(32),
        controller: "192.168.1.1".parse().unwrap(),
        device: "192.168.1.2".parse().unwrap(),
        device_end: false,
    };
    std::fs::write(&path, serde_json::to_string(&config).unwrap()).unwrap();
    let before = std::fs::read_dir("/sys/class/net").unwrap().count();
    assert!(helper::Config::read(path.to_str().unwrap()).is_err());
    assert!(helper::run(config).await.is_err());
    // What the helper is pointed at stays as it was.
    assert!(path.exists());
    assert_eq!(std::fs::read_dir("/sys/class/net").unwrap().count(), before);
}
