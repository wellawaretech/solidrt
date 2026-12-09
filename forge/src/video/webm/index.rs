// Seeking with or without the file's own Cues: what the walk learns, a
// byte-position search, and the scan for the sync point before the target.
//
// A WebM need not carry Cues (a recorder writing as it goes has no index to
// write), so the demuxer keeps an index of its own and fills it as it reads:
// every Cluster the walk enters (its timestamp and offset) and every sync
// point in it (a video keyframe; with no video track, a Cluster's first
// audio packet). The file's Cues, once loaded, join the same index. A seek
// tries, in order:
//
// 1. The index. When the walk read straight on from the last sync point at
//    or before the target to the next one (or the Cues listed them), that
//    point is the keyframe before the target and the seek lands on its
//    Cluster. A seek back into what already played costs what a seek with
//    Cues costs.
// 2. A byte-position search, when the end of the clusters is known (the
//    Segment's size, else the source's length): interpolate an offset
//    between the bracketing known Clusters, look there for one, read its
//    timestamp, narrow. It stops once the bracket is within
//    STREAM_SKIP_BY_READ_BYTES: on a streamed source a forward skip that
//    short costs less than another request. Every Cluster found joins the
//    index. Unknown-size Clusters (a recorder's) are found the same way.
// 3. A scan from the bracket's low end to the target, block headers only,
//    keeping the last sync point at or before it. Clusters may open mid-GOP:
//    when the scan finds none, the ranges before it are scanned, each twice
//    as long as the one before, until one holds a sync point. Once a range
//    would reach past halfway down to the floor, the seek lands on the floor
//    instead: the walk from there reads those bytes anyway (a long GOP, a
//    screen recording with one keyframe).
//
// The floor, on a stream with no known end (or a search that does not
// converge): land at the last sync point known before the target, else the
// first Cluster, and walk forward. The resume rule (the later of the target
// and the epoch's first keyframe) and the player's skip make that a correct
// seek, only a slow one for a far target.
//
// Prior art: ffmpeg's matroska demuxer adds index entries as it parses,
// GStreamer's matroskademux searches byte positions when a file has no index.

use super::ids::*;
use super::{block_header, read_vint_slice, StreamError, WebmDemuxer};
use crate::source::STREAM_SKIP_BY_READ_BYTES;

// A probe reads this much at a time while it looks for a Cluster: most find
// one within a cluster's length of where they land.
const PROBE_CHUNK_BYTES: usize = 16 * 1024;
// The most jumps (probes and scans) one seek makes before it settles for
// the floor. The search halves its bracket at least every second probe and
// a step back doubles its range, so only a stream whose clusters do not keep
// time order gets here.
const MAX_SEEK_JUMPS: u32 = 64;
// Children a probe reads past a Cluster's Timestamp before its first block:
// a Position and a PrevSize, each at most once.
const CLUSTER_HEAD_OPTIONAL_CHILDREN: usize = 2;
// The longest block header: an 8-byte track number, the relative timestamp
// and the flags.
pub(super) const BLOCK_HEAD_MAX_BYTES: u64 = 8 + 3;

/// Where decoding can start: a sync point's time and its Cluster's offset
/// from the Segment's data.
#[derive(Clone, Copy, Debug)]
struct SyncPoint {
  us: i64,
  at: u64,
  // No sync point lies between this one and the next in the index (the
  // stream's end, for the last): the walk read every block between them, or
  // the file's Cues listed them.
  through: bool,
}

/// What the demuxer knows about where times are in the stream.
#[derive(Default)]
pub(super) struct SeekIndex {
  // Ascending by (us, at).
  syncs: Vec<SyncPoint>,
  // Cluster starts as (timestamp in us, offset), ascending by offset.
  clusters: Vec<(i64, u64)>,
  // The walk's last sync point since the reader last moved by seeking.
  walk: Option<(i64, u64)>,
}

impl SeekIndex {
  fn insert_sync(&mut self, us: i64, at: u64) -> usize {
    let i = self.syncs.partition_point(|s| (s.us, s.at) < (us, at));
    if self.syncs.get(i).is_none_or(|s| (s.us, s.at) != (us, at)) {
      self.syncs.insert(i, SyncPoint { us, at, through: false });
    }
    i
  }

  /// The file's Cues, as (time in us, cluster offset): trusted to list every
  /// sync point, as a seek with Cues always has.
  pub(super) fn add_cues(&mut self, cues: impl IntoIterator<Item = (i64, u64)>) {
    for (us, at) in cues {
      let i = self.insert_sync(us, at);
      self.syncs[i].through = true;
    }
  }

  fn add_cluster(&mut self, us: i64, at: u64) {
    let i = self.clusters.partition_point(|&(_, a)| a < at);
    if self.clusters.get(i).is_none_or(|&(_, a)| a != at) {
      self.clusters.insert(i, (us, at));
    }
  }

