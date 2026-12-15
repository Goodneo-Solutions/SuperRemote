//! SuperRemote (docs/DESIGN.md 3.11): a private network link between two machines.
//!
//! A link is a pair of IPv4 addresses, one on a virtual interface of each machine; IP packets
//! one interface is given travel through the session's tunnel and come out of the other. This
//! crate holds what does not depend on the session:
//!
//! - the addresses of a link and the rule for choosing them (`Link`, `choices`, `conflicts`);
//! - the privileged helper that owns the interface (`helper::run`), started as root or an
//!   administrator and joined to the unprivileged process by a loopback connection;
//! - the unprivileged process's side of that connection (`Pending`, `HelperLink`).
//!
//! Packets are opaque here: nothing is read from them but their length.

use std::net::Ipv4Addr;

pub mod frame;
pub mod helper;
mod parent;

pub use parent::{HelperLink, Pending};

/// Every link is a /30 of `10.213.0.0/16`: a range the helper refuses to leave, so that being
/// asked to make an interface is never being asked to take over an address of the machine's
/// real networks.
pub const NET: [u8; 2] = [10, 213];
pub const PREFIX: u8 = 30;
/// IPv6's minimum, which every path carries; the tunnel adds its own framing around a packet.
pub const MTU: u16 = 1280;
/// A frame longer than this is not a packet of a link.
pub const MAX_PACKET: usize = 2048;
/// How many links are tried before the two machines give up finding a free range.
pub const CHOICES: usize = 8;

/// The two addresses of a link. The controlling machine has the first of the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub controller: Ipv4Addr,
    pub device: Ipv4Addr,
}

impl Link {
    /// Link `n` of the 64 * 256 ranges: `10.213.<n / 64>.<4 * (n % 64)>/30`.
    pub fn number(n: u16) -> Link {
        let n = n % LINKS;
        let third = (n / 64) as u8;
        let base = ((n % 64) * 4) as u8;
        Link {
            controller: Ipv4Addr::new(NET[0], NET[1], third, base + 1),
            device: Ipv4Addr::new(NET[0], NET[1], third, base + 2),
        }
    }

    /// The two addresses as a link, if they are one: the first and second host of a /30 of
    /// the range. What the helper checks before it makes anything.
    pub fn from_addresses(controller: Ipv4Addr, device: Ipv4Addr) -> Option<Link> {
        let c = controller.octets();
        let d = device.octets();
        let same_range = c[..3] == d[..3] && c[0] == NET[0] && c[1] == NET[1];
        if same_range && c[3] % 4 == 1 && d[3] == c[3] + 1 {
            Some(Link { controller, device })
        } else {
            None
        }
    }

    /// The first address of the range, the one no machine has.
    pub fn network(&self) -> Ipv4Addr {
        let o = self.controller.octets();
        Ipv4Addr::new(o[0], o[1], o[2], o[3] - 1)
    }
}

/// The number of distinct links.
pub const LINKS: u16 = 64 * 256;

/// The links two machines try, in order: decided by the device's ID alone, so the same pair
/// gets the same addresses every time unless one of them already uses the range.
pub fn choices(device_id: &str) -> Vec<Link> {
    // FNV-1a: stable across versions and platforms, which a std hasher is not.
    let mut h: u32 = 0x811c_9dc5;
    for b in device_id.bytes().filter(|b| !b.is_ascii_whitespace()) {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    (0..CHOICES as u32)
        .map(|i| Link::number((h.wrapping_add(i.wrapping_mul(0x9e37))) as u16 % LINKS))
        .collect()
}

fn mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix.min(32) as u32)
    }
}

/// Whether a network this machine is already on (`address/prefix` of one of its interfaces)
/// covers the link's range, or lies inside it: packets for the link would go there instead.
pub fn conflicts(link: Link, local: &[(Ipv4Addr, u8)]) -> bool {
    let range = u32::from(link.network());
    local.iter().any(|(address, prefix)| {
        let shared = mask((*prefix).min(PREFIX));
        u32::from(*address) & shared == range & shared
    })
}

