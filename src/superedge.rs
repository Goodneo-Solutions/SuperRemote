//! SuperRemote: the link to SuperEdge on the same device (docs/DESIGN.md SRM18).
//!
//! SuperEdge is the agent Superroute's devices run. It serves the device's hardware id on
//! loopback and reports to Superroute over its own authenticated channel. Where SuperEdge is
//! installed, SuperRemote takes the device id from it and tells it its own SuperRemote ID and
//! public key; SuperEdge reports both, and Superroute lists this SuperRemote device under the
//! client and the customer that own the SuperEdge device. Nothing is typed at the device.
//!
//! What proves the ownership is SuperEdge's report, never what this module reads: any local
//! program can read the device id. Without SuperEdge the device belongs to nobody and is
//! reached by ID and password alone (SRM4).

use hbb_common::{
    bail,
    config::Config,
    log,
    tokio::{
        self,
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::{timeout, Duration},
    },
    ResultType,
};

/// SuperEdge listens here on every platform, on loopback only.
pub const LOOPBACK_ADDR: &str = "127.0.0.1:8765";
/// The option the device id is kept in, for the interface and the server registration.
pub const OPTION_DEVICE_ID: &str = "superedge-device-id";

const IO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RESPONSE: usize = 64 * 1024;
const ANNOUNCE_EVERY: Duration = Duration::from_secs(300);

/// The device as SuperEdge names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeDevice {
    pub device_id: String,
    /// False when SuperEdge could not read a hardware id and made one up.
    pub hardware: bool,
}

/// What SuperRemote tells SuperEdge about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// The SuperRemote ID controllers connect to.
    pub id: String,
    /// The device's public signing key, base64.
    pub public_key: String,
    pub version: String,
}

impl Announcement {
    fn to_json(&self) -> String {
        serde_json::json!({
            "v": 1,
            "id": self.id,
            "public_key": self.public_key,
            "version": self.version,
        })
        .to_string()
    }
}

/// The device id out of SuperEdge's `GET /device-id` answer.
pub fn parse_device(body: &str) -> Option<EdgeDevice> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let device_id = v.get("device_id")?.as_str()?.trim();
    // A device id is a serial number, a UUID or a MAC address: short and printable.
    if device_id.is_empty()
        || device_id.len() > 128
        || !device_id.chars().all(|c| c.is_ascii_graphic())
    {
        return None;
    }
    Some(EdgeDevice {
        device_id: device_id.to_owned(),
        hardware: v.get("hardware").and_then(|h| h.as_bool()).unwrap_or(false),
    })
}

/// One HTTP/1.0 exchange with SuperEdge. A socket of our own rather than the app's HTTP client:
/// that one follows the proxy settings, and this must never leave the device.
async fn exchange(addr: &str, method: &str, path: &str, body: &str) -> ResultType<String> {
    let run = async {
        let mut stream = TcpStream::connect(addr).await?;
        let request = format!(
            "{method} {path} HTTP/1.0\r\nHost: {addr}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            response.extend_from_slice(&chunk[..n]);
            if response.len() > MAX_RESPONSE {
                bail!("SuperEdge answered more than {} bytes", MAX_RESPONSE);
            }
        }
        Ok(response)
    };
    let response = timeout(IO_TIMEOUT, run).await??;
    let response = String::from_utf8_lossy(&response);
    let (head, body) = match response.split_once("\r\n\r\n") {
        Some(parts) => parts,
        None => bail!("SuperEdge answered no HTTP response"),
    };
    let status = head.split_whitespace().nth(1).unwrap_or_default();
    if status != "200" {
        bail!("SuperEdge answered {} to {} {}", status, method, path);
    }
    Ok(body.to_owned())
}

/// The device id from the SuperEdge at `addr`. `None`: no SuperEdge there, or no usable answer.
pub async fn device_at(addr: &str) -> Option<EdgeDevice> {
    let body = exchange(addr, "GET", "/device-id", "").await.ok()?;
    parse_device(&body)
}

/// Tells the SuperEdge at `addr` this device's SuperRemote ID and public key. A SuperEdge too
/// old to know the path answers 404, which is an error here and tried again later.
pub async fn announce_at(addr: &str, a: &Announcement) -> ResultType<()> {
    exchange(addr, "POST", "/superremote", &a.to_json())
        .await
        .map(|_| ())
}

fn remember(device: Option<&EdgeDevice>) {
    let value = device.map(|d| d.device_id.clone()).unwrap_or_default();
    if Config::get_option(OPTION_DEVICE_ID) != value {
        Config::set_option(OPTION_DEVICE_ID.to_owned(), value);
    }
}

