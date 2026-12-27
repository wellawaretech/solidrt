use std::io;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf};

use super::{bytes, run, run_paused};
use crate::ssh::transport::{End, Switch, Transport};
use crate::ssh::{SshErrorCode, SSH_AHEAD_BASE_BYTES};

/// What a pipe between the two sides holds: far less than each test sends.
const PIPE_BYTES: usize = 4 * 1024;
const STALL: Duration = Duration::from_secs(60);

fn pair(stall: Option<Duration>) -> (Switch, Transport, DuplexStream) {
  let (near, far) = tokio::io::duplex(PIPE_BYTES);
  let switch = Switch::new();
  let transport = switch.connect(Box::new(near), stall);
  (switch, transport, far)
}

#[test]
fn two_sides_that_write_before_they_read_both_finish() {
  run(async {
    let (switch, mut near, mut far) = pair(None);
    let size = SSH_AHEAD_BASE_BYTES + 512 * 1024;
    switch.credit().fetch_add(512 * 1024, Ordering::Relaxed);
    let (from_near, from_far) = (bytes(size, 1), bytes(size, 2));
    let sent = from_far.clone();
    let peer = tokio::spawn(async move {
      far.write_all(&sent).await.expect("the peer writes");
      let mut got = vec![0; size];
      far.read_exact(&mut got).await.expect("the peer reads");
      got
    });
    near.write_all(&from_near).await.expect("this side writes");
    let mut got = vec![0; size];
    near.read_exact(&mut got).await.expect("this side reads");
    assert!(got == from_far, "the read-ahead keeps every byte in order");
    assert!(peer.await.expect("the peer") == from_near);
  });
}

/// The read-ahead takes what the credit allows and no more, so a peer that
/// sends without a window fills no memory.
#[test]
fn a_waiting_write_reads_ahead_no_further_than_the_credit() {
  run_paused(async {
    for credit in [0, 1024 * 1024] {
      let (switch, mut near, far) = pair(Some(STALL));
      switch.credit().fetch_add(credit, Ordering::Relaxed);
      let (_unread, mut flood) = tokio::io::split(far);
      let flood = tokio::spawn(async move {
        let mut sent = 0;
        while let Ok(count) = flood.write(&[0; 1024]).await {
          sent += count;
        }
        sent
      });
      near.write_all(&bytes(2 * PIPE_BYTES, 1)).await.expect_err("nobody reads this write");
      let sent = flood.await.expect("the flood ends with the stream");
      let most = SSH_AHEAD_BASE_BYTES + credit;
      assert!((most..most + 16 * 1024 + 2 * PIPE_BYTES).contains(&sent), "{sent} bytes with a credit of {credit}");
    }
  });
}

/// The end of the stream that a read-ahead meets comes after what was read,
/// and the write goes on.
#[test]
fn the_end_of_the_stream_waits_behind_what_was_read_ahead() {
  run(async {
    let (_switch, mut near, far) = pair(None);
    let (from_near, from_far) = (bytes(64 * 1024, 1), bytes(64 * 1024, 2));
    let sent = from_far.clone();
    let peer = tokio::spawn(async move {
      let (mut read, mut write) = tokio::io::split(far);
      write.write_all(&sent).await.expect("the peer writes");
      write.shutdown().await.expect("the peer ends its side");
      let mut got = vec![0; 64 * 1024];
      read.read_exact(&mut got).await.expect("the peer reads");
      got
    });
    near.write_all(&from_near).await.expect("this side writes");
    assert!(peer.await.expect("the peer") == from_near);
    let mut got = Vec::new();
    near.read_to_end(&mut got).await.expect("the stream ends");
    assert!(got == from_far);
  });
}

/// A stream whose writes wait, with one read and then an error.
struct Breaks(bool);

impl AsyncRead for Breaks {
  fn poll_read(mut self: Pin<&mut Self>, _: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
    if std::mem::replace(&mut self.0, true) {
      return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
    }
    buf.put_slice(b"last words");
    Poll::Ready(Ok(()))
  }
}

