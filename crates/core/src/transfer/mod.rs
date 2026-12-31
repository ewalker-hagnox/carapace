//! Upload and download queue between the local disk and a connection's SFTP channel.

mod cleanup;
mod finished;
mod job;
mod journal;
mod manager;
mod names;
mod side;
mod types;

pub use finished::{finished_event, observer};
pub use manager::{Connections, Finished, RemoteFuture, TransferManager};
pub use types::{
    ConflictPolicy, Decision, Direction, EnqueueRequest, TransferEvent, TransferState, TransferView,
};

#[cfg(test)]
mod e2e_tests;
#[cfg(test)]
mod tests;
