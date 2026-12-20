use std::io;
use tokio::io::{AsyncRead, AsyncWrite};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RelayStats {
    pub client_to_target: u64,
    pub target_to_client: u64,
}

pub async fn relay<C, T>(client: C, target: T) -> io::Result<RelayStats>
where
    C: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
{
    let mut client = client;
    let mut target = target;
    tracing::debug!("relay started");
    let (from_client, from_target) =
        tokio::io::copy_bidirectional(&mut client, &mut target).await?;
    tracing::debug!(
        client_to_target = from_client,
        target_to_client = from_target,
        "relay finished"
    );
    Ok(RelayStats {
        client_to_target: from_client,
        target_to_client: from_target,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn relays_both_directions() {
        let (mut a_client, a_server) = duplex(1024);
        let (b_client, mut b_server) = duplex(1024);
        let task = tokio::spawn(async move { relay(a_server, b_client).await.unwrap() });
        a_client.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        b_server.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
        b_server.write_all(b"pong").await.unwrap();
        let mut back = [0u8; 4];
        a_client.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"pong");
        a_client.shutdown().await.unwrap();
        b_server.shutdown().await.unwrap();
        let stats = task.await.unwrap();
        assert_eq!(stats.client_to_target, 4);
        assert_eq!(stats.target_to_client, 4);
    }
}