  /// The walk read a sync point. When it read straight on from the previous
  /// one, nothing lies between the two.
  fn walk_sync(&mut self, us: i64, at: u64) {
    let i = self.insert_sync(us, at);
    if let (Some(prev), Some(before)) = (self.walk, i.checked_sub(1)) {
      let before = &mut self.syncs[before];
      if (before.us, before.at) == prev {
        before.through = true;
      }
    }
    self.walk = Some((us, at));
  }

  /// The reader moved by seeking: what it reads next does not follow on.
  pub(super) fn walk_break(&mut self) {
    self.walk = None;
  }

  /// The walk reached the stream's end: no sync point follows its last.
  pub(super) fn walk_end(&mut self) {
    if let (Some(prev), Some(last)) = (self.walk.take(), self.syncs.last_mut()) {
      if (last.us, last.at) == prev {
        last.through = true;
      }
    }
  }

  fn sync_at_or_before(&self, us: i64) -> Option<SyncPoint> {
    let i = self.syncs.partition_point(|s| s.us <= us);
    i.checked_sub(1).map(|i| self.syncs[i])
  }

  /// The known Clusters starting in [from, until), by offset.
  fn clusters_in(&self, from: u64, until: u64) -> &[(i64, u64)] {
    let start = self.clusters.partition_point(|&(_, at)| at < from);
    let end = self.clusters.partition_point(|&(_, at)| at < until).max(start);
    &self.clusters[start..end]
  }
}

/// A probe's verdict on bytes that open with a Cluster id.
#[derive(Clone, Copy)]
enum Head {
  /// A Cluster, stamped with these ticks.
  Cluster(u64),
  Not,
  /// More bytes are needed to tell.
  Short,
}

impl WebmDemuxer {
  /// The walk entered the Cluster at `at` (offset from the Segment's data).
  pub(super) fn enter_cluster(&mut self, at: u64) {
    self.cluster_at = Some(at);
    self.cluster_ts = None;
  }

  pub(super) fn cluster_timestamp(&mut self, ticks: u64) {
    self.cluster_ts = Some(ticks);
    // A source that cannot seek never uses the index: it does not grow.
    if let (Some(at), true) = (self.cluster_at, self.info.seekable) {
      let us = self.ticks_us(ticks as i64);
      self.index.add_cluster(us, at);
    }
  }

  /// A block's presentation time, and whether it is a sync point (which the
  /// index learns): a video keyframe or, with no video track, the first
  /// audio packet of its Cluster.
  pub(super) fn note_block(&mut self, track: u64, rel_ts: i16, keyframe: bool) -> Result<(i64, bool), StreamError> {
    let cluster_ts = self.cluster_ts.ok_or("block before its cluster timestamp")?;
    let pts_us = self.ticks_us(cluster_ts as i64 + rel_ts as i64);
    let sync = match self.video_track {
      Some(video) => track == video && keyframe,
      None => Some(track) == self.audio_track && self.index.walk.map(|(_, at)| at) != self.cluster_at,
    };
    if let (true, Some(at), true) = (sync, self.cluster_at, self.info.seekable) {
      self.index.walk_sync(pts_us, at);
    }
    Ok((pts_us, sync))
  }

