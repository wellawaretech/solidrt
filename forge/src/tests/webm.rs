// The demuxer over an untrusted, possibly unseekable source: one byte per
// read, unknown sizes, truncation, garbage sizes, keyframe gating, lazy
// cues, seeks without cues, a stream that restarts. The fixtures are read
// into memory and bent here; nothing on disk changes.

use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use crate::seek::SeekableReader;
use crate::source::{Facts, STREAM_SKIP_BY_READ_BYTES};
use crate::video::{Demuxer, ErrorKind, PixelLayout, StreamError, VideoCodec, WebmDemuxer};

const ID_SEGMENT: &[u8] = &[0x18, 0x53, 0x80, 0x67];
const ID_CLUSTER: &[u8] = &[0x1F, 0x43, 0xB6, 0x75];
const ID_CUES: &[u8] = &[0x1C, 0x53, 0xBB, 0x6B];
const ID_SEEK_HEAD: &[u8] = &[0x11, 0x4D, 0x9B, 0x74];
const ID_DURATION: &[u8] = &[0x44, 0x89];
const ID_CLUSTER_TIMESTAMP: u8 = 0xE7;
const ID_SIMPLE_BLOCK: u8 = 0xA3;
const ID_VOID: u8 = 0xEC;
// A size no stream can mean: refused before allocation.
const GARBAGE_SIZE: u64 = 1 << 40;
// The passes of a stream bent to play the gop fixture over and over start
// this far apart, in ticks (ms at the fixture's TimestampScale) and in us:
// past the fixture's 4 s.
const PASS_TICKS: u64 = 5_000;
pub(super) const PASS_US: i64 = 5_000_000;
// The gop fixture's Opus packets are 20 ms.
const OPUS_PACKET_US: i64 = 20_000;
// Passes of the long stream a far seek searches (about 7 MB).
const LONG_PASSES: u64 = 64;
// Requests a seek may make beyond two per halving of the stream (a probe
// interpolates, then bisects when that did not halve): the scan, the
// landing, and a step back.
pub(super) const SEEK_REQUESTS_SLACK: u32 = 4;
// Void padding that makes every Cluster half again as long as the
// read-through distance (a recorder's 1080p cluster): a probe that lands
// inside one finds no Cluster within that distance.
const BIG_CLUSTER_PAD: usize = (STREAM_SKIP_BY_READ_BYTES + STREAM_SKIP_BY_READ_BYTES / 2) as usize;
// Passes of the stream of big clusters (about 25 MB).
const BIG_CLUSTER_PASSES: u64 = 4;
// The gop fixture's video track number as a block header's one-byte vint,
// and the SimpleBlock keyframe flag.
const VIDEO_TRACK_VINT: u8 = 0x81;
const BLOCK_FLAG_KEYFRAME: u8 = 0x80;

fn av_fixture() -> Vec<u8> {
  std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/data/video_av.webm")).expect("read fixture")
}

// 4 s of testsrc2 160x120 at 25 fps as VP9 (-g 25) with a 440 Hz sine as
// mono Opus, clusters every 500 ms (-cluster_time_limit 500): the odd
// clusters open on a non-keyframe video block, and the Cues sit at the
// tail. The gating and lazy-cues fixture.
pub(super) fn gop_fixture() -> Vec<u8> {
  std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/data/video_gop.webm")).expect("read fixture")
}

// 2 s of testsrc2 160x120 at 25 fps as VP8 (-g 25), no audio: a V_VP8
// track from a muxer that is not ours (ffmpeg's, over libvpx).
fn vp8_fixture() -> Vec<u8> {
  std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/data/video_vp8.webm")).expect("read fixture")
}
const VP8_FIXTURE_FRAMES: usize = 50;
const VP8_FIXTURE_SIZE: (u32, u32) = (160, 120);

fn open_bytes(bytes: Vec<u8>, seekable: bool) -> Result<WebmDemuxer, StreamError> {
  let len = bytes.len() as u64;
  WebmDemuxer::open(Box::new(Cursor::new(bytes)), Facts { len: Some(len), seekable })
}

fn open_error(bytes: Vec<u8>, seekable: bool, why: &str) -> StreamError {
  match open_bytes(bytes, seekable) {
    Ok(_) => panic!("open must fail: {why}"),
    Err(e) => e,
  }
}

