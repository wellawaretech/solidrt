use std::future::poll_fn;

use crate::stream::{check_declared, from_bytes, ByteStream, CappedBuf};

async fn drain(mut stream: ByteStream) -> Vec<Vec<u8>> {
  let mut chunks = Vec::new();
  while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
    chunks.push(item.expect("a one-shot stream never errors").to_vec());
  }
  chunks
}

#[tokio::test]
async fn from_bytes_is_one_chunk_then_end() {
  assert_eq!(drain(from_bytes(b"abc".to_vec())).await, vec![b"abc".to_vec()]);
}

#[tokio::test]
async fn from_bytes_empty_ends_at_once() {
  // No empty chunk: a consumer sees the end straight away.
  assert!(drain(from_bytes(Vec::new())).await.is_empty());
}

#[test]
fn a_declared_length_over_the_cap_fails_with_the_cap() {
  assert_eq!(check_declared(10, Some(10)), Ok(()));
  assert_eq!(check_declared(11, Some(10)), Err(10));
  assert_eq!(check_declared(u64::MAX, None), Ok(()));
}

#[test]
fn a_capped_buffer_refuses_the_chunk_past_its_cap() {
  let mut buf = CappedBuf::new(Some(5));
  assert_eq!(buf.push(b"abc"), Ok(()));
  assert_eq!(buf.push(b"def"), Err(5));
  assert_eq!(buf.push(b"de"), Ok(()));
  assert_eq!(buf.into_vec(), b"abcde".to_vec());
  let mut free = CappedBuf::new(None);
  assert_eq!(free.push(&[0; 1024]), Ok(()));
}