  /// The Cluster a seek to `target_us` lands on, as an offset from the
  /// Segment's data: the one holding the last sync point at or before the
  /// target, or the floor.
  pub(super) fn locate(&mut self, target_us: i64) -> Result<u64, StreamError> {
    let known = self.index.sync_at_or_before(target_us);
    let floor = known.map_or(self.first_cluster, |s| s.at);
    if known.is_some_and(|s| s.through) {
      return Ok(floor);
    }
    let Some(end) = self.end else { return Ok(floor) };
    let mut jumps = 0;
    let mut jump = |what: &str| {
      jumps += 1;
      let over = jumps > MAX_SEEK_JUMPS;
      if over {
        log::warn!("[forge::video] seek to {target_us} us: {what} past {MAX_SEEK_JUMPS} jumps, walking from {floor}");
      }
      over
    };

    // The bracket: the latest Cluster known to start at or before the
    // target (no earlier than the floor), and the first known after it.
    let known_clusters = self.index.clusters_in(floor, end);
    let after = known_clusters.partition_point(|&(us, _)| us <= target_us);
    let (mut lo_us, mut lo) =
      after.checked_sub(1).map_or((known.map_or(0, |s| s.us), floor), |before| known_clusters[before]);
    let (mut hi_us, mut hi) =
      known_clusters.get(after).map_or((self.info.duration_us, end), |&(us, at)| (Some(us), at));
    let mut last_span = u64::MAX;
    while hi.saturating_sub(lo) > STREAM_SKIP_BY_READ_BYTES {
      if jump("probe") {
        return Ok(floor);
      }
      let span = hi - lo;
      // Interpolate by time, but bisect after a probe that did not halve
      // the bracket (a bitrate far from even).
      let bisect = span > last_span / 2;
      last_span = span;
      let step = match hi_us {
        Some(hi_us) if !bisect && hi_us > lo_us => {
          let ahead = target_us.saturating_sub(lo_us).max(0) as u128;
          (span as u128 * ahead / hi_us.saturating_sub(lo_us) as u128).min(span as u128) as u64
        }
        _ => span / 2,
      };
      // No nearer to the high end than the read-through distance: the
      // Cluster the target is in starts before the target's estimate, and
      // one found there ends the search.
      let at = (lo + step.max(1)).min(hi - STREAM_SKIP_BY_READ_BYTES);
      match self.probe(at, hi)? {
        Some((us, cluster)) => {
          self.index.add_cluster(us, cluster);
          if us <= target_us {
            (lo_us, lo) = (us, cluster);
          } else {
            (hi_us, hi) = (Some(us), at);
          }
        }
        // No Cluster starts in [at, hi): the target's starts before.
        None => hi = at,
      }
    }
    if jump("scan") {
      return Ok(floor);
    }
    if let Some(cluster) = self.scan(lo, None, target_us)? {
      return Ok(cluster);
    }

    // No sync point between `lo` and the target: scan the ranges before it,
    // each twice as long as the one before.
    // Past halfway from `lo` down to the floor, the walk from the floor
    // costs less than scanning on.
    let halfway = floor + (lo - floor) / 2;
    let mut until = lo;
    let mut back = STREAM_SKIP_BY_READ_BYTES;
    loop {
      let from = until.saturating_sub(back);
      if from <= halfway {
        return Ok(floor);
      }
      back = back.saturating_mul(2);
      let start = match self.index.clusters_in(from, until).first() {
        Some(&(_, at)) => at,
        None => {
          if jump("probe") {
            return Ok(floor);
          }
          match self.probe(from, until)? {
            Some((us, at)) => {
              self.index.add_cluster(us, at);
              at
            }
            // A Cluster longer than the range: the next one reaches it.
            None => continue,
          }
        }
      };
      if jump("scan") {
        return Ok(floor);
      }
      if let Some(cluster) = self.scan(start, Some(until), target_us)? {
        return Ok(cluster);
      }
      until = start;
    }
  }

  /// The first Cluster starting in [from, limit): (timestamp in us,
  /// offset). Bytes count as a Cluster when they read as one: a size that
  /// fits, a Timestamp first, a block on one of the stream's tracks after
  /// it. Reads on until it finds one, which is at most a cluster's length
  /// from `from`.
  fn probe(&mut self, from: u64, limit: u64) -> Result<Option<(i64, u64)>, StreamError> {
    self.reader.seek_to(self.segment_start + from)?;
    let id = ID_CLUSTER.to_be_bytes();
    // The bytes from `base` on, not yet ruled out as a Cluster's start.
    let mut base = from;
    let mut window = Vec::new();
    loop {
      let chunk = self.reader.read_up_to(PROBE_CHUNK_BYTES)?;
      let at_end = chunk.is_empty();
      window.extend_from_slice(&chunk);
      let mut next = 0usize;
      while base + (next as u64) < limit && next + id.len() <= window.len() {
        if window[next..next + id.len()] == id {
          let at = base + next as u64;
          let room = self.end.map(|end| end.saturating_sub(at));
          match cluster_head(&window[next..], room, &self.tracks) {
            Head::Cluster(ticks) => return Ok(Some((self.ticks_us(ticks as i64), at))),
            Head::Short if !at_end => break,
            Head::Short | Head::Not => {}
          }
        }
        next += 1;
      }
      if at_end || base + next as u64 >= limit {
        return Ok(None);
      }
      window.drain(..next);
      base += next as u64;
    }
  }