impl AsyncWrite for Breaks {
  fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, _: &[u8]) -> Poll<io::Result<usize>> {
    Poll::Pending
  }
  fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
    Poll::Pending
  }
  fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
    Poll::Pending
  }
}

/// Without a read of russh, and what came before the end stays for it.
#[test]
fn a_peer_that_leaves_is_seen_without_a_reader() {
  run(async {
    let (switch, mut near, mut far) = pair(None);
    far.write_all(b"goodbye").await.expect("the peer writes");
    let early = tokio::time::timeout(Duration::from_millis(50), switch.peer_left()).await;
    early.expect_err("the peer is there");
    // A reader that waits meanwhile is not forgotten.
    let mut said = [0; 7];
    near.read_exact(&mut said).await.expect("what the peer said");
    let (_, read) = tokio::join!(
      async {
        let _ = tokio::time::timeout(Duration::from_millis(50), switch.peer_left()).await;
      },
      async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        far.write_all(b"goodbye").await.expect("the peer writes");
        near.read_exact(&mut said).await
      }
    );
    read.expect("what the peer said");
    far.write_all(b"at last").await.expect("the peer writes");
    drop(far);
    switch.peer_left().await;
    let mut rest = Vec::new();
    near.read_to_end(&mut rest).await.expect("the rest and the end");
    assert_eq!((&said[..], &rest[..]), (&b"goodbye"[..], &b"at last"[..]));
    switch.trip(End::Closed);
    switch.peer_left().await;
  });
}

#[test]
fn an_error_waits_behind_what_was_read_ahead() {
  run_paused(async {
    let mut transport = Switch::new().connect(Box::new(Breaks(false)), None);
    let write = tokio::time::timeout(STALL, transport.write_all(b"x")).await;
    assert!(write.is_err(), "the write still waits");
    let mut got = [0; 32];
    assert_eq!(transport.read(&mut got).await.expect("what came before the error"), 10);
    let error = transport.read(&mut got).await.expect_err("the error");
    assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
    assert_eq!(transport.read(&mut got).await.expect("the end"), 0);
  });
}

#[test]
fn a_write_without_progress_ends_the_session() {
  run_paused(async {
    let (switch, mut near, mut far) = pair(Some(STALL));
    let started = tokio::time::Instant::now();
    near.write_all(&bytes(2 * PIPE_BYTES, 1)).await.expect_err("nobody reads");
    assert_eq!(started.elapsed().as_secs(), STALL.as_secs());
    assert_eq!(switch.ended().await, End::Stalled);
    let mut rest = Vec::new();
    far.read_to_end(&mut rest).await.expect("the peer sees the stream close");
    assert_eq!(rest.len(), PIPE_BYTES);
  });
}

/// Slow is not stalled: each part that goes out starts the time again.
#[test]
fn a_slow_write_goes_on() {
  run_paused(async {
    let (_switch, mut near, mut far) = pair(Some(STALL));
    let size = 8 * PIPE_BYTES;
    let peer = tokio::spawn(async move {
      let mut part = vec![0; PIPE_BYTES];
      for _ in 0..8 {
        tokio::time::sleep(STALL * 3 / 4).await;
        far.read_exact(&mut part).await.expect("the peer reads a part");
      }
    });
    near.write_all(&bytes(size, 1)).await.expect("the write ends");
    peer.await.expect("the peer");
  });
}

