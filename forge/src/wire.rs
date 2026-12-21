//! What one write hands the kernel: at most `WRITE_MAX_BYTES`, and
//! `WRITE_MAX_BYTES_CLOSING` while a connection's close is armed.
//!
//! A socket's send buffer bounds what the kernel holds for a peer that does
//! not read, but not in the same way on every platform. Linux takes what
//! fits in the buffer. Windows takes a whole non-blocking send while what it
//! holds is under the buffer, whatever the size of the send: one unbounded
//! write of a 64 MiB message puts all of it in the kernel, the writer sees
//! no backpressure, and what it reads as progress (a closing WebSocket's
//! stall timer) comes in bursts of one write. With writes bounded, the
//! kernel holds at most its send buffer plus `WRITE_MAX_BYTES` on every
//! platform.
//!
//! The bound is also the grain of the progress a closing WebSocket's stall
//! timer sees on Windows: the kernel takes nothing more until what it holds
//! drains under its send buffer, so a peer reading slower than one bound per
//! `CLOSE_GRACE` (64 KiB per 3 s) would look stalled. Once the close is
//! armed (`CloseArmed`: the socket's writer takes a message after
//! `close()`, its close clock starts, or the server stops) the bound drops
//! to `WRITE_MAX_BYTES_CLOSING` (the same rule on every platform, plain and
//! over TLS), so on Windows a reader down to about 16 KiB per `CLOSE_GRACE`
//! counts as reading. What one write handed the kernel before the close
//! (at most one `WRITE_MAX_BYTES` past the send buffer) must still drain in
//! the first `CLOSE_GRACE`. On Linux the grain is the kernel's own (it
//! wakes a writer when a part of its send buffer is free), which a smaller
//! bound does not make finer.
//!
//! The writers that hand a socket bytes of any size go through
//! `BoundedWrite`: the HTTP server's connections and the WebSocket client's
//! (beneath TLS, where it bounds the ciphertext), and flux:net's plain TCP
//! write half. A TLS stream writes at most its record buffer (rustls's
//! default, 64 KiB, plus the records' overhead) per write on its own.
//! fetch's uploads through reqwest are not bounded: reqwest's connector
//! hands back a sealed connection, so its transport cannot be wrapped, and
//! over plain http hyper hands the kernel a whole body chunk. What that
//! costs is kernel memory on Windows; no timer reads an upload's progress.

use std::io::IoSlice;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// The most bytes one write hands the transport: the overshoot a Windows
/// socket may hold past its send buffer. Each bound is a syscall: on Linux
/// (release, loopback) this one costs a 256 MiB download about +0.5%
/// buffered and +1% streamed against unbounded writes, where 16 KiB cost
/// +5% to +10%.
pub(crate) const WRITE_MAX_BYTES: usize = 64 * 1024;

/// The bound while a connection's close is armed: one TLS record's
/// plaintext (2^14 bytes), so the grain of a closing socket's progress on
/// Windows lets a reader of 16 KiB per `CLOSE_GRACE` count as reading. A
/// close moves at most what was queued, so its syscalls cost little.
#[cfg(feature = "http")]
pub(crate) const WRITE_MAX_BYTES_CLOSING: usize = 16 * 1024;

/// That a connection's close is armed: set by each armer (a WebSocket's
/// writer or close clock; arming again changes nothing, and nothing
/// disarms it), and read by the connection's
/// `BoundedWrite` on every write, on another task.
#[cfg(feature = "http")]
#[derive(Clone, Default)]
pub(crate) struct CloseArmed(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(feature = "http")]
impl CloseArmed {
  pub(crate) fn arm(&self) {
    self.0.store(true, std::sync::atomic::Ordering::Relaxed);
  }

  fn is_armed(&self) -> bool {
    self.0.load(std::sync::atomic::Ordering::Relaxed)
  }
}

/// The most slices one vectored write hands on: more than the writers
/// above gather (hyper's queue, rustls's records); the rest wait for the
/// next write.
const VECTORED_SLICES_MAX: usize = 64;

/// A byte stream whose writes hand the stream beneath at most
/// `WRITE_MAX_BYTES` each (`WRITE_MAX_BYTES_CLOSING` once its connection's
/// close is armed); reads and the rest pass through.
pub(crate) struct BoundedWrite<T> {
  inner: T,
  #[cfg(feature = "http")]
  close_armed: Option<CloseArmed>,
}

impl<T> BoundedWrite<T> {
  pub(crate) fn new(inner: T) -> BoundedWrite<T> {
    BoundedWrite {
      inner,
      #[cfg(feature = "http")]
      close_armed: None,
    }
  }

  /// Bounded by `WRITE_MAX_BYTES_CLOSING` once `close_armed` is armed.
  #[cfg(feature = "http")]
  pub(crate) fn armed_by(inner: T, close_armed: CloseArmed) -> BoundedWrite<T> {
    BoundedWrite { inner, close_armed: Some(close_armed) }
  }

  /// The bound of the next write.
  fn bound(&self) -> usize {
    #[cfg(feature = "http")]
    if self.close_armed.as_ref().is_some_and(CloseArmed::is_armed) {
      return WRITE_MAX_BYTES_CLOSING;
    }
    WRITE_MAX_BYTES
  }

  /// The stream beneath (flux:net's start of TLS takes it back).
  #[cfg(any(feature = "tls", test))]
  pub(crate) fn into_inner(self) -> T {
    self.inner
  }
}

impl<T: AsyncRead + Unpin> AsyncRead for BoundedWrite<T> {
  fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_read(cx, buf)
  }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for BoundedWrite<T> {
  fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
    let data = &data[..data.len().min(self.bound())];
    Pin::new(&mut self.inner).poll_write(cx, data)
  }

  /// The leading slices up to the bound, the last one cut to fill it, so
  /// a small head and a large body (hyper's headers and a buffered body)
  /// still go out in one write. At most `VECTORED_SLICES_MAX` slices, on
  /// the stack.
  fn poll_write_vectored(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    bufs: &[IoSlice<'_>],
  ) -> Poll<std::io::Result<usize>> {
    let bound = self.bound();
    let total: usize = bufs.iter().map(|buf| buf.len()).sum();
    if total <= bound && bufs.len() <= VECTORED_SLICES_MAX {
      return Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
    }
    let mut bounded = [IoSlice::new(&[]); VECTORED_SLICES_MAX];
    let (mut left, mut count) = (bound, 0);
    for buf in bufs.iter().take(VECTORED_SLICES_MAX) {
      if left == 0 {
        break;
      }
      let take = buf.len().min(left);
      bounded[count] = IoSlice::new(&buf[..take]);
      count += 1;
      left -= take;
    }
    Pin::new(&mut self.inner).poll_write_vectored(cx, &bounded[..count])
  }

  fn is_write_vectored(&self) -> bool {
    self.inner.is_write_vectored()
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}
