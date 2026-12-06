use crate::common::*;
use crate::database;
use hbb_common::{
    bytes::Bytes,
    log,
    rendezvous_proto::*,
    tokio::sync::{Mutex, RwLock},
    ResultType,
};
use serde_derive::{Deserialize, Serialize};
use std::{collections::HashMap, collections::HashSet, net::SocketAddr, sync::Arc, time::Instant};

type IpBlockMap = HashMap<String, ((u32, Instant), (HashSet<String>, Instant))>;
type UserStatusMap = HashMap<Vec<u8>, Arc<(Option<Vec<u8>>, bool)>>;
type IpChangesMap = HashMap<String, (Instant, HashMap<String, i32>)>;
lazy_static::lazy_static! {
    pub(crate) static ref IP_BLOCKER: Mutex<IpBlockMap> = Default::default();
    pub(crate) static ref USER_STATUS: RwLock<UserStatusMap> = Default::default();
    pub(crate) static ref IP_CHANGES: Mutex<IpChangesMap> = Default::default();
}
pub const IP_CHANGE_DUR: u64 = 180;
pub const IP_CHANGE_DUR_X2: u64 = IP_CHANGE_DUR * 2;
pub const DAY_SECONDS: u64 = 3600 * 24;
pub const IP_BLOCK_DUR: u64 = 60;
// Same bound as the Pro server: a longer id is not a normal RustDesk id or hostname,
// and every peer entry and punch-request record keeps its own copy.
pub const MAX_PEER_ID_LEN: usize = 253;

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub(crate) struct PeerInfo {
    #[serde(default)]
    pub(crate) ip: String,
    // SuperRemote (SRM7): the device's ML-DSA-65 identity key, base64, as it registered it.
    // Empty for a device that registered none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) pq_pk: String,
}

pub(crate) struct Peer {
    pub(crate) socket_addr: SocketAddr,
    pub(crate) last_reg_time: Instant,
    pub(crate) guid: Vec<u8>,
    pub(crate) uuid: Bytes,
    pub(crate) pk: Bytes,
    // pub(crate) user: Option<Vec<u8>>,
    pub(crate) info: PeerInfo,
    // pub(crate) disabled: bool,
    pub(crate) reg_pk: (u32, Instant), // how often register_pk
    // SuperRemote: until when (seconds since the epoch) the device is bound to an owner, by the
    // provider's binding it showed when it registered. 0: it belongs to nobody. Kept in memory:
    // a device shows its binding again whenever it registers.
    pub(crate) bound_until: i64,
    // SuperRemote: the binding says the owner lets the device be opened with ID and password.
    pub(crate) bound_password: bool,
    /// SuperRemote. The controllers a relay ticket for this device was shown from, and until when the
    /// device's relay answer to each is passed on. A device that belongs to nobody only.
    pub(crate) ticketed: Vec<(std::net::SocketAddr, i64)>,
}

impl Default for Peer {
    fn default() -> Self {
        Self {
            socket_addr: "0.0.0.0:0".parse().unwrap(),
            last_reg_time: get_expired_time(),
            guid: Vec::new(),
            uuid: Bytes::new(),
            pk: Bytes::new(),
            info: Default::default(),
            // user: None,
            // disabled: false,
            reg_pk: (0, get_expired_time()),
            bound_until: 0,
            bound_password: false,
            ticketed: Vec::new(),
        }
    }
}

pub(crate) type LockPeer = Arc<RwLock<Peer>>;

#[derive(Clone)]
pub(crate) struct PeerMap {
    map: Arc<RwLock<HashMap<String, LockPeer>>>,
    pub(crate) db: database::Database,
}

impl PeerMap {
    pub(crate) async fn new() -> ResultType<Self> {
        let db = get_arg_opt("DB_URL").unwrap_or_else(|| {
            let mut db = "db_v2.sqlite3".to_owned();
            #[cfg(all(windows, not(debug_assertions)))]
            {
                if let Some(path) = hbb_common::config::Config::icon_path().parent() {
                    db = format!("{}\\{}", path.to_str().unwrap_or("."), db);
                }
            }
            #[cfg(not(windows))]
            {
                db = format!("./{db}");
            }
            db
        });
        log::info!("DB_URL={}", db);
        let pm = Self {
            map: Default::default(),
            db: database::Database::new(&db).await?,
        };
        Ok(pm)
    }