/// Runs for as long as the device service does: finds SuperEdge, keeps the device id, and
/// announces this device to it. SuperEdge may be installed, updated or removed at any time,
/// so this never ends and never gives up.
pub async fn run() {
    let mut announced: Option<(String, Announcement)> = None;
    loop {
        match device_at(LOOPBACK_ADDR).await {
            Some(device) => {
                remember(Some(&device));
                let a = Announcement {
                    id: Config::get_id(),
                    public_key: crate::encode64(Config::get_key_pair().1),
                    version: crate::VERSION.to_owned(),
                };
                if !a.id.is_empty() {
                    let now = (device.device_id.clone(), a.clone());
                    match announce_at(LOOPBACK_ADDR, &a).await {
                        Ok(()) => {
                            if announced.as_ref() != Some(&now) {
                                log::info!(
                                    "SuperEdge device {}: announced SuperRemote ID {}",
                                    device.device_id,
                                    a.id
                                );
                            }
                            announced = Some(now);
                        }
                        Err(err) => {
                            log::debug!("SuperEdge did not take the announcement: {}", err);
                            announced = None;
                        }
                    }
                }
            }
            None => {
                remember(None);
                announced = None;
            }
        }
        tokio::time::sleep(ANNOUNCE_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::tokio::net::TcpListener;

    /// A SuperEdge on a free loopback port that answers one request with `status` and `body`
    /// and hands back what it was sent.
    async fn superedge(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let seen = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = stream.read(&mut chunk).await.unwrap();
                request.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&request).to_string();
                if let Some((head, sent)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .and_then(|l| l.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if sent.len() >= length || n == 0 {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&request).to_string()
        });
        (addr, seen)
    }

    #[test]
    fn the_device_id_is_read_from_superedge_s_answer() {
        let body = r#"{"device_id":"C02XYZ","source":"ioplatform_serial","hardware":true,"candidates":{}}"#;
        assert_eq!(
            parse_device(body),
            Some(EdgeDevice {
                device_id: "C02XYZ".to_owned(),
                hardware: true
            })
        );
        // No `hardware`: an id SuperEdge made up is not called a hardware id.
        assert!(!parse_device(r#"{"device_id":"abc"}"#).unwrap().hardware);
    }

    #[test]
    fn an_answer_without_a_usable_id_is_no_device() {
        for body in [
            "",
            "not json",
            "{}",
            r#"{"device_id":""}"#,
            r#"{"device_id":"   "}"#,
            r#"{"device_id":42}"#,
            r#"{"device_id":"two words"}"#,
            r#"{"device_id":"line\nbreak"}"#,
        ] {
            assert_eq!(parse_device(body), None, "{body}");
        }
        let long = format!(r#"{{"device_id":"{}"}}"#, "a".repeat(129));
        assert_eq!(parse_device(&long), None);
    }

    #[tokio::test]
    async fn the_device_is_asked_on_loopback() {
        let (addr, seen) = superedge("200 OK", r#"{"device_id":"SN-1","hardware":true}"#).await;
        let device = device_at(&addr).await.unwrap();
        assert_eq!(device.device_id, "SN-1");
        assert!(seen.await.unwrap().starts_with("GET /device-id HTTP/1.0\r\n"));
    }

    #[tokio::test]
    async fn without_superedge_there_is_no_device() {
        // A port nothing listens on: bound, read, and dropped.
        let addr = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();
        assert_eq!(device_at(&addr).await, None);
        // Something else on the port that is not SuperEdge.
        let (addr, _seen) = superedge("404 Not Found", "{}").await;
        assert_eq!(device_at(&addr).await, None);
    }

    #[tokio::test]
    async fn the_announcement_carries_the_id_and_the_public_key() {
        let (addr, seen) = superedge("200 OK", r#"{"ok":true}"#).await;
        let a = Announcement {
            id: "123456789".to_owned(),
            public_key: "cHVibGljLWtleQ==".to_owned(),
            version: "1.5.3".to_owned(),
        };
        announce_at(&addr, &a).await.unwrap();
        let request = seen.await.unwrap();
        assert!(request.starts_with("POST /superremote HTTP/1.0\r\n"), "{request}");
        let sent: serde_json::Value =
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(sent["v"], 1);
        assert_eq!(sent["id"], "123456789");
        assert_eq!(sent["public_key"], "cHVibGljLWtleQ==");
        assert_eq!(sent["version"], "1.5.3");
    }

    #[tokio::test]
    async fn a_superedge_that_does_not_know_the_path_is_an_error() {
        let (addr, _seen) = superedge("404 Not Found", "{}").await;
        let a = Announcement {
            id: "1".to_owned(),
            public_key: String::new(),
            version: String::new(),
        };
        assert!(announce_at(&addr, &a).await.is_err());
    }
}