/// Every video frame and audio packet until the end or an error.
fn drain(demux: &mut WebmDemuxer) -> (Vec<(i64, bool)>, Vec<i64>, Result<(), StreamError>) {
  let mut video = Vec::new();
  let mut audio = Vec::new();
  loop {
    match demux.next_video() {
      Ok(Some(au)) => video.push((au.pts_us, au.sync)),
      Ok(None) => break,
      Err(e) => return (video, audio, Err(e)),
    }
  }
  loop {
    match demux.next_audio() {
      Ok(Some(packet)) => audio.push(packet.pts_us),
      Ok(None) => break,
      Err(e) => return (video, audio, Err(e)),
    }
  }
  (video, audio, Ok(()))
}

// --- EBML surgery ---

/// (value, encoded length) of the vint at `at`.
fn vint(bytes: &[u8], at: usize) -> (u64, usize) {
  let len = bytes[at].leading_zeros() as usize + 1;
  let mut value = (bytes[at] & (0xFFu16 >> len) as u8) as u64;
  for &b in &bytes[at + 1..at + len] {
    value = (value << 8) | b as u64;
  }
  (value, len)
}

/// An unknown-size marker of `len` bytes: every value bit set.
fn unknown_size(len: usize) -> Vec<u8> {
  let mut out = vec![0xFF; len];
  out[0] = (0xFFu16 >> (len - 1)) as u8;
  out
}

/// An 8-byte vint of `value`.
fn size8(value: u64) -> Vec<u8> {
  let mut out = value.to_be_bytes().to_vec();
  out[0] |= 0x01;
  out
}

fn find(bytes: &[u8], id: &[u8], from: usize) -> Option<usize> {
  bytes[from..].windows(id.len()).position(|w| w == id).map(|p| p + from)
}

/// The elements in `bytes[from..to]`: (id offset, size vint length, size,
/// data offset).
fn children(bytes: &[u8], from: usize, to: usize) -> Vec<(usize, usize, u64, usize)> {
  let mut pos = from;
  let mut out = Vec::new();
  while pos < to {
    let id_len = bytes[pos].leading_zeros() as usize + 1;
    let (size, size_len) = vint(bytes, pos + id_len);
    let data = pos + id_len + size_len;
    out.push((pos, size_len, size, data));
    pos = data + size as usize;
  }
  out
}

/// Top-level children of the Segment.
fn segment_children(bytes: &[u8]) -> Vec<(usize, usize, u64, usize)> {
  let segment = find(bytes, ID_SEGMENT, 0).expect("a segment");
  let (_, size_len) = vint(bytes, segment + 4);
  children(bytes, segment + 4 + size_len, bytes.len())
}

/// The payload span of the last block in the last cluster.
fn last_block_payload(bytes: &[u8]) -> (usize, usize) {
  let (_, _, size, data) =
    segment_children(bytes).into_iter().filter(|&(at, ..)| &bytes[at..at + 4] == ID_CLUSTER).last().expect("a cluster");
  let (at, _, size, data) = children(bytes, data, data + size as usize)
    .into_iter()
    .filter(|&(at, ..)| bytes[at] == ID_SIMPLE_BLOCK)
    .last()
    .expect("a block");
  let _ = at;
  (data, data + size as usize)
}

fn cluster_offsets(bytes: &[u8]) -> Vec<usize> {
  segment_children(bytes).into_iter().filter(|&(at, ..)| &bytes[at..at + 4] == ID_CLUSTER).map(|c| c.0).collect()
}

/// The Segment and every Cluster rewritten to an unknown size, in place.
fn with_unknown_sizes(mut bytes: Vec<u8>) -> Vec<u8> {
  let clusters: Vec<(usize, usize)> = segment_children(&bytes)
    .into_iter()
    .filter(|&(at, ..)| &bytes[at..at + 4] == ID_CLUSTER)
    .map(|(at, size_len, ..)| (at + 4, size_len))
    .collect();
  for (size_at, size_len) in clusters {
    bytes[size_at..size_at + size_len].copy_from_slice(&unknown_size(size_len));
  }
  let segment = find(&bytes, ID_SEGMENT, 0).expect("a segment");
  let (_, size_len) = vint(&bytes, segment + 4);
  bytes[segment + 4..segment + 4 + size_len].copy_from_slice(&unknown_size(size_len));
  bytes
}

