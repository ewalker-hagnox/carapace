//! The SFTP session of a channel, with a limit on the wait for each answer.

use std::sync::atomic::AtomicU64;

use russh_sftp::client::{Config, RawSftpSession};
use russh_sftp::protocol::{Attrs, Data, Handle, Name, OpenFlags, Packet, Status, Version};
use tokio::io::{AsyncRead, AsyncWrite};

use super::*;

const REQUEST_TIMEOUT_SECS: u64 = 30;

pub struct Raw {
    /// Has one limit for all its requests, so none here.
    session: RawSftpSession,
    limit_secs: AtomicU64,
}

macro_rules! limited {
    ($($name:ident($($arg:ident: $of:ty),*) -> $answer:ty;)*) => {$(
        pub async fn $name(&self, $($arg: $of),*) -> Result<$answer, SftpError> {
            timeout(self.limit(), self.session.$name($($arg),*))
                .await
                .map_err(|_| SftpError::Timeout)?
        }
    )*};
}

impl Raw {
    pub fn new(stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static) -> Self {
        let config = Config {
            request_timeout_secs: u64::MAX,
            ..Default::default()
        };
        Self {
            session: RawSftpSession::new_with_config(stream, config),
            limit_secs: AtomicU64::new(REQUEST_TIMEOUT_SECS),
        }
    }

    pub fn limit(&self) -> Duration {
        Duration::from_secs(self.limit_secs.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    pub fn set_limit(&self, secs: u64) {
        self.limit_secs.store(secs, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn close_session(&self) -> Result<(), SftpError> {
        self.session.close_session()
    }

    limited! {
        init() -> Version;
        open(path: &str, flags: OpenFlags, attrs: FileAttributes) -> Handle;
        close(handle: &str) -> Status;
        read(handle: &str, offset: u64, len: u32) -> Data;
        write(handle: &str, offset: u64, data: Vec<u8>) -> Status;
        lstat(path: &str) -> Attrs;
        fstat(handle: &str) -> Attrs;
        fsetstat(handle: &str, attrs: FileAttributes) -> Status;
        fsync(handle: &str) -> Status;
        opendir(path: &str) -> Handle;
        readdir(handle: &str) -> Name;
        mkdir(path: &str, attrs: FileAttributes) -> Status;
        rmdir(path: &str) -> Status;
        remove(path: &str) -> Status;
        rename(from: &str, to: &str) -> Status;
        realpath(path: &str) -> Name;
        extended(request: &str, data: Vec<u8>) -> Packet;
    }

    /// `read`, whose caller limits the wait.
    pub async fn read_unlimited(
        &self,
        handle: &str,
        offset: u64,
        len: u32,
    ) -> Result<Data, SftpError> {
        self.session.read(handle, offset, len).await
    }

    /// `write`, whose caller limits the wait.
    pub async fn write_unlimited(
        &self,
        handle: &str,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, SftpError> {
        self.session.write(handle, offset, data).await
    }
}
