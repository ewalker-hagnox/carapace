//! A byte stream that can be closed from outside. russh runs a connection in a spawned task that
//! owns its stream and outlives a cancelled connect, and a channel of another connection has no
//! socket to shut down, so the stream itself is made to fail.

use std::collections::VecDeque;
use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use tokio::io::{
    AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, ReadBuf, copy, split,
};
use tokio::sync::{Notify, oneshot, watch};

pub trait Wire: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Wire for T {}

#[derive(Default)]
struct State {
    cut: bool,
    /// russh reads and writes from two halves, which may wait in different tasks.
    reader: Option<Waker>,
    writer: Option<Waker>,
    /// `None` once the connection let go of the stream.
    inner: Option<Box<dyn Wire>>,
    /// Read by [`Cutter::hung_up`] and not yet by the connection.
    ahead: VecDeque<u8>,
    /// The peer closed, seen by [`Cutter::hung_up`].
    over: bool,
}

type Shared = Arc<Mutex<State>>;

fn lock(state: &Shared) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Cuttable {
    state: Shared,
    /// Dropped with the stream, which tells the [`Cutter`].
    _open: oneshot::Sender<()>,
}

/// Cuts the stream when dropped.
pub struct Cutter {
    state: Shared,
    armed: bool,
    open: oneshot::Receiver<()>,
}

pub fn cuttable(inner: impl Wire + 'static) -> (Cuttable, Cutter) {
    let state = Arc::new(Mutex::new(State {
        inner: Some(Box::new(inner)),
        ..State::default()
    }));
    let (open, dropped) = oneshot::channel();
    (
        Cuttable {
            state: state.clone(),
            _open: open,
        },
        Cutter {
            state,
            armed: true,
            open: dropped,
        },
    )
}

impl Cutter {
    /// Resolves once the connection let go of the stream; nothing is left to cut.
    pub async fn closed(&mut self) {
        if self.armed {
            let _ = (&mut self.open).await;
            self.armed = false;
        }
    }

    /// Resolves once the peer closed the stream, for a time when the connection does not read:
    /// russh stops while it waits for the answers to a server's questions. What comes meanwhile
    /// is kept for it; over `AHEAD` bytes, the peer is no longer listened to.
    pub fn hung_up(&self) -> impl Future<Output = ()> + use<'_> {
        /// The stream keeps one waker for its reads: the connection has to give its own again.
        struct GiveBack<'a>(&'a Shared);
        impl Drop for GiveBack<'_> {
            fn drop(&mut self) {
                let reader = lock(self.0).reader.take();
                if let Some(waker) = reader {
                    waker.wake();
                }
            }
        }
        let back = GiveBack(&self.state);
        poll_fn(move |cx| {
            // The whole guard moves in: its field alone would be copied, and the guard dropped now.
            let back = &back;
            let mut state = lock(back.0);
            let State {
                inner,
                ahead,
                over,
                cut,
                ..
            } = &mut *state;
            let Some(inner) = inner.as_mut().filter(|_| !*over && !*cut) else {
                return Poll::Ready(());
            };
            while ahead.len() < AHEAD {
                let mut chunk = [0; 4096];
                let mut buf = ReadBuf::new(&mut chunk);
                match Pin::new(&mut *inner).poll_read(cx, &mut buf) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Ok(())) if !buf.filled().is_empty() => ahead.extend(buf.filled()),
                    Poll::Ready(_) => {
                        *over = true;
                        return Poll::Ready(());
                    }
                }
            }
            Poll::Pending
        })
    }
}

impl Cutter {
    /// Resolves once the stream is dropped, and never cuts it.
    fn watch(mut self) -> impl Future<Output = ()> + use<> {
        self.armed = false;
        let open = std::mem::replace(&mut self.open, oneshot::channel().1);
        async move {
            let _ = open.await;
        }
    }
}

impl Drop for Cutter {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let (reader, writer) = {
            let mut state = lock(&self.state);
            state.cut = true;
            (state.reader.take(), state.writer.take())
        };
        for waker in [reader, writer].into_iter().flatten() {
            waker.wake();
        }
    }
}

/// Bytes a server may send ahead of a handshake that is not reading.
const AHEAD: usize = 256 * 1024;

/// Bytes in the pipe to the user, on top of the ones kept for it.
const PIPE: usize = 64 * 1024;

/// How long the last bytes of a closed connection may take to leave.
const FLUSH: Duration = Duration::from_secs(2);

/// Bytes kept for the user of an open connection before the channel is no longer read.
const BACKLOG: usize = 8 * 1024 * 1024;