/// The stream rebuilt as a recorder writes it: no Cues and no SeekHead. Its
/// Clusters play `passes` times over, each pass PASS_TICKS after the one
/// before (the Duration patched to match), and each Cluster ends in `pad`
/// bytes of Void.
pub(super) fn without_cues(bytes: &[u8], passes: u64, pad: usize) -> Vec<u8> {
  let mut body = Vec::new();
  let mut clusters = Vec::new();
  for (at, _, size, data) in segment_children(bytes) {
    let id = &bytes[at..at + 4];
    if id == ID_CLUSTER {
      clusters.push((data, data + size as usize));
    } else if id != ID_SEEK_HEAD && id != ID_CUES {
      body.extend_from_slice(&bytes[at..data + size as usize]);
    }
  }
  if passes > 1 {
    let at = find(&body, ID_DURATION, 0).expect("a duration") + ID_DURATION.len();
    let (size, size_len) = vint(&body, at);
    let ticks = (passes * PASS_TICKS) as f64;
    let float = &mut body[at + size_len..at + size_len + size as usize];
    match size {
      4 => float.copy_from_slice(&(ticks as f32).to_be_bytes()),
      _ => float.copy_from_slice(&ticks.to_be_bytes()),
    }
  }
  for pass in 0..passes {
    for &(from, to) in &clusters {
      let (timestamp, ..) = children(bytes, from, to)[0];
      assert_eq!(bytes[timestamp], ID_CLUSTER_TIMESTAMP, "a cluster opens with its timestamp");
      let (size, size_len) = vint(bytes, timestamp + 1);
      let data = timestamp + 1 + size_len;
      let ticks = bytes[data..data + size as usize].iter().fold(0u64, |v, &b| (v << 8) | b as u64);
      let mut cluster = vec![ID_CLUSTER_TIMESTAMP];
      cluster.extend(size8(8));
      cluster.extend((ticks + pass * PASS_TICKS).to_be_bytes());
      cluster.extend_from_slice(&bytes[data + size as usize..to]);
      if pad > 0 {
        cluster.push(ID_VOID);
        cluster.extend(size8(pad as u64));
        cluster.resize(cluster.len() + pad, 0);
      }
      body.extend_from_slice(ID_CLUSTER);
      body.extend(size8(cluster.len() as u64));
      body.extend(cluster);
    }
  }
  let segment = find(bytes, ID_SEGMENT, 0).expect("a segment");
  let mut out = bytes[..segment].to_vec();
  out.extend_from_slice(ID_SEGMENT);
  out.extend(size8(body.len() as u64));
  out.extend(body);
  out
}

/// The SimpleBlocks of each Cluster, in order: (element offset, data
/// offset, end).
fn cluster_blocks(bytes: &[u8]) -> Vec<Vec<(usize, usize, usize)>> {
  segment_children(bytes)
    .into_iter()
    .filter(|&(at, ..)| &bytes[at..at + 4] == ID_CLUSTER)
    .map(|(_, _, size, data)| {
      children(bytes, data, data + size as usize)
        .into_iter()
        .filter(|&(at, ..)| bytes[at] == ID_SIMPLE_BLOCK)
        .map(|(at, _, size, data)| (at, data, data + size as usize))
        .collect()
    })
    .collect()
}

/// Every Cluster reordered to open on its first video block, as our writer
/// and libwebm write them, in place.
fn video_first(mut bytes: Vec<u8>) -> Vec<u8> {
  for blocks in cluster_blocks(&bytes) {
    let Some(&(first, ..)) = blocks.first() else { continue };
    let Some(&(video, _, end)) = blocks.iter().find(|&&(_, data, _)| bytes[data] == VIDEO_TRACK_VINT) else { continue };
    let mut region = bytes[video..end].to_vec();
    region.extend_from_slice(&bytes[first..video]);
    bytes[first..end].copy_from_slice(&region);
  }
  bytes
}

/// Every video keyframe but the first made a delta frame, in place: one
/// GOP for the whole stream (a screen recording's).
fn one_keyframe(mut bytes: Vec<u8>) -> Vec<u8> {
  let mut first = true;
  for (_, data, _) in cluster_blocks(&bytes).into_iter().flatten() {
    // The flags follow the one-byte track number and the timestamp.
    let flags = data + 3;
    if bytes[data] == VIDEO_TRACK_VINT && bytes[flags] & BLOCK_FLAG_KEYFRAME != 0 {
      if !first {
        bytes[flags] &= !BLOCK_FLAG_KEYFRAME;
      }
      first = false;
    }
  }
  bytes
}

