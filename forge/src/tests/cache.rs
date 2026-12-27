use bytes::Bytes;
use futures_core::Stream;
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use super::fs::next_temporaries;
use super::{symlink, TempDir};
use crate::cache::Cache;
use crate::stream::ByteStream;

/// A test's directory, and the cache directory in it, which the cache
/// creates on its first write.
fn temp_dir(name: &str) -> (TempDir, PathBuf) {
  let tmp = TempDir::new(&format!("cache-{name}"));
  let dir = tmp.join("cache");
  (tmp, dir)
}

struct VecStream(VecDeque<Result<Bytes, io::Error>>);

impl Stream for VecStream {
  type Item = Result<Bytes, io::Error>;

  fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    Poll::Ready(self.0.pop_front())
  }
}

fn body(chunks: &[&[u8]]) -> ByteStream {
  Box::pin(VecStream(chunks.iter().map(|c| Ok(Bytes::copy_from_slice(c))).collect()))
}

fn failing_body(chunks: &[&[u8]]) -> ByteStream {
  let mut items: VecDeque<Result<Bytes, io::Error>> = chunks.iter().map(|c| Ok(Bytes::copy_from_slice(c))).collect();
  items.push_back(Err(io::Error::other("connection reset")));
  Box::pin(VecStream(items))
}

async fn next_chunk(s: &mut ByteStream) -> Option<Result<Bytes, io::Error>> {
  std::future::poll_fn(|cx| s.as_mut().poll_next(cx)).await
}

/// Drains a stream, returning the concatenated bytes and whether it ended in
/// an error.
async fn drain(mut s: ByteStream) -> (Vec<u8>, bool) {
  let mut out = Vec::new();
  while let Some(item) = next_chunk(&mut s).await {
    match item {
      Ok(chunk) => out.extend_from_slice(&chunk),
      Err(_) => return (out, true),
    }
  }
  (out, false)
}

