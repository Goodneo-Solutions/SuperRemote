//! The unprivileged side of the connection to the helper: it listens on a loopback port,
//! writes the file the helper is started with, and takes the one connection that sends the
//! file's token.

use crate::{frame, helper, End, Link};
use std::{
    io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::net::{TcpListener, TcpStream};

/// A link waiting for its helper. Dropping it removes the file: the one who wrote it does.
pub struct Pending {
    listener: TcpListener,
    token: String,
    path: PathBuf,
}

/// The helper's connection once the interface is up.
pub struct HelperLink {
    /// The interface's name on this machine, for the interface to show.
    pub interface: String,
    pub stream: TcpStream,
}

fn token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Pending {
    /// Listens, and writes the helper's file into `dir` - a directory of the user's own.
    pub async fn prepare(dir: &Path, link: Link, end: End) -> io::Result<Pending> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let token = token()?;
        let config = helper::Config {
            port: listener.local_addr()?.port(),
            token: token.clone(),
            controller: link.controller,
            device: link.device,
            device_end: end == End::Device,
        };
        let path = dir.join(format!("vnet-{}.json", &token[..16]));
        write_private(&path, &serde_json::to_string(&config).unwrap_or_default())?;
        Ok(Pending { listener, token, path })
    }

    /// The file the helper is started with.
    pub fn config_path(&self) -> &Path {
        &self.path
    }

    /// The helper's connection: the first that sends the token, within `wait`. Any other
    /// program of this machine can reach the port; without the token it is turned away and
    /// the wait goes on.
    pub async fn accept(self, wait: Duration) -> io::Result<HelperLink> {
        let found = tokio::time::timeout(wait, async {
            loop {
                let (mut stream, _) = self.listener.accept().await?;
                let sent = tokio::time::timeout(
                    Duration::from_secs(5),
                    frame::read_line(&mut stream, helper::LINE_MAX),
                )
                .await;
                match sent {
                    Ok(Ok(line)) if same(line.as_bytes(), self.token.as_bytes()) => {
                        return io::Result::Ok(stream)
                    }
                    _ => log::warn!("a connection without the private network's token was refused"),
                }
            }
        })
        .await;
        let mut stream = match found {
            Ok(stream) => stream?,
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the private network helper did not start",
                ))
            }
        };
        stream.set_nodelay(true).ok();
        // The interface is made after the token: its answer may take the system a moment.
        let answer = tokio::time::timeout(
            Duration::from_secs(30),
            frame::read_line(&mut stream, helper::LINE_MAX),
        )
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer from the private network helper"))??;
        if let Some(interface) = answer.strip_prefix(helper::OK) {
            Ok(HelperLink { interface: interface.to_owned(), stream })
        } else {
            let why = answer.strip_prefix(helper::ERROR).unwrap_or(&answer).to_owned();
            Err(io::Error::new(io::ErrorKind::Other, why))
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Compared in full whatever the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A file only its owner reads. On Windows the user's own folders are already closed to other
/// users.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("sr-vnet-test-{}", token().unwrap()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn only_the_connection_with_the_token_is_the_helper() {
        let dir = dir();
        let pending = Pending::prepare(&dir, Link::number(5), End::Device).await.unwrap();
        let path = pending.config_path().to_owned();
        let config: helper::Config = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(config.device_end);
        assert_eq!(config.check().unwrap(), Link::number(5));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let port = config.port;
        let good = config.token.clone();
        let helper = tokio::spawn(async move {
            // Someone else first, with a token of the right length.
            let mut other = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
            other.write_all(format!("{}\n", "0".repeat(64)).as_bytes()).await.unwrap();
            let mut helper = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
            helper.write_all(format!("{good}\nok utun9\n").as_bytes()).await.unwrap();
            frame::write(&mut helper, &[4, 5, 6]).await.unwrap();
            helper
        });
        let mut link = pending.accept(Duration::from_secs(5)).await.unwrap();
        assert_eq!(link.interface, "utun9");
        let mut buf = Vec::new();
        assert_eq!(frame::read(&mut link.stream, &mut buf).await.unwrap(), Some(3));
        assert_eq!(buf, [4, 5, 6]);
        // Taken, and the file is gone with the wait.
        assert!(!path.exists());
        drop(helper);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn the_helpers_error_is_the_links_error() {
        let dir = dir();
        let pending = Pending::prepare(&dir, Link::number(6), End::Controller).await.unwrap();
        let config: helper::Config =
            serde_json::from_str(&std::fs::read_to_string(pending.config_path()).unwrap()).unwrap();
        tokio::spawn(async move {
            let mut helper = TcpStream::connect((Ipv4Addr::LOCALHOST, config.port)).await.unwrap();
            helper
                .write_all(format!("{}\nerror Operation not permitted\n", config.token).as_bytes())
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        });
        let err = pending.accept(Duration::from_secs(5)).await.err().unwrap();
        assert_eq!(err.to_string(), "Operation not permitted");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_helper_that_never_starts_ends_the_wait() {
        let dir = dir();
        let pending = Pending::prepare(&dir, Link::number(7), End::Controller).await.unwrap();
        let err = pending.accept(Duration::from_millis(200)).await.err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tokens_are_compared_whole() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }
}