/// The stream's header (through the Segment's children before the first
/// Cluster), sized unknown.
fn header(bytes: &[u8]) -> Vec<u8> {
  let first_cluster = cluster_offsets(bytes)[0];
  with_unknown_sizes(bytes[..first_cluster].to_vec())
}

// --- Readers ---

/// Hands out one byte per read.
struct OneByte(Cursor<Vec<u8>>);

impl Read for OneByte {
  fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
    let n = buf.len().min(1);
    self.0.read(&mut buf[..n])
  }
}

impl Seek for OneByte {
  fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
    self.0.seek(pos)
  }
}

/// Records the furthest byte the demuxer has touched.
struct Tracing {
  inner: Cursor<Vec<u8>>,
  reach: Arc<Mutex<u64>>,
}

impl Tracing {
  fn note(&self) {
    let mut reach = self.reach.lock().expect("reach");
    *reach = (*reach).max(self.inner.position());
  }
}

impl Read for Tracing {
  fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
    let n = self.inner.read(buf)?;
    self.note();
    Ok(n)
  }
}

impl Seek for Tracing {
  fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
    let at = self.inner.seek(pos)?;
    self.note();
    Ok(at)
  }
}

/// What the demuxer read since the last reset: the bytes, the lowest
/// offset, and the requests a streamed source would make for them (a read
/// that does not continue within STREAM_SKIP_BY_READ_BYTES of the one
/// before restarts the producer).
struct ReadLog {
  bytes: u64,
  lowest: u64,
  requests: u32,
  next: Option<u64>,
}

impl ReadLog {
  fn reset(&mut self) {
    self.bytes = 0;
    self.lowest = u64::MAX;
    self.requests = 0;
  }
}

struct Reads {
  inner: Cursor<Vec<u8>>,
  log: Arc<Mutex<ReadLog>>,
}

impl Read for Reads {
  fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
    let at = self.inner.position();
    let n = self.inner.read(buf)?;
    if n > 0 {
      let mut log = self.log.lock().expect("read log");
      if !log.next.is_some_and(|next| at >= next && at - next < STREAM_SKIP_BY_READ_BYTES) {
        log.requests += 1;
      }
      log.bytes += n as u64;
      log.lowest = log.lowest.min(at);
      log.next = Some(at + n as u64);
    }
    Ok(n)
  }
}

impl Seek for Reads {
  fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
    self.inner.seek(pos)
  }
}

type Open = fn(SeekableReader, Facts) -> Result<WebmDemuxer, StreamError>;

/// A seekable stream of known length whose reads are logged, opened with
/// `open` (`WebmDemuxer::open` or `open_audio`).
fn open_logged(bytes: Vec<u8>, open: Open) -> (WebmDemuxer, Arc<Mutex<ReadLog>>) {
  let len = bytes.len() as u64;
  let log = Arc::new(Mutex::new(ReadLog { bytes: 0, lowest: u64::MAX, requests: 0, next: None }));
  let reader: SeekableReader = Box::new(Reads { inner: Cursor::new(bytes), log: log.clone() });
  let demux = open(reader, Facts { len: Some(len), seekable: true }).expect("open");
  (demux, log)
}

/// Seek a fresh demuxer over `bytes` to each (target, the keyframe before
/// it): decoding starts at that keyframe, in at most
/// `seek_requests_bound` requests, reading less than 1/`share` of the
/// stream.
fn assert_far_seeks(bytes: &[u8], seeks: &[(i64, i64)], share: u64) {
  let len = bytes.len() as u64;
  for &(target, keyframe) in seeks {
    let (mut demux, log) = open_logged(bytes.to_vec(), WebmDemuxer::open);
    log.lock().expect("read log").reset();
    assert_eq!(demux.seek(target).expect("seek"), target);
    let first = demux.next_video().expect("read").expect("a frame");
    assert_eq!(
      (first.pts_us, first.sync),
      (keyframe, true),
      "seek to {target}: decoding starts at the keyframe before it"
    );
    let log = log.lock().expect("read log");
    assert!(log.requests <= seek_requests_bound(len), "seek to {target}: {} requests for {len} bytes", log.requests);
    assert!(log.bytes < len / share, "seek to {target}: read {} of {len} bytes", log.bytes);
  }
}

