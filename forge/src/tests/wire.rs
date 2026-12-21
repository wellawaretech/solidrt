use std::io::IoSlice;

use tokio::io::AsyncWriteExt;

use crate::wire::{BoundedWrite, WRITE_MAX_BYTES};

#[tokio::test]
async fn a_write_hands_the_stream_at_most_the_bound() {
  let mut io = BoundedWrite::new(Vec::new());
  let big = vec![1; 2 * WRITE_MAX_BYTES];
  assert_eq!(io.write(&big).await.expect("write"), WRITE_MAX_BYTES);
  assert_eq!(io.write(&big[..3]).await.expect("small write"), 3);
  assert_eq!(io.into_inner().len(), WRITE_MAX_BYTES + 3);
}

#[tokio::test]
async fn a_vectored_write_fills_the_bound_cutting_the_last_slice() {
  let mut io = BoundedWrite::new(Vec::new());
  let half = vec![2; WRITE_MAX_BYTES / 2];
  let big = vec![3; WRITE_MAX_BYTES + 1];
  // A small head and a large body go out together, the body cut.
  let head = [IoSlice::new(&half[..10]), IoSlice::new(&big)];
  assert_eq!(io.write_vectored(&head).await.expect("head and body"), WRITE_MAX_BYTES);
  // Three halves: two whole, nothing of the third.
  let three = [IoSlice::new(&half), IoSlice::new(&half), IoSlice::new(&half)];
  assert_eq!(io.write_vectored(&three).await.expect("three halves"), WRITE_MAX_BYTES);
  // An empty slice ahead of one over the bound writes the bound's share of
  // that one, never nothing (a zero-byte write ends a write_all).
  let empty = [IoSlice::new(&[]), IoSlice::new(&big)];
  assert_eq!(io.write_vectored(&empty).await.expect("vectored write past an empty slice"), WRITE_MAX_BYTES);
  // Slices under the bound go as they are.
  let small = [IoSlice::new(&half[..1]), IoSlice::new(&half[..2])];
  assert_eq!(io.write_vectored(&small).await.expect("small vectored write"), 3);
  let written = io.into_inner();
  assert_eq!(written.len(), 3 * WRITE_MAX_BYTES + 3);
  assert_eq!(&written[..11], &[2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3]);
}

#[cfg(feature = "http")]
#[tokio::test]
async fn an_armed_close_drops_the_bound_to_the_closing_one() {
  use crate::wire::{CloseArmed, WRITE_MAX_BYTES_CLOSING};
  let close_armed = CloseArmed::default();
  let mut io = BoundedWrite::armed_by(Vec::new(), close_armed.clone());
  let big = vec![4; 2 * WRITE_MAX_BYTES];
  assert_eq!(io.write(&big).await.expect("write before the close"), WRITE_MAX_BYTES);
  close_armed.arm();
  assert_eq!(io.write(&big).await.expect("write while closing"), WRITE_MAX_BYTES_CLOSING);
  let head = [IoSlice::new(&big[..10]), IoSlice::new(&big)];
  assert_eq!(io.write_vectored(&head).await.expect("vectored write while closing"), WRITE_MAX_BYTES_CLOSING);
}