/// With the backlog full, the user must take at least `STALL_BYTES` in each `STALL`.
const STALL: Duration = Duration::from_secs(10);
const STALL_BYTES: usize = 64 * 1024;

/// Packets are kept together up to this size. One allocation each would make a backlog of
/// one-byte packets take over 40 times its size.
const CHUNK: usize = 32 * 1024;

/// What was read from the channel and not yet passed on.
#[derive(Default)]
struct Backlog {
    queue: Mutex<Queue>,
    /// Bytes of the queue and of the chunk being passed on.
    waiting: AtomicUsize,
    /// All the bytes passed on so far.
    taken: AtomicUsize,
    arrived: Notify,
    moved: Notify,
}

#[derive(Default)]
struct Queue {
    chunks: VecDeque<Vec<u8>>,
    /// Nothing more comes.
    over: bool,
}

impl Backlog {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns the bytes now waiting.
    fn put(&self, data: &[u8]) -> usize {
        let chunks = &mut self.queue().chunks;
        match chunks.back_mut() {
            Some(last) if last.len() + data.len() <= CHUNK => {
                let needed = last.len() + data.len();
                if needed > last.capacity() {
                    // Doubled as usual, but never past what a chunk can hold.
                    let room = (2 * last.capacity()).clamp(needed, CHUNK);
                    last.reserve_exact(room - last.len());
                }
                last.extend_from_slice(data);
            }
            _ => chunks.push_back(data.to_vec()),
        }
        self.arrived.notify_one();
        self.waiting.fetch_add(data.len(), Ordering::Relaxed) + data.len()
    }

    fn end(&self) {
        self.queue().over = true;
        self.arrived.notify_one();
    }

    /// The oldest chunk, `None` once all were handed out and no more come.
    async fn next(&self) -> Option<Vec<u8>> {
        loop {
            {
                let mut queue = self.queue();
                if let Some(data) = queue.chunks.pop_front() {
                    return Some(data);
                }
                if queue.over {
                    return None;
                }
            }
            self.arrived.notified().await;
        }
    }

    fn took(&self, n: usize) {
        self.waiting.fetch_sub(n, Ordering::Relaxed);
        self.taken.fetch_add(n, Ordering::Relaxed);
        self.moved.notify_one();
    }

    /// Waits until the backlog fits again; `false` when its user takes next to nothing.
    async fn fits(&self) -> bool {
        let room = async {
            while self.waiting.load(Ordering::Relaxed) > BACKLOG {
                self.moved.notified().await;
            }
        };
        tokio::pin!(room);
        loop {
            let before = self.taken.load(Ordering::Relaxed);
            if tokio::time::timeout(STALL, &mut room).await.is_ok() {
                return true;
            }
            if self.taken.load(Ordering::Relaxed) - before < STALL_BYTES {
                return false;
            }
        }
    }
}

/// Reads `channel` ahead of its user. russh grants a channel more data as soon as some arrives,
/// and delivers it from the loop that serves the whole connection: a channel nobody reads, as
/// during a host key prompt or once a server stopped reading what it is sent, stalls every other
/// one of the jump host. Until `ready` turns true, a server that sends more than `AHEAD` is
/// dropped. After that a backlog is kept; once full, a slow user slows the jump host down to its
/// pace, and one that takes nothing is dropped.
pub fn read_ahead(channel: impl Wire + 'static, ready: watch::Receiver<bool>) -> impl Wire {
    let (near, far) = tokio::io::duplex(PIPE);
    let (near, near_end) = cuttable(near);
    let dropped = near_end.watch();
    tokio::spawn(async move {
        let (mut from_channel, mut to_channel) = split(channel);
        let (mut from_user, mut to_user) = split(far);
        let backlog = Backlog::default();
        // Resolves to whether what is queued still goes to the user.
        let read = async {
            let mut buf = vec![0; CHUNK];
            loop {
                let n = match from_channel.read(&mut buf).await {
                    Ok(0) | Err(_) => {
                        backlog.end();
                        return true;
                    }
                    Ok(n) => n,
                };
                let waiting = backlog.put(&buf[..n]);
                if waiting > AHEAD && !*ready.borrow() {
                    log::warn!("a server sent too much before its handshake ended");
                    return false;
                }
                if waiting > BACKLOG && !backlog.fits().await {
                    log::warn!("a connection that stopped taking data was dropped");
                    return false;
                }
            }
        };
        let pass_on = async {
            while let Some(data) = backlog.next().await {
                if to_user.write_all(&data).await.is_err() {
                    return;
                }
                backlog.took(data.len());
            }
        };
        let down = async {
            tokio::pin!(read, pass_on);
            tokio::select! {
                rest = &mut read => if rest { pass_on.as_mut().await },
                () = &mut pass_on => {}
            }
        };
        let up = async {
            let _ = copy(&mut from_user, &mut to_channel).await;
            let _ = to_channel.shutdown().await;
        };
        // A hung server takes nothing: what is left for it cannot keep the channel open.
        let abandoned = async {
            dropped.await;
            tokio::time::sleep(FLUSH).await;
        };
        // Either end closed ends the connection: SSH has no use for half of one.
        tokio::select! {
            () = down => {}
            () = up => {}
            () = abandoned => {}
        }
    });
    near
}