/// Commit happens in a background writer task; poll until the entry appears.
async fn wait_for_entry(cache: &Cache, key: &str) -> (Vec<u8>, Vec<u8>) {
  for _ in 0..200 {
    if let Some((meta, body)) = cache.lookup(key).await {
      let (bytes, errored) = drain(body).await;
      assert!(!errored, "cached body errored");
      return (meta, bytes);
    }
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  panic!("entry for {key} never committed");
}

/// A background task makes the writer's temp file and removes it. Wait
/// (bounded) until the directory holds `count` files. A test that waits for
/// none has to see the temp file first: before it, the directory is empty too.
async fn wait_for_files(dir: &std::path::Path, count: usize) {
  for _ in 0..200 {
    if std::fs::read_dir(dir).map(|rd| rd.count()).unwrap_or(0) == count {
      return;
    }
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  panic!("cache dir {} never held {count} files", dir.display());
}

#[tokio::test]
async fn scan_lists_committed_entries() {
  let (tmp, dir) = temp_dir("scan");
  let cache = Cache::new(dir.clone(), 1024 * 1024);
  let tee = cache.store("k1", b"meta1".to_vec(), body(&[b"abc"]));
  drain(tee).await;
  wait_for_entry(&cache, "k1").await;
  // A stray tmp file (an in-flight writer) is not an entry.
  std::fs::write(dir.join("deadbeef.123-4.tmp"), b"partial").expect("tmp file");

  let entries = crate::cache::scan(&dir);
  assert_eq!(entries.len(), 1);
  assert_eq!(entries[0].meta, b"meta1");
  // Length prefix + meta + body.
  assert_eq!(entries[0].size, 4 + 5 + 3);

  // A missing dir is an empty cache.
  assert!(crate::cache::scan(&tmp.join("missing")).is_empty());
}

/// What is at a name that a writer tries for its temporary is not followed.
#[tokio::test]
async fn a_store_does_not_follow_a_symlink_at_its_temporary_name() {
  let (tmp, dir) = temp_dir("planted");
  let cache = Cache::new(dir.clone(), 1024 * 1024);
  drain(cache.store("k", b"old".to_vec(), body(&[b"old"]))).await;
  wait_for_entry(&cache, "k").await;
  let entry = std::fs::read_dir(&dir).expect("the cache").next().expect("the entry").expect("the entry").path();
  let elsewhere = tmp.join("elsewhere");
  std::fs::write(&elsewhere, b"theirs").expect("write");
  for name in next_temporaries(&entry, ore::file_new::MAX_BESIDE_NAMES / 2) {
    if !symlink(&elsewhere, &name) {
      return;
    }
  }
  drain(cache.store("k", b"new".to_vec(), body(&[b"new"]))).await;
  // The entry that is there stays until the new one takes its place.
  for _ in 0..200 {
    if wait_for_entry(&cache, "k").await.0 == b"new" {
      break;
    }
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  assert_eq!(wait_for_entry(&cache, "k").await, (b"new".to_vec(), b"new".to_vec()));
  assert!(!std::fs::symlink_metadata(&entry).expect("meta").is_symlink());
  assert_eq!(std::fs::read(&elsewhere).expect("read"), b"theirs");
}

#[tokio::test]
async fn roundtrip() {
  let (_tmp, dir) = temp_dir("roundtrip");
  let cache = Cache::new(dir, 1024 * 1024);
  let tee = cache.store("k", b"meta-blob".to_vec(), body(&[b"hello ", b"world"]));
  let (passthrough, errored) = drain(tee).await;
  assert!(!errored);
  assert_eq!(passthrough, b"hello world");

  let (meta, bytes) = wait_for_entry(&cache, "k").await;
  assert_eq!(meta, b"meta-blob");
  assert_eq!(bytes, b"hello world");
  assert!(cache.lookup("other-key").await.is_none());
}

#[tokio::test]
async fn no_commit_on_body_error() {
  let (_tmp, dir) = temp_dir("body-error");
  let cache = Cache::new(dir.clone(), 1024 * 1024);
  let mut tee = cache.store("k", b"m".to_vec(), failing_body(&[b"partial"]));
  let first = next_chunk(&mut tee).await.expect("first chunk").expect("first chunk ok");
  // The consumer sees exactly what the network delivered, error included.
  assert_eq!(&first[..], b"partial");
  wait_for_files(&dir, 1).await;
  assert_eq!(drain(tee).await, (vec![], true));

  // Nothing committed and the temp file is cleaned up.
  wait_for_files(&dir, 0).await;
  assert!(cache.lookup("k").await.is_none());
}

#[tokio::test]
async fn no_commit_on_abandoned_stream() {
  let (_tmp, dir) = temp_dir("abandoned");
  let cache = Cache::new(dir.clone(), 1024 * 1024);
  let mut tee = cache.store("k", b"m".to_vec(), body(&[b"first", b"second"]));
  let first = next_chunk(&mut tee).await.expect("first chunk").expect("first chunk ok");
  assert_eq!(&first[..], b"first");
  wait_for_files(&dir, 1).await;
  drop(tee);

  wait_for_files(&dir, 0).await;
  assert!(cache.lookup("k").await.is_none());
}

#[tokio::test]
async fn per_entry_cap_aborts_write_not_consumer() {
  // max 100 -> per-entry cap 25; a 30-byte body is passed through untouched
  // but never cached.
  let (_tmp, dir) = temp_dir("entry-cap");
  let cache = Cache::new(dir, 100);
  let tee = cache.store("k", b"m".to_vec(), body(&[&[0u8; 15], &[1u8; 15]]));
  let (passthrough, errored) = drain(tee).await;
  assert!(!errored);
  assert_eq!(passthrough.len(), 30);

  tokio::time::sleep(Duration::from_millis(100)).await;
  assert!(cache.lookup("k").await.is_none());
}

#[tokio::test]
async fn lru_eviction_prefers_recently_used() {
  // Entry file = 4 (meta len) + 1 (meta) + 10 (body) = 15 bytes; cap 80 holds
  // five entries (75), a sixth (90) evicts the least recently used.
  let (_tmp, dir) = temp_dir("lru");
  let cache = Cache::new(dir, 80);
  for key in ["k1", "k2", "k3", "k4", "k5"] {
    let tee = cache.store(key, b"m".to_vec(), body(&[&[7u8; 10]]));
    drain(tee).await;
    wait_for_entry(&cache, key).await;
    // mtime is the LRU clock; keep the write order distinguishable.
    tokio::time::sleep(Duration::from_millis(20)).await;
  }

  // Touch k1 so k2 becomes the least recently used.
  assert!(cache.lookup("k1").await.is_some());
  tokio::time::sleep(Duration::from_millis(20)).await;

  let tee = cache.store("k6", b"m".to_vec(), body(&[&[7u8; 10]]));
  drain(tee).await;
  wait_for_entry(&cache, "k6").await;

  assert!(cache.lookup("k2").await.is_none(), "least recently used entry should be evicted");
  assert!(cache.lookup("k1").await.is_some(), "recently touched entry should survive");
  assert!(cache.lookup("k5").await.is_some());
}