/// The requests a seek in a stream of `len` bytes may make.
pub(super) fn seek_requests_bound(len: u64) -> u32 {
  2 * (len / STREAM_SKIP_BY_READ_BYTES).max(1).ilog2() + SEEK_REQUESTS_SLACK
}

// --- Tests ---

#[test]
fn one_byte_reads_walk_the_whole_stream() {
  let bytes = av_fixture();
  let reader: SeekableReader = Box::new(OneByte(Cursor::new(bytes.clone())));
  let mut demux = WebmDemuxer::open(reader, Facts { len: Some(bytes.len() as u64), seekable: true }).expect("open");
  let (video, audio, end) = drain(&mut demux);
  end.expect("clean end");
  assert_eq!(video.len(), 50);
  assert_eq!(audio.len(), 101);
}

#[test]
fn unknown_sizes_hide_the_duration_and_still_play() {
  let bytes = with_unknown_sizes(av_fixture());
  let mut demux = open_bytes(bytes, false).expect("open");
  let info = demux.info();
  assert_eq!(info.duration_us, None, "a Duration in an unknown-size Segment is not a fact");
  assert!(!info.seekable);
  assert_eq!(info.start_us, 0);

  // A seek on a source that cannot seek errs and changes nothing.
  for _ in 0..10 {
    demux.next_video().expect("read").expect("a frame");
  }
  demux.seek(1_000_000).expect_err("cannot seek");
  assert_eq!(demux.next_video().expect("read").expect("a frame").pts_us, 10 * 40_000);

  let (video, audio, end) = drain(&mut demux);
  end.expect("clean end");
  assert_eq!(video.len(), 39);
  assert_eq!(audio.len(), 101);
}

#[test]
fn truncation_anywhere_in_the_last_cluster_ends_or_errs_without_panic() {
  let bytes = gop_fixture();
  let last_cluster = *cluster_offsets(&bytes).last().expect("clusters");
  let whole = {
    let mut demux = open_bytes(bytes.clone(), true).expect("open");
    drain(&mut demux)
  };
  assert_eq!(whole.0.len(), 100);
  for cut in last_cluster..bytes.len() {
    let mut demux = match open_bytes(bytes[..cut].to_vec(), true) {
      Ok(demux) => demux,
      Err(e) => panic!("the header is intact, open must succeed at cut {cut}: {e}"),
    };
    let (video, audio, end) = drain(&mut demux);
    assert!(video.len() <= whole.0.len() && audio.len() <= whole.1.len(), "cut {cut}");
    assert!(video.iter().zip(&whole.0).all(|(a, b)| a == b), "cut {cut}: frames stay in order");
    if end.is_err() {
      // Sticky: the same error again, no frames after it.
      assert!(demux.next_video().is_err(), "cut {cut}");
    }
  }
  // Cut inside the last block's payload: an error, never a clean end.
  let (payload_start, payload_end) = last_block_payload(&bytes);
  for cut in [payload_start + 1, (payload_start + payload_end) / 2, payload_end - 1] {
    let mut demux = open_bytes(bytes[..cut].to_vec(), true).expect("open");
    let (_, _, end) = drain(&mut demux);
    end.expect_err("a block cut short is an error");
    // Packets read intact before the fault still come out; then the
    // error, on both tracks.
    while let Ok(Some(_)) = demux.next_audio() {}
    assert!(demux.next_video().is_err() && demux.next_audio().is_err(), "cut {cut}: sticky on both tracks");
  }
}

#[test]
fn garbage_sizes_error_before_any_allocation() {
  // A block claiming a terabyte.
  let bytes = av_fixture();
  let first_cluster = cluster_offsets(&bytes)[0];
  let block = find(&bytes, &[ID_SIMPLE_BLOCK], first_cluster).expect("a block");
  let (_, size_len) = vint(&bytes, block + 1);
  let mut bent = bytes[..block + 1].to_vec();
  bent.extend(size8(GARBAGE_SIZE));
  bent.extend_from_slice(&bytes[block + 1 + size_len..]);
  let err = open_error(bent, true, "a garbage block size");
  assert!(err.message.contains("exceeds"), "{err}");
  assert_eq!(err.kind, ErrorKind::Decode);

  // A skip past a terabyte on a source that cannot seek.
  let mut bent = bytes[..first_cluster].to_vec();
  bent.push(ID_VOID);
  bent.extend(size8(GARBAGE_SIZE));
  bent.extend_from_slice(&bytes[first_cluster..]);
  let err = open_error(with_unknown_sizes(bent), false, "a garbage skip");
  assert!(err.message.contains("exceeds"), "{err}");
}