  /// Read block headers from the Cluster at `from` up to the target: the
  /// Cluster of the last sync point at or before it. Stops at the first
  /// block of the sync track past the target, at a Cluster starting at
  /// `until` or later, or at the end. What it reads joins the index.
  fn scan(&mut self, from: u64, until: Option<u64>, target_us: i64) -> Result<Option<u64>, StreamError> {
    self.index.walk_break();
    self.reader.seek_to(self.segment_start + from)?;
    self.cluster_at = None;
    self.cluster_ts = None;
    let sync_track = self.video_track.or(self.audio_track);
    let mut found = None;
    loop {
      let start = self.reader.pos;
      let Some((id, size)) = self.reader.header()? else {
        self.index.walk_end();
        break;
      };
      let block = match id {
        ID_CLUSTER => {
          let at = start - self.segment_start;
          if until.is_some_and(|until| at >= until) {
            break;
          }
          self.enter_cluster(at);
          None
        }
        ID_CLUSTER_TIMESTAMP => {
          let ticks = self.reader.uint(size)?;
          self.cluster_timestamp(ticks);
          None
        }
        ID_SIMPLE_BLOCK => {
          let (track, rel_ts, flags) = self.reader.block_head(size)?;
          Some((track, rel_ts, flags & BLOCK_FLAG_KEYFRAME != 0))
        }
        ID_BLOCK_GROUP => {
          let end = self.reader.end_of(size).ok_or("block group of unknown size")?;
          let mut head = None;
          let mut referenced = false;
          while self.reader.pos < end {
            let (id, size) = self.reader.header()?.ok_or("truncated block group")?;
            match id {
              ID_BLOCK => head = Some(self.reader.block_head(size)?),
              ID_REFERENCE_BLOCK => {
                referenced = true;
                self.reader.skip(size)?;
              }
              _ => self.reader.skip(size)?,
            }
          }
          head.map(|(track, rel_ts, _)| (track, rel_ts, !referenced))
        }
        ID_EBML => break,
        _ => match size {
          Some(_) => {
            self.reader.skip(size)?;
            None
          }
          None => {
            self.index.walk_end();
            break;
          }
        },
      };
      if let Some((track, rel_ts, keyframe)) = block {
        let (pts_us, sync) = self.note_block(track, rel_ts, keyframe)?;
        if Some(track) == sync_track && pts_us > target_us {
          break;
        }
        if sync {
          found = self.cluster_at;
        }
      }
    }
    self.index.walk_break();
    Ok(found)
  }
}

/// Whether `data`, which opens with a Cluster id, reads as a Cluster's
/// start: a size that fits in `room` bytes (an unknown size fits), a
/// Timestamp first, then (past an optional Position and PrevSize) a block
/// on one of `tracks`.
fn cluster_head(data: &[u8], room: Option<u64>, tracks: &[u64]) -> Head {
  let parse = || -> Result<u64, Head> {
    let mut at = ID_CLUSTER.to_be_bytes().len();
    let mut optional = 0;
    let (size, unknown) = vint_at(data, &mut at)?;
    if !unknown && (size == 0 || room.is_some_and(|room| at as u64 + size > room)) {
      return Err(Head::Not);
    }
    let (id, size) = child_at(data, &mut at)?;
    if id != ID_CLUSTER_TIMESTAMP || size == 0 || size > 8 {
      return Err(Head::Not);
    }
    let ticks = data.get(at..at + size as usize).ok_or(Head::Short)?.iter().fold(0u64, |v, &b| (v << 8) | b as u64);
    at += size as usize;
    loop {
      let (id, size) = child_at(data, &mut at)?;
      match id {
        ID_CLUSTER_POSITION | ID_PREV_SIZE if size <= 8 && optional < CLUSTER_HEAD_OPTIONAL_CHILDREN => {
          optional += 1;
          at += size as usize;
        }
        ID_SIMPLE_BLOCK => break,
        ID_BLOCK_GROUP => match child_at(data, &mut at)? {
          (ID_BLOCK, _) => break,
          _ => return Err(Head::Not),
        },
        _ => return Err(Head::Not),
      }
    }
    let track = data.get(at..).ok_or(Head::Short).and_then(|rest| match block_header(rest) {
      Ok((track, ..)) => Ok(track),
      Err(_) if rest.len() < BLOCK_HEAD_MAX_BYTES as usize => Err(Head::Short),
      Err(_) => Err(Head::Not),
    })?;
    if tracks.contains(&track) {
      Ok(ticks)
    } else {
      Err(Head::Not)
    }
  };
  parse().map_or_else(|head| head, Head::Cluster)
}

/// The size vint at `data[*at..]`, moving past it: (value, unknown size).
fn vint_at(data: &[u8], at: &mut usize) -> Result<(u64, bool), Head> {
  let first = *data.get(*at).ok_or(Head::Short)?;
  let len = first.leading_zeros() as usize + 1;
  if len > 8 {
    return Err(Head::Not);
  }
  let bytes = data.get(*at..*at + len).ok_or(Head::Short)?;
  let (value, _) = read_vint_slice(bytes).ok_or(Head::Not)?;
  *at += len;
  Ok((value, value == (1u64 << (7 * len)) - 1))
}

/// A Cluster child with a one-byte id (every child the probe expects),
/// moving to its data: (id, size). An unknown size is not one.
fn child_at(data: &[u8], at: &mut usize) -> Result<(u32, u64), Head> {
  let id = *data.get(*at).ok_or(Head::Short)?;
  if id.leading_zeros() != 0 {
    return Err(Head::Not);
  }
  *at += 1;
  match vint_at(data, at)? {
    (_, true) => Err(Head::Not),
    (size, false) => Ok((id as u32, size)),
  }
}
