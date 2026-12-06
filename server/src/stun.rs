//! SuperRemote: a STUN server (RFC 8489 Binding only) beside the rendezvous server, so that sQRTC
//! learns a device's public address from SuperRemote's own host instead of a third party's.
//!
//! It answers a Binding request with the address the request came from (XOR-MAPPED-ADDRESS) and
//! nothing else: no authentication, no TURN, no state. Anything that is not a well-formed Binding
//! request is dropped without an answer. One UDP socket, IPv6 with IPv4 mapped when the host
//! allows it, else IPv4 only.
//!
//! `SUPERREMOTE_STUN_PORT` sets the port (default 3479); `0` turns it off.

use hbb_common::log;
use std::net::{IpAddr, SocketAddr, UdpSocket};

pub const DEFAULT_PORT: u16 = 3479;
const MAGIC_COOKIE: u32 = 0x2112_A442;
const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const XOR_MAPPED_ADDRESS: u16 = 0x0020;
const HEADER: usize = 20;

/// The port from `SUPERREMOTE_STUN_PORT`, or `None` when it is `0` (off).
pub fn port_from_env() -> Option<u16> {
    match std::env::var("SUPERREMOTE_STUN_PORT") {
        Ok(v) if !v.trim().is_empty() => match v.trim().parse::<u16>() {
            Ok(0) => None,
            Ok(p) => Some(p),
            Err(_) => {
                log::error!("SUPERREMOTE_STUN_PORT is not a port: {v}; STUN uses {DEFAULT_PORT}");
                Some(DEFAULT_PORT)
            }
        },
        _ => Some(DEFAULT_PORT),
    }
}

/// Starts the STUN server on its own thread. A port that cannot be bound is logged and left off:
/// the rendezvous server runs on without it (clients then find no reflexive address over STUN and
/// fall back to the relay).
pub fn spawn(bind: Option<IpAddr>, port: u16) {
    let socket = match bind_socket(bind, port) {
        Ok(s) => s,
        Err(e) => {
            log::error!("STUN not started on udp port {port}: {e}");
            return;
        }
    };
    if let Ok(a) = socket.local_addr() {
        log::info!("STUN listening on udp {a}");
    }
    std::thread::Builder::new()
        .name("stun".into())
        .spawn(move || serve(socket))
        .ok();
}

fn bind_socket(bind: Option<IpAddr>, port: u16) -> std::io::Result<UdpSocket> {
    match bind {
        Some(ip) => UdpSocket::bind(SocketAddr::new(ip, port)),
        // `[::]` takes IPv4 too on Linux unless the host sets bindv6only; else IPv4 alone.
        None => UdpSocket::bind(SocketAddr::from(([0u16; 8], port)))
            .or_else(|_| UdpSocket::bind(SocketAddr::from(([0u8; 4], port)))),
    }
}

fn serve(socket: UdpSocket) {
    let mut buf = [0u8; 1500];
    loop {
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e) => {
                log::debug!("stun recv: {e}");
                continue;
            }
        };
        if let Some(answer) = answer(&buf[..n], from) {
            let _ = socket.send_to(&answer, from);
        }
    }
}