#[test]
fn an_epoch_starting_mid_gop_waits_for_the_keyframe_and_keeps_the_audio_preroll() {
  // The stream from its second cluster on: video from 520 ms, all
  // non-keyframes until the keyframe at 1000 ms (in the cluster whose
  // timecode says 1001).
  let bytes = gop_fixture();
  let clusters = cluster_offsets(&bytes);
  let mut cut = header(&bytes);
  cut.extend_from_slice(&bytes[clusters[1]..]);
  let mut demux = open_bytes(cut, false).expect("open");
  assert_eq!(demux.info().start_us, 1_000_000, "the first keyframe is the start");
  let preroll_us = demux.info().audio.as_ref().expect("audio").seek_preroll_us;
  assert_eq!(preroll_us, 80_000);

  let first = demux.next_video().expect("read").expect("a frame");
  assert!(first.sync);
  assert_eq!(first.pts_us, 1_000_000);
  let packet = demux.next_audio().expect("read").expect("a packet");
  assert!(packet.pts_us >= 920_000 && packet.pts_us < 940_000, "audio from the preroll, at {}us", packet.pts_us);
  assert_eq!(demux.next_video().expect("read").expect("a frame").pts_us, 1_040_000);
}

#[test]
fn a_seek_resumes_at_the_target_from_the_keyframe_before_it() {
  let mut demux = open_bytes(gop_fixture(), true).expect("open");
  assert_eq!(demux.info().start_us, 0);
  assert_eq!(demux.seek(1_500_000).expect("seek"), 1_500_000);
  let first = demux.next_video().expect("read").expect("a frame");
  assert!(first.sync);
  assert_eq!(first.pts_us, 1_000_000, "decoding starts at the keyframe before the target");
  let packet = demux.next_audio().expect("read").expect("a packet");
  assert!(packet.pts_us >= 1_420_000 && packet.pts_us < 1_440_000, "audio at {}us", packet.pts_us);
}

#[test]
fn open_never_visits_tail_cues_and_the_first_seek_loads_them() {
  let bytes = gop_fixture();
  let cues = find(&bytes, ID_CUES, cluster_offsets(&bytes)[0]).expect("tail cues") as u64;
  let first_cluster_end = segment_children(&bytes)
    .into_iter()
    .find(|&(at, ..)| &bytes[at..at + 4] == ID_CLUSTER)
    .map(|(_, _, size, data)| data + size as usize)
    .expect("a cluster") as u64;
  let reach = Arc::new(Mutex::new(0u64));
  let reader: SeekableReader = Box::new(Tracing { inner: Cursor::new(bytes.clone()), reach: reach.clone() });
  let mut demux = WebmDemuxer::open(reader, Facts { len: Some(bytes.len() as u64), seekable: true }).expect("open");
  let reached = *reach.lock().expect("reach");
  assert!(reached <= first_cluster_end, "open read to {reached}, past the first cluster");

  assert_eq!(demux.seek(2_000_000).expect("seek"), 2_000_000);
  assert!(*reach.lock().expect("reach") > cues, "the seek visited the cues");
  let au = demux.next_video().expect("read").expect("a frame");
  assert!(au.sync);
  assert_eq!(au.pts_us, 2_000_000);
}

#[test]
fn a_new_ebml_header_ends_the_stream_as_unsupported() {
  let bytes = gop_fixture();
  let clusters = cluster_offsets(&bytes);
  let mut joined = header(&bytes);
  joined.extend_from_slice(&bytes[clusters[0]..clusters[1]]);
  joined.extend_from_slice(&bytes);
  let mut demux = open_bytes(joined, false).expect("open");
  let (video, _, end) = drain(&mut demux);
  let err = end.expect_err("a second stream is not followed");
  assert_eq!(err.kind, ErrorKind::Unsupported, "{err}");
  assert_eq!(video.len(), 13, "the first cluster's frames (0 to 480 ms) came out");
  assert!(demux.next_video().is_err(), "sticky");
}

#[test]
fn an_unplayed_track_is_dropped_at_the_source() {
  let mut demux = open_bytes(av_fixture(), true).expect("open");
  demux.set_tracks(true, false);
  assert!(demux.next_audio().expect("read").is_none());
  let (video, _, end) = drain(&mut demux);
  end.expect("clean end");
  assert_eq!(video.len(), 50);
}

