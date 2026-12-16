use std::future::Future;
use std::io;
use std::pin::Pin;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use super::error::{HttpError, NetworkKind};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

pub type BoxIo = Box<dyn Io>;

pub type Connecting<'a> = Pin<Box<dyn Future<Output = Result<BoxIo, HttpError>> + Send + 'a>>;

/// Opens the byte stream a request runs over. TCP today; an SSH `direct-tcpip` channel
/// implements the same trait, so TLS and HTTP sit on top of either unchanged.
pub trait Transport: Send + Sync {
    /// `host` is a DNS name or an IP literal without brackets. The caller bounds the whole
    /// send with its timeout; `budget` lets a transport split it between addresses.
    fn connect<'a>(&'a self, host: &'a str, port: u16, budget: Duration) -> Connecting<'a>;
}

pub struct Tcp;

pub fn network_kind(e: &io::Error) -> NetworkKind {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => NetworkKind::Refused,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::UnexpectedEof => NetworkKind::Reset,
        io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable => {
            NetworkKind::Unreachable
        }
        _ => NetworkKind::Other,
    }
}

impl Transport for Tcp {
    fn connect<'a>(&'a self, host: &'a str, port: u16, budget: Duration) -> Connecting<'a> {
        Box::pin(async move {
            let shown = |kind| HttpError::Network {
                kind,
                host: super::target::Endpoint {
                    https: false,
                    host: host.to_owned(),
                    port,
                }
                .display(),
            };
            let addrs: Vec<_> = tokio::net::lookup_host((host, port))
                .await
                .map_err(|_| shown(NetworkKind::Dns))?
                .collect();
            if addrs.is_empty() {
                return Err(shown(NetworkKind::Dns));
            }
            let mut last = NetworkKind::Other;
            for addr in addrs {
                match tokio::time::timeout(budget, TcpStream::connect(addr)).await {
                    Ok(Ok(stream)) => {
                        let _ = stream.set_nodelay(true);
                        return Ok(Box::new(stream) as BoxIo);
                    }
                    Ok(Err(e)) => last = network_kind(&e),
                    Err(_) => last = NetworkKind::Other,
                }
            }
            Err(shown(last))
        })
    }
}