/// The first of `choices` that neither machine's networks cover.
pub fn first_free(device_id: &str, local: &[(Ipv4Addr, u8)]) -> Option<Link> {
    choices(device_id).into_iter().find(|l| !conflicts(*l, local))
}

/// Which end of a link a machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Controller,
    Device,
}

impl End {
    /// This end's address and the other's.
    pub fn addresses(self, link: Link) -> (Ipv4Addr, Ipv4Addr) {
        match self {
            End::Controller => (link.controller, link.device),
            End::Device => (link.device, link.controller),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_two_hosts_of_a_slash_30() {
        let l = Link::number(0);
        assert_eq!(l.controller, Ipv4Addr::new(10, 213, 0, 1));
        assert_eq!(l.device, Ipv4Addr::new(10, 213, 0, 2));
        let l = Link::number(65);
        assert_eq!(l.controller, Ipv4Addr::new(10, 213, 1, 5));
        assert_eq!(l.device, Ipv4Addr::new(10, 213, 1, 6));
        assert_eq!(l.network(), Ipv4Addr::new(10, 213, 1, 4));
        let last = Link::number(LINKS - 1);
        assert_eq!(last.device, Ipv4Addr::new(10, 213, 255, 254));
        for n in 0..LINKS {
            let l = Link::number(n);
            assert_eq!(Link::from_addresses(l.controller, l.device), Some(l));
        }
    }

    #[test]
    fn only_the_links_range_is_a_link() {
        let a = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        assert!(Link::from_addresses(a("10.213.3.9"), a("10.213.3.10")).is_some());
        // Another network, the wrong hosts of the range, two ranges, the ends swapped.
        assert!(Link::from_addresses(a("192.168.1.1"), a("192.168.1.2")).is_none());
        assert!(Link::from_addresses(a("10.214.3.9"), a("10.214.3.10")).is_none());
        assert!(Link::from_addresses(a("10.213.3.8"), a("10.213.3.9")).is_none());
        assert!(Link::from_addresses(a("10.213.3.10"), a("10.213.3.11")).is_none());
        assert!(Link::from_addresses(a("10.213.3.9"), a("10.213.4.10")).is_none());
        assert!(Link::from_addresses(a("10.213.3.10"), a("10.213.3.9")).is_none());
        assert!(Link::from_addresses(a("10.213.3.255"), a("10.213.4.0")).is_none());
    }

    #[test]
    fn a_pair_gets_the_same_links_every_time() {
        let a = choices("123 456 789");
        assert_eq!(a, choices("123456789"));
        assert_eq!(a.len(), CHOICES);
        assert_ne!(a, choices("123456780"));
        let mut distinct = a.clone();
        distinct.dedup();
        assert_eq!(distinct.len(), CHOICES);
    }

    #[test]
    fn a_range_a_machine_is_on_is_not_taken() {
        let a = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let l = Link::from_addresses(a("10.213.3.9"), a("10.213.3.10")).unwrap();
        assert!(!conflicts(l, &[(a("192.168.1.20"), 24), (a("10.0.0.5"), 16)]));
        // A network that covers it: the whole 10/8, the /16, the /24 around it.
        assert!(conflicts(l, &[(a("10.9.9.9"), 8)]));
        assert!(conflicts(l, &[(a("10.213.200.1"), 16)]));
        assert!(conflicts(l, &[(a("10.213.3.200"), 24)]));
        // An address inside it, however narrow its own network.
        assert!(conflicts(l, &[(a("10.213.3.9"), 32)]));
        // The /30 beside it.
        assert!(!conflicts(l, &[(a("10.213.3.13"), 30)]));
        assert!(!conflicts(l, &[(a("10.213.4.9"), 24)]));

        let id = "123456789";
        let all = choices(id);
        assert_eq!(first_free(id, &[]), Some(all[0]));
        assert_eq!(first_free(id, &[(all[0].device, 30)]), Some(all[1]));
        assert_eq!(first_free(id, &[(a("10.1.1.1"), 8)]), None);
    }

    #[test]
    fn each_end_has_its_own_address() {
        let l = Link::number(7);
        assert_eq!(End::Controller.addresses(l), (l.controller, l.device));
        assert_eq!(End::Device.addresses(l), (l.device, l.controller));
    }
}
