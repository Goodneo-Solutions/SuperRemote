//! Packets on the connection between the helper and the process it serves: a two-byte length,
//! most significant first, then the packet.

use crate::MAX_PACKET;
use std::io;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub async fn write<W: AsyncWrite + Unpin>(w: &mut W, packet: &[u8]) -> io::Result<()> {
    if packet.is_empty() || packet.len() > MAX_PACKET {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a packet of a link"));
    }
    let mut out = Vec::with_capacity(packet.len() + 2);
    out.extend_from_slice(&(packet.len() as u16).to_be_bytes());
    out.extend_from_slice(packet);
    w.write_all(&out).await
}

/// The next packet into `buf`, its length returned; `Ok(None)` when the other side closed
/// between packets.
pub async fn read<R: AsyncRead + Unpin>(r: &mut R, buf: &mut Vec<u8>) -> io::Result<Option<usize>> {
    let mut len = [0u8; 2];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u16::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_PACKET {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a packet of a link"));
    }
    buf.resize(len, 0);
    r.read_exact(&mut buf[..len]).await?;
    Ok(Some(len))
}

/// One line of the opening exchange, without its end; bounded, so a peer that never sends a
/// line end cannot make the reader hold more than `max` bytes.
pub async fn read_line<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> io::Result<String> {
    let mut line = Vec::new();
    loop {
        let b = r.read_u8().await?;
        if b == b'\n' {
            break;
        }
        if line.len() >= max {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
        }
        line.push(b);
    }
    String::from_utf8(line).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn packets_come_out_as_they_went_in() {
        let (mut a, mut b) = tokio::io::duplex(8192);
        write(&mut a, &[1, 2, 3]).await.unwrap();
        write(&mut a, &vec![7u8; MAX_PACKET]).await.unwrap();
        drop(a);
        let mut buf = Vec::new();
        assert_eq!(read(&mut b, &mut buf).await.unwrap(), Some(3));
        assert_eq!(buf, [1, 2, 3]);
        assert_eq!(read(&mut b, &mut buf).await.unwrap(), Some(MAX_PACKET));
        assert_eq!(read(&mut b, &mut buf).await.unwrap(), None);
    }

    #[tokio::test]
    async fn what_is_not_a_packet_is_refused() {
        let (mut a, _b) = tokio::io::duplex(64);
        assert!(write(&mut a, &[]).await.is_err());
        assert!(write(&mut a, &vec![0u8; MAX_PACKET + 1]).await.is_err());
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[0, 0]).await.unwrap();
        assert!(read(&mut b, &mut Vec::new()).await.is_err());
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[0xff, 0xff, 1]).await.unwrap();
        assert!(read(&mut b, &mut Vec::new()).await.is_err());
        // Cut off inside a packet is an error, not a clean end.
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[0, 4, 1]).await.unwrap();
        drop(a);
        assert!(read(&mut b, &mut Vec::new()).await.is_err());
    }

    #[tokio::test]
    async fn a_line_is_bounded() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(b"ok utun7\nrest").await.unwrap();
        assert_eq!(read_line(&mut b, 32).await.unwrap(), "ok utun7");
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[b'x'; 40]).await.unwrap();
        assert!(read_line(&mut b, 32).await.is_err());
    }
}