#[cfg(not(target_os = "android"))]
#[test]
fn a_vp8_track_opens_with_its_codec_and_decodes() {
  use crate::video::{VideoDecoder, VpxDecoder};

  let mut demux = open_bytes(vp8_fixture(), true).expect("open");
  let info = demux.info().clone();
  assert_eq!(info.codec, VideoCodec::Vp8);
  assert_eq!((info.width, info.height), VP8_FIXTURE_SIZE);
  let (width, height) = VP8_FIXTURE_SIZE;
  let mut decoder = VpxDecoder::new(VideoCodec::Vp8, width, height).expect("create decoder");
  let mut frames = Vec::new();
  let mut decoded = Vec::new();
  while let Some(au) = demux.next_video().expect("read") {
    frames.push(au.sync);
    decoded.extend(decoder.decode(&au).expect("decode"));
  }
  decoded.extend(decoder.flush().expect("flush decoder"));
  assert_eq!(frames.len(), VP8_FIXTURE_FRAMES);
  assert!(frames[0], "the first frame is a keyframe");
  assert_eq!(decoded.len(), VP8_FIXTURE_FRAMES, "every frame decodes");
  for frame in &decoded {
    assert_eq!((frame.width, frame.height, frame.layout), (width, height, PixelLayout::I420));
  }
}

#[test]
fn a_vp9_stream_labelled_vp8_is_refused() {
  let mut bytes = av_fixture();
  let at = bytes.windows(b"V_VP9".len()).position(|w| w == b"V_VP9").expect("the fixture names V_VP9");
  bytes[at..at + b"V_VP8".len()].copy_from_slice(b"V_VP8");
  let err = open_error(bytes, true, "VP9 frames under a V_VP8 id");
  assert_eq!(err.kind, ErrorKind::Unsupported);
  assert!(err.message.contains("VP8"), "{}", err.message);
}

#[test]
fn a_stream_without_cues_seeks_back_to_the_start() {
  let mut demux = open_bytes(without_cues(&gop_fixture(), 1, 0), true).expect("open");
  for _ in 0..30 {
    demux.next_video().expect("read").expect("a frame");
  }
  assert_eq!(demux.seek(0).expect("seek"), 0);
  let (video, _, end) = drain(&mut demux);
  end.expect("clean end");
  assert_eq!(video.first(), Some(&(0, true)));
  assert_eq!(video.len(), 100, "the whole stream again");
}

#[test]
fn a_stream_without_cues_resumes_at_the_target_from_the_keyframe_before_it() {
  for (target, keyframe) in [(1_500_000, 1_000_000), (3_900_000, 3_000_000)] {
    let mut demux = open_bytes(without_cues(&gop_fixture(), 1, 0), true).expect("open");
    let preroll_us = demux.info().audio.as_ref().expect("audio").seek_preroll_us;
    assert_eq!(demux.seek(target).expect("seek"), target);
    let first = demux.next_video().expect("read").expect("a frame");
    assert_eq!(
      (first.pts_us, first.sync),
      (keyframe, true),
      "seek to {target}: decoding starts at the keyframe before it"
    );
    let packet = demux.next_audio().expect("read").expect("a packet");
    let from = target - preroll_us;
    assert!(
      packet.pts_us >= from && packet.pts_us < from + OPUS_PACKET_US,
      "seek to {target}: audio at {}us",
      packet.pts_us
    );
  }
}

#[test]
fn after_playing_through_a_seek_back_reads_nothing_before_its_cluster() {
  let bytes = without_cues(&gop_fixture(), 1, 0);
  // The keyframe at 1 s opens the third cluster.
  let keyframe_cluster = cluster_offsets(&bytes)[2] as u64;
  let (mut demux, log) = open_logged(bytes, WebmDemuxer::open);
  let (video, _, end) = drain(&mut demux);
  end.expect("clean end");
  assert_eq!(video.len(), 100);
  log.lock().expect("read log").reset();
  assert_eq!(demux.seek(1_500_000).expect("seek"), 1_500_000);
  let first = demux.next_video().expect("read").expect("a frame");
  assert_eq!((first.pts_us, first.sync), (1_000_000, true));
  let log = log.lock().expect("read log");
  assert!(log.lowest >= keyframe_cluster, "read from {}, before the cluster at {keyframe_cluster}", log.lowest);
  assert_eq!(log.requests, 1, "one jump, as with cues");
}