    #[inline]
    pub(crate) async fn update_pk(
        &mut self,
        id: String,
        peer: LockPeer,
        addr: SocketAddr,
        uuid: Bytes,
        pk: Bytes,
        ip: String,
        pq_pk: String,
    ) -> register_pk_response::Result {
        log::info!("update_pk {} {:?} {:?} {:?}", id, addr, uuid, pk);
        let (info_str, guid) = {
            let mut w = peer.write().await;
            w.socket_addr = addr;
            w.uuid = uuid.clone();
            w.pk = pk.clone();
            w.last_reg_time = Instant::now();
            w.info.ip = ip;
            w.info.pq_pk = pq_pk;
            (
                serde_json::to_string(&w.info).unwrap_or_default(),
                w.guid.clone(),
            )
        };
        if guid.is_empty() {
            match self.db.insert_peer(&id, &uuid, &pk, &info_str).await {
                Err(err) => {
                    log::error!("db.insert_peer failed: {}", err);
                    return register_pk_response::Result::SERVER_ERROR;
                }
                Ok(guid) => {
                    peer.write().await.guid = guid;
                }
            }
        } else {
            if let Err(err) = self.db.update_pk(&guid, &id, &pk, &info_str).await {
                log::error!("db.update_pk failed: {}", err);
                return register_pk_response::Result::SERVER_ERROR;
            }
            log::info!("pk updated instead of insert");
        }
        register_pk_response::Result::OK
    }

    #[inline]
    pub(crate) async fn get(&self, id: &str) -> Option<LockPeer> {
        let p = self.map.read().await.get(id).cloned();
        if p.is_some() {
            return p;
        } else if let Ok(Some(v)) = self.db.get_peer(id).await {
            let peer = Peer {
                guid: v.guid,
                uuid: v.uuid.into(),
                pk: v.pk.into(),
                // user: v.user,
                info: serde_json::from_str::<PeerInfo>(&v.info).unwrap_or_default(),
                // disabled: v.status == Some(0),
                ..Default::default()
            };
            let peer = Arc::new(RwLock::new(peer));
            self.map.write().await.insert(id.to_owned(), peer.clone());
            return Some(peer);
        }
        None
    }

    #[inline]
    pub(crate) async fn get_or(&self, id: &str) -> LockPeer {
        if let Some(p) = self.get(id).await {
            return p;
        }
        let mut w = self.map.write().await;
        if let Some(p) = w.get(id) {
            return p.clone();
        }
        let tmp = LockPeer::default();
        w.insert(id.to_owned(), tmp.clone());
        tmp
    }

    #[inline]
    pub(crate) async fn get_in_memory(&self, id: &str) -> Option<LockPeer> {
        self.map.read().await.get(id).cloned()
    }

    #[inline]
    pub(crate) async fn is_in_memory(&self, id: &str) -> bool {
        self.map.read().await.contains_key(id)
    }
}

impl Peer {
    /// A controller at `addr` showed a ticket: the device's answer to it passes until `until`.
    pub(crate) fn ticket_shown(&mut self, addr: std::net::SocketAddr, until: i64, now: i64) {
        let addr = hbb_common::try_into_v4(addr);
        self.ticketed.retain(|(a, u)| *u >= now && *a != addr);
        self.ticketed.push((addr, until));
    }

    /// Until when the device's relay answer to the controller at `addr` is passed on; 0 when
    /// no ticket was shown from there.
    pub(crate) fn ticketed_until(&self, addr: std::net::SocketAddr) -> i64 {
        let addr = hbb_common::try_into_v4(addr);
        self.ticketed.iter().filter(|(a, _)| *a == addr).map(|(_, u)| *u).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod ticket_tests {
    use super::*;

    #[test]
    fn a_ticket_s_window_is_for_the_controller_that_showed_it() {
        let a: std::net::SocketAddr = "203.0.113.5:40000".parse().unwrap();
        let mapped: std::net::SocketAddr = "[::ffff:203.0.113.5]:40000".parse().unwrap();
        let other_port: std::net::SocketAddr = "203.0.113.5:40001".parse().unwrap();
        let other: std::net::SocketAddr = "198.51.100.7:40000".parse().unwrap();
        let mut peer = Peer::default();
        assert_eq!(peer.ticketed_until(a), 0);
        peer.ticket_shown(mapped, 130, 100);
        // The same controller, however its address is written; nobody else, from the same
        // host or another.
        assert_eq!(peer.ticketed_until(a), 130);
        assert_eq!(peer.ticketed_until(mapped), 130);
        assert_eq!(peer.ticketed_until(other_port), 0);
        assert_eq!(peer.ticketed_until(other), 0);
        // A second controller has its own window; windows that ended are forgotten.
        peer.ticket_shown(other, 160, 131);
        assert_eq!(peer.ticketed_until(other), 160);
        assert_eq!(peer.ticketed.len(), 1);
        assert_eq!(peer.ticketed_until(a), 0);
    }
}