fn aborted<T>() -> Poll<io::Result<T>> {
    Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into()))
}

impl AsyncRead for Cuttable {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = lock(&self.state);
        if state.cut {
            return aborted();
        }
        if !state.ahead.is_empty() {
            let n = buf.remaining().min(state.ahead.len());
            for byte in state.ahead.drain(..n) {
                buf.put_slice(&[byte]);
            }
            return Poll::Ready(Ok(()));
        }
        if state.over {
            return Poll::Ready(Ok(()));
        }
        state.reader = Some(cx.waker().clone());
        match &mut state.inner {
            Some(inner) => Pin::new(inner).poll_read(cx, buf),
            None => aborted(),
        }
    }
}

impl Cuttable {
    /// `poll` on the stream, unless it is cut; a later cut wakes the writer.
    fn write_with<T>(
        &self,
        cx: &mut Context<'_>,
        poll: impl FnOnce(Pin<&mut Box<dyn Wire>>, &mut Context<'_>) -> Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        let mut state = lock(&self.state);
        if state.cut {
            return aborted();
        }
        state.writer = Some(cx.waker().clone());
        match &mut state.inner {
            Some(inner) => poll(Pin::new(inner), cx),
            None => aborted(),
        }
    }
}

impl AsyncWrite for Cuttable {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.write_with(cx, |inner, cx| inner.poll_write(cx, buf))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.write_with(cx, |inner, cx| inner.poll_flush(cx))
    }

    /// Goes through after a cut too: it is how the peer learns the stream is over.
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut lock(&self.state).inner {
            Some(inner) => Pin::new(inner).poll_shutdown(cx),
            None => aborted(),
        }
    }
}

