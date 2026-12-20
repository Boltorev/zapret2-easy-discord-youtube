//! Minimal SOCKS5 server handshake (CONNECT, no auth).
//!
//! TCP relay is in `relay.rs`; this module only parses the handshake and
//! emits a standards-compliant reply.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Error)]
pub enum SocksError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported SOCKS version {0}")]
    Version(u8),
    #[error("no acceptable auth method")]
    Auth,
    #[error("unsupported command {0}")]
    Command(u8),
    #[error("unsupported address type {0}")]
    Atyp(u8),
    #[error("bad domain length")]
    Domain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Domain(String, u16),
    Ipv4(Ipv4Addr, u16),
    Ipv6(Ipv6Addr, u16),
}

impl Target {
    pub fn port(&self) -> u16 {
        match self {
            Target::Domain(_, p) | Target::Ipv4(_, p) | Target::Ipv6(_, p) => *p,
        }
    }

    pub fn host(&self) -> String {
        match self {
            Target::Domain(h, _) => h.clone(),
            Target::Ipv4(a, _) => a.to_string(),
            Target::Ipv6(a, _) => a.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub command: u8,
    pub target: Target,
}

pub async fn accept_handshake<R, W>(reader: &mut R, writer: &mut W) -> Result<Request, SocksError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut head = [0u8; 2];
    reader.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(SocksError::Version(head[0]));
    }
    let n = head[1] as usize;
    let mut methods = vec![0u8; n];
    reader.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        writer.write_all(&[5, 0xff]).await?;
        return Err(SocksError::Auth);
    }
    writer.write_all(&[5, 0]).await?;
    writer.flush().await?;

    let mut req = [0u8; 4];
    reader.read_exact(&mut req).await?;
    if req[0] != 5 {
        return Err(SocksError::Version(req[0]));
    }
    if req[1] != 1 && req[1] != 3 {
        return Err(SocksError::Command(req[1]));
    }
    let command = req[1];
    tracing::debug!(atyp = req[3], command, "SOCKS5 request");
    let target = match req[3] {
        1 => {
            let mut b = [0u8; 4];
            reader.read_exact(&mut b).await?;
            Target::Ipv4(Ipv4Addr::from(b), reader.read_u16().await?)
        }
        3 => {
            let len = reader.read_u8().await? as usize;
            if len == 0 {
                return Err(SocksError::Domain);
            }
            let mut b = vec![0u8; len];
            reader.read_exact(&mut b).await?;
            let host = String::from_utf8(b).map_err(|_| SocksError::Domain)?;
            Target::Domain(host, reader.read_u16().await?)
        }
        4 => {
            let mut b = [0u8; 16];
            reader.read_exact(&mut b).await?;
            Target::Ipv6(Ipv6Addr::from(b), reader.read_u16().await?)
        }
        other => return Err(SocksError::Atyp(other)),
    };
    Ok(Request { command, target })
}

pub async fn send_reply<W: AsyncWrite + Unpin>(
    writer: &mut W,
    rep: u8,
    addr: Option<SocketAddr>,
) -> Result<(), SocksError> {
    let mut out = vec![5, rep, 0];
    match addr.map(|a| a.ip()) {
        Some(IpAddr::V4(ip)) => {
            out.push(1);
            out.extend_from_slice(&ip.octets());
            out.extend_from_slice(&addr.unwrap().port().to_be_bytes());
        }
        Some(IpAddr::V6(ip)) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
            out.extend_from_slice(&addr.unwrap().port().to_be_bytes());
        }
        None => {
            out.push(1);
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&0u16.to_be_bytes());
        }
    }
    writer.write_all(&out).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn parses_domain_connect() {
        let (mut client, server) = duplex(1024);
        let task = tokio::spawn(async move {
            let (mut r, mut w) = tokio::io::split(server);
            let req = accept_handshake(&mut r, &mut w).await.unwrap();
            send_reply(&mut w, 0, Some("1.2.3.4:443".parse().unwrap()))
                .await
                .unwrap();
            req
        });
        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut method = [0u8; 2];
        client.read_exact(&mut method).await.unwrap();
        assert_eq!(method, [5, 0]);
        let mut req = vec![5, 1, 0, 3, 9];
        req.extend_from_slice(b"api.x.com");
        req.extend_from_slice(&443u16.to_be_bytes());
        client.write_all(&req).await.unwrap();
        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0);
        let parsed = task.await.unwrap();
        assert_eq!(parsed.target, Target::Domain("api.x.com".into(), 443));
    }
}