/// The Binding success response to `request` from `from`, or `None` when `request` is not a
/// Binding request.
pub fn answer(request: &[u8], from: SocketAddr) -> Option<Vec<u8>> {
    if request.len() < HEADER {
        return None;
    }
    let typ = u16::from_be_bytes([request[0], request[1]]);
    let len = u16::from_be_bytes([request[2], request[3]]) as usize;
    let cookie = u32::from_be_bytes([request[4], request[5], request[6], request[7]]);
    if typ != BINDING_REQUEST || cookie != MAGIC_COOKIE || len % 4 != 0 || HEADER + len != request.len() {
        return None;
    }
    let txid = &request[8..20];
    // An IPv4 client reaching an IPv6 socket shows up as ::ffff:a.b.c.d: answer it as IPv4.
    let from = match from {
        SocketAddr::V6(v6) => match v6.ip().to_ipv4_mapped() {
            Some(v4) => SocketAddr::new(IpAddr::V4(v4), v6.port()),
            None => from,
        },
        v4 => v4,
    };
    let xport = from.port() ^ (MAGIC_COOKIE >> 16) as u16;
    let mut value = vec![0u8];
    match from.ip() {
        IpAddr::V4(ip) => {
            value.push(0x01);
            value.extend_from_slice(&xport.to_be_bytes());
            let x = u32::from_be_bytes(ip.octets()) ^ MAGIC_COOKIE;
            value.extend_from_slice(&x.to_be_bytes());
        }
        IpAddr::V6(ip) => {
            value.push(0x02);
            value.extend_from_slice(&xport.to_be_bytes());
            let mut key = [0u8; 16];
            key[..4].copy_from_slice(&MAGIC_COOKIE.to_be_bytes());
            key[4..].copy_from_slice(txid);
            for (o, k) in ip.octets().iter().zip(key) {
                value.push(o ^ k);
            }
        }
    }
    let mut out = Vec::with_capacity(HEADER + 4 + value.len());
    out.extend_from_slice(&BINDING_SUCCESS.to_be_bytes());
    out.extend_from_slice(&((4 + value.len()) as u16).to_be_bytes());
    out.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
    out.extend_from_slice(txid);
    out.extend_from_slice(&XOR_MAPPED_ADDRESS.to_be_bytes());
    out.extend_from_slice(&(value.len() as u16).to_be_bytes());
    out.extend_from_slice(&value);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(txid: [u8; 12]) -> Vec<u8> {
        let mut r = vec![0x00, 0x01, 0x00, 0x00];
        r.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        r.extend_from_slice(&txid);
        r
    }

    // RFC 5769 §2.2 sample: 192.0.2.1:32853 → XOR-MAPPED-ADDRESS 0x0001 a147 e112a643.
    #[test]
    fn ipv4_answer_matches_rfc5769() {
        let txid = [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae];
        let a = answer(&request(txid), "192.0.2.1:32853".parse().unwrap()).unwrap();
        assert_eq!(&a[0..2], &[0x01, 0x01]);
        assert_eq!(&a[8..20], &txid);
        assert_eq!(&a[20..24], &[0x00, 0x20, 0x00, 0x08]);
        assert_eq!(&a[24..32], &[0x00, 0x01, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]);
    }

    // RFC 5769 §2.3 sample: 2001:db8:1234:5678:11:2233:4455:6677 port 32853.
    #[test]
    fn ipv6_answer_matches_rfc5769() {
        let txid = [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae];
        let a = answer(
            &request(txid),
            "[2001:db8:1234:5678:11:2233:4455:6677]:32853".parse().unwrap(),
        )
        .unwrap();
        assert_eq!(
            &a[24..44],
            &[
                0x00, 0x02, 0xa1, 0x47, 0x01, 0x13, 0xa9, 0xfa, 0xa5, 0xd3, 0xf1, 0x79, 0xbc, 0x25,
                0xf4, 0xb5, 0xbe, 0xd2, 0xb9, 0xd9
            ]
        );
    }

    #[test]
    fn mapped_ipv4_is_answered_as_ipv4() {
        let a = answer(&request([1; 12]), "[::ffff:192.0.2.1]:32853".parse().unwrap()).unwrap();
        assert_eq!(a[25], 0x01);
    }

    #[test]
    fn anything_else_is_dropped() {
        let from: SocketAddr = "192.0.2.1:1".parse().unwrap();
        assert!(answer(&[0u8; 10], from).is_none());
        let mut wrong_cookie = request([1; 12]);
        wrong_cookie[4] = 0;
        assert!(answer(&wrong_cookie, from).is_none());
        let mut response = request([1; 12]);
        response[1] = 0x11;
        assert!(answer(&response, from).is_none());
        let mut bad_len = request([1; 12]);
        bad_len[3] = 4;
        assert!(answer(&bad_len, from).is_none());
    }

    #[test]
    fn answers_over_a_real_socket() {
        let server = bind_socket(Some("127.0.0.1".parse().unwrap()), 0).unwrap();
        let addr = server.local_addr().unwrap();
        std::thread::spawn(move || serve(server));
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        client.send_to(&request([7; 12]), addr).unwrap();
        let mut buf = [0u8; 64];
        let (n, _) = client.recv_from(&mut buf).unwrap();
        let me = client.local_addr().unwrap();
        let xport = u16::from_be_bytes([buf[26], buf[27]]) ^ 0x2112;
        assert_eq!(n, 32);
        assert_eq!(xport, me.port());
    }
}