#[test]
fn a_trip_wakes_what_waits_and_closes_the_stream() {
  run(async {
    let (switch, near, mut far) = pair(None);
    let (mut read, mut write) = tokio::io::split(near);
    let reader = tokio::spawn(async move { read.read_u8().await });
    // Fills the pipe, so the write waits too.
    let writer = tokio::spawn(async move { write.write_all(&bytes(2 * PIPE_BYTES, 1)).await });
    let mut first = [0; 1];
    far.read_exact(&mut first).await.expect("the write began");
    let other = switch.clone();
    std::thread::spawn(move || other.trip(End::Closed)).join().expect("a trip from another thread");
    assert_eq!(reader.await.expect("the reader").expect_err("the read fails").kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(writer.await.expect("the writer").expect_err("the write fails").kind(), io::ErrorKind::BrokenPipe);
    switch.gone().await;
    let mut rest = Vec::new();
    far.read_to_end(&mut rest).await.expect("the peer sees the stream close");
  });
}

#[test]
fn the_first_reason_wins() {
  run(async {
    let (switch, _near, _far) = pair(None);
    assert!(switch.close());
    assert!(!switch.close());
    switch.trip(End::Timeout);
    assert_eq!(switch.ended().await, End::Closed);
  });
}

/// russh reports why a session ended only after a shutdown that succeeds,
/// so the shutdown succeeds on a dead stream too and names no reason.
#[test]
fn a_shutdown_always_succeeds_and_leaves_the_reason_open() {
  run(async {
    let switch = Switch::new();
    let mut transport = switch.connect(Box::new(Breaks(false)), None);
    transport.shutdown().await.expect("a stream that never shuts down");
    switch.gone().await;
    assert!(switch.close(), "the shutdown recorded a reason");
  });
}

/// The peer gets the goodbye and the end of the stream, and can still send
/// until it closes too.
#[test]
fn a_closed_session_lingers_until_the_peer_is_done() {
  run_paused(async {
    let (switch, mut near, mut far) = pair(None);
    let started = tokio::time::Instant::now();
    assert!(switch.close());
    let goodbye = async {
      near.write_all(b"goodbye").await.expect("the stream is still there");
      near.shutdown().await.expect("russh's end");
      drop(near);
      true
    };
    let peer = async {
      // More than the pipe holds, so all of it was read or this waits.
      far.write_all(&bytes(4 * PIPE_BYTES, 1)).await.expect("this side still reads");
      let mut got = Vec::new();
      far.read_to_end(&mut got).await.expect("the end of this side");
      assert_eq!(got, b"goodbye");
      far.write_all(&bytes(4 * PIPE_BYTES, 1)).await.expect("this side reads after its own end");
      tokio::time::sleep(STALL / 2).await;
      drop(far);
    };
    tokio::join!(switch.linger(STALL, goodbye), peer);
    assert_eq!(started.elapsed(), STALL / 2, "it ends with the peer, not with the grace");
  });
}

/// A peer that sends for ever, one that never ends, and a goodbye that does
/// not go out.
#[test]
fn the_lingering_has_an_end() {
  run_paused(async {
    for (floods, goes_out) in [(true, true), (false, true), (false, false)] {
      let (switch, near, mut far) = pair(None);
      let started = tokio::time::Instant::now();
      assert!(switch.close());
      let goodbye = async move {
        if !goes_out {
          std::future::pending::<()>().await;
        }
        drop(near);
        true
      };
      let peer = tokio::spawn(async move {
        while floods && far.write_all(&[0; 1024]).await.is_ok() {
          tokio::time::sleep(STALL / 100).await;
        }
        let mut got = Vec::new();
        far.read_to_end(&mut got).await.expect("this side ends");
        if goes_out && !floods {
          // russh let go of the stream without a shutdown.
          assert_eq!(started.elapsed(), Duration::ZERO, "the peer hears of the end at once");
        }
        tokio::time::sleep(2 * STALL).await;
        far.write_all(b"x").await.expect_err("the stream is closed");
      });
      switch.linger(STALL, goodbye).await;
      assert_eq!(started.elapsed(), STALL);
      peer.await.expect("the peer");
      // Until here: the switch holds no stream after the grace.
      drop(switch);
    }
  });
}

/// Over a socket: the peer sent bytes that this side never read when it
/// closes, which resets a socket that does not linger.
#[test]
fn a_goodbye_arrives_past_unread_bytes() {
  run(async {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("a listener");
    let address = listener.local_addr().expect("its address");
    let (near, far) = tokio::join!(tokio::net::TcpStream::connect(address), listener.accept());
    let (near, mut far) = (near.expect("a connection"), far.expect("a connection").0);
    let switch = Switch::new();
    let mut transport = switch.connect(Box::new(near), None);
    far.write_all(&bytes(PIPE_BYTES, 1)).await.expect("the peer writes");
    assert!(switch.close());
    let goodbye = async {
      transport.write_all(b"goodbye").await.expect("the goodbye goes out");
      transport.shutdown().await.expect("russh's end");
      drop(transport);
      true
    };
    let peer = async {
      switch.gone().await;
      // A reset socket refuses one of these, and drops what it holds.
      for seed in 2..4 {
        far.write_all(&bytes(PIPE_BYTES, seed)).await.expect("this side still reads");
      }
      let mut got = Vec::new();
      far.read_to_end(&mut got).await.expect("the goodbye arrives");
      assert_eq!(got, b"goodbye");
      drop(far);
    };
    // Longer than the test may take: the peer ends this.
    tokio::join!(switch.linger(super::TEST_MAX * 2, goodbye), peer);
  });
}

/// Only a `close` lingers.
#[test]
fn a_trip_does_not_linger() {
  run_paused(async {
    let (switch, near, mut far) = pair(None);
    switch.trip(End::Timeout);
    drop(near);
    far.write_all(b"x").await.expect_err("the stream is closed");
  });
}

/// A stream that comes after the trip (a TCP connect that was under way) is
/// closed.
#[test]
fn a_tripped_switch_takes_no_stream() {
  run(async {
    let (near, mut far) = tokio::io::duplex(PIPE_BYTES);
    let switch = Switch::new();
    switch.trip(End::Closed);
    let mut transport = switch.connect(Box::new(near), None);
    transport.write_all(b"x").await.expect_err("no stream");
    assert_eq!(far.read(&mut [0; 1]).await.expect("the peer sees the stream close"), 0);
  });
}

/// However russh lets go of the transport, the stream closes.
#[test]
fn a_dropped_transport_closes_the_stream() {
  run(async {
    let (switch, near, mut far) = pair(None);
    drop(near);
    assert_eq!(far.read(&mut [0; 1]).await.expect("the peer sees the stream close"), 0);
    drop(switch);
  });
}

/// A reader in another task than the writer still gets what arrives: the
/// read-ahead took its place at the stream.
#[test]
fn a_waiting_reader_in_another_task_is_woken() {
  struct Count(std::sync::atomic::AtomicUsize);
  impl Wake for Count {
    fn wake(self: Arc<Self>) {
      self.0.fetch_add(1, Ordering::SeqCst);
    }
  }
  run(async {
    let (_switch, mut near, _far) = pair(None);
    let count = Arc::new(Count(0.into()));
    let reader = Waker::from(count.clone());
    let mut room = [0; 1];
    let read = Pin::new(&mut near).poll_read(&mut Context::from_waker(&reader), &mut ReadBuf::new(&mut room));
    assert!(read.is_pending());
    let writer = Waker::noop();
    let mut cx = Context::from_waker(writer);
    let full = bytes(PIPE_BYTES, 1);
    assert!(Pin::new(&mut near).poll_write(&mut cx, &full).is_ready());
    assert!(Pin::new(&mut near).poll_write(&mut cx, &full).is_pending());
    assert_eq!(count.0.load(Ordering::SeqCst), 1);
  });
}

#[test]
fn a_reason_becomes_an_error_with_its_phase() {
  for (end, code) in [
    (End::Closed, SshErrorCode::Disconnected),
    (End::Timeout, SshErrorCode::Timeout),
    (End::Stalled, SshErrorCode::Disconnected),
    (End::KeepAlive, SshErrorCode::Disconnected),
    (End::Gone, SshErrorCode::Disconnected),
  ] {
    let error = end.into_error("SSH login to a:22");
    assert_eq!(error.code, code);
    assert!(error.message.starts_with("SSH login to a:22: "), "{error}");
  }
}