impl Drop for Cuttable {
    /// Before `_open` goes: once the cutter knows, the stream is closed.
    fn drop(&mut self) {
        let inner = lock(&self.state).inner.take();
        drop(inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_cut_ends_a_pending_read_and_later_writes() {
        let (near, mut far) = tokio::io::duplex(64);
        let (stream, cutter) = cuttable(near);
        let (mut read, mut write) = tokio::io::split(stream);
        write.write_all(b"hi").await.unwrap();
        let mut two = [0; 2];
        far.read_exact(&mut two).await.unwrap();
        let reading = tokio::spawn(async move { read.read_u8().await });
        tokio::task::yield_now().await;
        drop(cutter);
        let err = reading.await.unwrap().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::ConnectionAborted);
        assert!(write.write_all(b"x").await.is_err());
    }

    #[tokio::test]
    async fn a_hang_up_is_seen_while_nobody_reads_and_loses_nothing() {
        let (near, mut far) = tokio::io::duplex(64);
        let (mut stream, cutter) = cuttable(near);
        // Given up with a byte read ahead: a pending read gets it.
        let reading = tokio::spawn(async move {
            let first = stream.read_u8().await.unwrap();
            (first, stream)
        });
        tokio::task::yield_now().await;
        {
            let hung_up = cutter.hung_up();
            tokio::pin!(hung_up);
            assert!(futures_now(&mut hung_up).await.is_none());
            far.write_all(b"a").await.unwrap();
            assert!(futures_now(&mut hung_up).await.is_none());
        }
        let (first, mut stream) = reading.await.unwrap();
        assert_eq!(first, b'a');

        far.write_all(b"bc").await.unwrap();
        drop(far);
        cutter.hung_up().await;
        let mut rest = Vec::new();
        stream.read_to_end(&mut rest).await.unwrap();
        assert_eq!(rest, b"bc");
    }

    async fn futures_now<F: Future + Unpin>(future: &mut F) -> Option<F::Output> {
        tokio::time::timeout(Duration::from_millis(10), future)
            .await
            .ok()
    }

    #[tokio::test]
    async fn a_cutter_sees_the_stream_let_go() {
        let (near, _far) = tokio::io::duplex(64);
        let (stream, mut cutter) = cuttable(near);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), cutter.closed())
                .await
                .is_err()
        );
        drop(stream);
        cutter.closed().await;
        assert!(!cutter.armed);
    }

    #[tokio::test]
    async fn a_server_flooding_a_stalled_handshake_is_dropped() {
        let (channel, mut server) = tokio::io::duplex(1024);
        let (_ready, handshake) = watch::channel(false);
        let mut user = read_ahead(channel, handshake);
        let flood = vec![7; AHEAD * 2];
        assert!(server.write_all(&flood).await.is_err());
        // What fitted is still delivered, then the stream ends.
        let mut got = Vec::new();
        user.read_to_end(&mut got).await.unwrap();
        assert!(got.len() <= AHEAD);
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_that_reads_nothing_does_not_hold_a_dropped_stream() {
        let (channel, mut server) = tokio::io::duplex(1024);
        let (_ready, open) = watch::channel(true);
        let mut user = read_ahead(channel, open);
        let fill = vec![7; AHEAD * 4];
        let full = tokio::time::timeout(Duration::from_secs(1), user.write_all(&fill)).await;
        assert!(full.is_err());
        drop(user);
        tokio::time::sleep(FLUSH * 2).await;
        assert!(server.write_all(b"x").await.is_err());
    }

    #[tokio::test]
    async fn a_slow_user_of_an_open_connection_loses_nothing() {
        let (channel, mut server) = tokio::io::duplex(1024);
        let (_ready, open) = watch::channel(true);
        let mut user = read_ahead(channel, open);
        let sent = tokio::spawn(async move {
            server.write_all(&vec![7; AHEAD * 2]).await.unwrap();
            let mut two = [0; 2];
            server.read_exact(&mut two).await.unwrap();
            two
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut got = vec![0; AHEAD * 2];
        user.read_exact(&mut got).await.unwrap();
        user.write_all(b"ok").await.unwrap();
        assert_eq!(&sent.await.unwrap(), b"ok");
    }

    #[tokio::test]
    async fn a_backlog_takes_about_the_memory_of_its_bytes() {
        for sizes in [
            &[1][..],
            &[15],
            &[16],
            &[1, CHUNK],
            &[CHUNK / 2 + 1],
            &[CHUNK],
        ] {
            let backlog = Backlog::default();
            let mut sent = Vec::new();
            for size in sizes.iter().cycle() {
                if sent.len() >= AHEAD * 4 {
                    break;
                }
                let packet = vec![(sent.len() % 251) as u8; *size];
                sent.extend_from_slice(&packet);
                assert_eq!(backlog.put(&packet), sent.len());
            }
            let (chunks, held) = {
                let chunks = &backlog.queue().chunks;
                (
                    chunks.len(),
                    chunks.iter().map(Vec::capacity).sum::<usize>(),
                )
            };
            assert!(chunks <= 2 * sent.len() / CHUNK + 1, "{sizes:?}: {chunks}");
            assert!(held <= sent.len() + CHUNK, "{sizes:?}: {held}");

            backlog.end();
            let mut got = Vec::new();
            while let Some(data) = backlog.next().await {
                got.extend(data);
            }
            assert!(got == sent, "{sizes:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_user_that_stops_taking_data_is_dropped() {
        let (channel, mut server) = tokio::io::duplex(1024);
        let (_ready, open) = watch::channel(true);
        let _user = read_ahead(channel, open);
        let start = tokio::time::Instant::now();
        let flood = vec![7; BACKLOG + AHEAD * 4];
        assert!(server.write_all(&flood).await.is_err());
        assert!(start.elapsed() < STALL * 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_transfer_larger_than_the_backlog_loses_nothing() {
        let (channel, mut server) = tokio::io::duplex(1024);
        let (_ready, open) = watch::channel(true);
        let mut user = read_ahead(channel, open);
        let sent: Vec<u8> = (0..BACKLOG + AHEAD * 8).map(|i| (i % 251) as u8).collect();
        let expected = sent.clone();
        let sending = tokio::spawn(async move {
            server.write_all(&sent).await.unwrap();
        });
        let mut got = Vec::new();
        let mut buf = vec![0; STALL_BYTES];
        // Slower than the server at every moment, and with the backlog full for minutes.
        while got.len() < AHEAD * 6 {
            tokio::time::sleep(STALL / 3).await;
            user.read_exact(&mut buf).await.unwrap();
            got.extend_from_slice(&buf);
        }
        user.read_to_end(&mut got).await.unwrap();
        sending.await.unwrap();
        assert!(got == expected);
    }
}