// Far seeks across a long stream: a target in its keyframe's own cluster,
// and one in a cluster that opens mid-GOP (the search steps back).
fn far_seeks(passes: u64) -> Vec<(i64, i64)> {
  let quarter = passes as i64 / 4;
  [
    (quarter, 1_500_000, 1_000_000),
    (2 * quarter + 1, 3_900_000, 3_000_000),
    (3 * quarter - 1, 200_000, 0),
    (passes as i64 - 1, 1_500_000, 1_000_000),
  ]
  .into_iter()
  .map(|(pass, target, keyframe)| (pass * PASS_US + target, pass * PASS_US + keyframe))
  .collect()
}

#[test]
fn a_far_seek_without_cues_reads_a_logarithmic_share_of_the_stream() {
  assert_far_seeks(&without_cues(&gop_fixture(), LONG_PASSES, 0), &far_seeks(LONG_PASSES), 8);
}

#[test]
fn a_far_seek_over_clusters_longer_than_the_read_through_distance_stays_logarithmic() {
  let bytes = without_cues(&gop_fixture(), BIG_CLUSTER_PASSES, BIG_CLUSTER_PAD);
  assert_far_seeks(&bytes, &far_seeks(BIG_CLUSTER_PASSES), 4);
}

#[test]
fn a_far_seek_over_unknown_size_clusters_stays_logarithmic() {
  let bytes = with_unknown_sizes(without_cues(&gop_fixture(), LONG_PASSES, 0));
  assert_far_seeks(&bytes, &far_seeks(LONG_PASSES), 8);
}

#[test]
fn a_seek_in_a_stream_of_one_gop_lands_on_its_keyframe_without_scanning_back_to_it() {
  // Scanning back far enough to find the one keyframe would read what the
  // walk from it reads again: past halfway, the seek lands on it at once.
  let bytes = one_keyframe(without_cues(&gop_fixture(), LONG_PASSES, 0));
  let target = (LONG_PASSES as i64 - 1) * PASS_US + 1_500_000;
  assert_far_seeks(&bytes, &[(target, 0)], 2);
}

#[test]
fn a_stream_of_unknown_sizes_without_cues_seeks_and_with_no_end_walks_from_the_floor() {
  let bytes = with_unknown_sizes(without_cues(&gop_fixture(), 1, 0));
  // The source's length is the end: the search finds the keyframe.
  let mut demux = open_bytes(bytes.clone(), true).expect("open");
  assert_eq!(demux.info().duration_us, None);
  assert_eq!(demux.seek(1_500_000).expect("seek"), 1_500_000);
  let first = demux.next_video().expect("read").expect("a frame");
  assert_eq!((first.pts_us, first.sync), (1_000_000, true));

  // No end known: the floor, the first keyframe, and the player skips to
  // the target from there.
  let mut demux = WebmDemuxer::open(Box::new(Cursor::new(bytes)), Facts { len: None, seekable: true }).expect("open");
  assert_eq!(demux.seek(1_500_000).expect("seek"), 1_500_000);
  let first = demux.next_video().expect("read").expect("a frame");
  assert_eq!((first.pts_us, first.sync), (0, true));
}

#[test]
fn an_audio_only_far_seek_finds_clusters_that_open_on_video() {
  // Clusters open on a video keyframe (our writer's, libwebm's), which an
  // audio-only open does not play: the probe still takes them.
  let bytes = video_first(without_cues(&gop_fixture(), LONG_PASSES, 0));
  let len = bytes.len() as u64;
  let (mut demux, log) = open_logged(bytes, WebmDemuxer::open_audio);
  let preroll_us = demux.info().audio.as_ref().expect("audio").seek_preroll_us;
  log.lock().expect("read log").reset();
  let target = (LONG_PASSES as i64 - 1) * PASS_US + 2_500_000;
  assert_eq!(demux.seek(target).expect("seek"), target);
  let packet = demux.next_audio().expect("read").expect("a packet");
  assert!(
    packet.pts_us >= target - preroll_us && packet.pts_us <= target + OPUS_PACKET_US,
    "audio at {}us",
    packet.pts_us
  );
  let log = log.lock().expect("read log");
  assert!(log.requests <= seek_requests_bound(len), "{} requests for {len} bytes", log.requests);
  assert!(log.bytes < len / 8, "read {} of {len} bytes", log.bytes);
}
