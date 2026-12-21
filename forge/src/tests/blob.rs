use super::TempDir;
use crate::blob::{Blob, BlobError, BLOB_STREAM_CHUNK_BYTES};
use crate::fs::{set_assets_base, AssetsBase};
use std::collections::HashMap;

// A file of `bytes` in a directory of its own, named for the test; the
// file goes with the directory.
fn temp_file(tag: &str, bytes: &[u8]) -> (TempDir, String) {
  let dir = TempDir::new(&format!("blob-{tag}"));
  let path = dir.join("file");
  std::fs::write(&path, bytes).expect("write temp file");
  (dir, path.to_string_lossy().into_owned())
}

async fn collect(blob: &Blob) -> Result<Vec<u8>, BlobError> {
  let mut stream = blob.stream();
  let mut out = Vec::new();
  while let Some(chunk) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
    out.extend_from_slice(&chunk.map_err(|e| BlobError::of(&e))?);
  }
  Ok(out)
}

#[tokio::test]
async fn slice_and_concat_share_the_parts() {
  let joined = Blob::concat([Blob::from_bytes(&b"hello "[..]), Blob::from_bytes(&b"world"[..])]);
  assert_eq!(joined.size(), 11);
  assert_eq!(joined.read().await.expect("read"), b"hello world");
  // A slice across the two parts takes the end of one and the start of
  // the other.
  assert_eq!(joined.slice(4, 8).read().await.expect("read"), b"o wo");
  // A one-part slice is still the bytes it was cut from.
  let source = bytes::Bytes::from_static(b"shared bytes");
  let slice = Blob::from_bytes(source.clone()).slice(0, 6).as_single_bytes().expect("one part");
  assert_eq!(slice.as_ptr(), source.as_ptr());
}

#[tokio::test]
async fn slice_bounds_are_clamped() {
  let blob = Blob::from_bytes(&b"0123456789"[..]);
  assert_eq!(blob.slice(8, 100).read().await.expect("read"), b"89");
  assert_eq!(blob.slice(7, 3).size(), 0);
  assert_eq!(blob.slice(100, 200).size(), 0);
  assert_eq!(Blob::default().slice(0, 1).size(), 0);
}

#[tokio::test]
async fn a_file_part_is_read_and_streamed_from_disk() {
  let bytes: Vec<u8> = (0..BLOB_STREAM_CHUNK_BYTES * 2 + 7).map(|i| (i % 251) as u8).collect();
  let (_dir, path) = temp_file("read", &bytes);
  let (blob, stat) = Blob::from_file(&path).await.expect("from_file");
  assert_eq!(stat.size, bytes.len() as u64);
  assert_eq!(blob.size(), bytes.len() as u64);
  assert_eq!(blob.read().await.expect("read"), bytes);
  assert_eq!(collect(&blob).await.expect("stream"), bytes);
  // A slice of the file reads its own range.
  assert_eq!(blob.slice(10, 20).read().await.expect("read slice"), &bytes[10..20]);
  // Joined with memory parts, in order.
  let joined = Blob::concat([Blob::from_bytes(&b"<"[..]), blob.slice(0, 3), Blob::from_bytes(&b">"[..])]);
  assert_eq!(joined.read().await.expect("read joined"), [b"<", &bytes[0..3], b">"].concat());
}

#[tokio::test]
async fn a_changed_file_is_not_readable() {
  let (_dir, path) = temp_file("changed", b"before");
  let (blob, _) = Blob::from_file(&path).await.expect("from_file");
  std::fs::write(&path, b"after, and longer").expect("rewrite");
  assert!(matches!(blob.read().await, Err(BlobError::NotReadable(_))));
  assert!(matches!(collect(&blob).await, Err(BlobError::NotReadable(_))));
  // A file that is gone is not readable either.
  let (_dir, path) = temp_file("gone", b"here");
  let (blob, _) = Blob::from_file(&path).await.expect("from_file");
  std::fs::remove_file(&path).expect("remove");
  assert!(matches!(blob.read().await, Err(BlobError::NotReadable(_))));
}

#[tokio::test]
async fn a_directory_is_no_blob() {
  let dir = std::env::temp_dir();
  assert!(Blob::from_file(&dir.to_string_lossy()).await.is_err());
}

#[tokio::test]
async fn a_packed_asset_reads_its_range_of_the_image() {
  let (_dir, exe) = temp_file("packed", b"HEAD0123456789TAIL");
  let name = format!("assets/forge-blob-{}.bin", std::process::id());
  let index = HashMap::from([(name.clone(), (4u64, 10u64))]);
  set_assets_base(Some(AssetsBase::Packed { exe: exe.into(), index }));
  let read = async {
    let (blob, _) = Blob::from_file(&name).await.expect("from_file");
    (blob.size(), blob.read().await, blob.slice(2, 5).read().await)
  }
  .await;
  set_assets_base(None);
  assert_eq!(read.0, 10);
  assert_eq!(read.1.expect("read"), b"0123456789");
  assert_eq!(read.2.expect("read slice"), b"234");
}

#[test]
fn a_relative_range_counts_from_the_end_and_clamps() {
  assert_eq!(Blob::relative_range(10, None, None), (0, 10));
  assert_eq!(Blob::relative_range(10, Some(2), Some(5)), (2, 5));
  assert_eq!(Blob::relative_range(10, Some(-3), None), (7, 10));
  assert_eq!(Blob::relative_range(10, Some(-30), Some(-8)), (0, 2));
  assert_eq!(Blob::relative_range(10, Some(20), Some(30)), (10, 10));
  // An end before the start is an empty range at the start.
  assert_eq!(Blob::relative_range(10, Some(6), Some(2)), (6, 6));
  assert_eq!(Blob::relative_range(10, Some(i64::MIN), Some(i64::MAX)), (0, 10));
}
