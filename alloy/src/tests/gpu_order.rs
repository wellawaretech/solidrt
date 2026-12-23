use crate::gpu::{
  gather_list, materialize_indices, materialize_indices_through, order_packed, order_permutation, CellBox, CellOptions,
  CellSize, InstanceOrder, KeyColumn, KeyOptions, OrderKey, OrderOptions, OrderScratch, OrderView, OrderWorker,
  PackedFormat, PackedJob, PackedKey, RecordExtent, RunTable, Selection, SortJob, CELL_BOX_FLOATS, INDEX_NONE,
  RUN_RAMP_SAMPLES,
};
use crate::spatial::Lattice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

// Pack f32 records into the byte shape the lease block holds.
fn bytes(floats: &[f32]) -> Vec<u8> {
  floats.iter().flat_map(|f| f.to_ne_bytes()).collect()
}

// The f32 at float offset `at` of record `i` in a gathered byte block.
fn record_float(block: &[u8], stride: usize, i: usize, at: usize) -> f32 {
  let mut b = [0u8; 4];
  b.copy_from_slice(&block[i * stride + at * 4..i * stride + at * 4 + 4]);
  f32::from_ne_bytes(b)
}

fn field_order(offset_floats: usize) -> InstanceOrder {
  InstanceOrder {
    key: Some(OrderKey::Field { offset: offset_floats * 4 }),
    descending: false,
    key_buffer: None,
    indices: None,
    lod_threshold: 0.0,
    cells: None,
  }
}

#[test]
fn parse_validates_the_key_shape() {
  let both = InstanceOrder::parse(Some(0.0), Some(0.0), Some([0.0, 0.0, 1.0]), false, None, None);
  assert!(both.expect_err("both keys").contains("not both"));
  let neither = InstanceOrder::parse(None, None, None, false, None, None);
  assert!(neither.expect_err("no key").contains("needs a key"));
  let dir_with_field = InstanceOrder::parse(Some(1.0), None, Some([0.0, 0.0, 1.0]), false, None, None);
  assert!(dir_with_field.expect_err("direction with field").contains("field key has none"));
  let no_dir = InstanceOrder::parse(None, Some(0.0), None, false, None, None);
  assert!(no_dir.expect_err("position without direction").contains("needs a direction"));
  let fractional = InstanceOrder::parse(Some(1.5), None, None, false, None, None);
  assert!(fractional.expect_err("fractional offset").contains("non-negative integer"));
  let negative = InstanceOrder::parse(Some(-1.0), None, None, false, None, None);
  assert!(negative.expect_err("negative offset").contains("non-negative integer"));
  let zero_dir = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 0.0]), false, None, None);
  assert!(zero_dir.expect_err("zero direction").contains("zero vector"));
  let nan_dir = InstanceOrder::parse(None, Some(0.0), Some([f32::NAN, 0.0, 1.0]), false, None, None);
  assert!(nan_dir.expect_err("nan direction").contains("finite"));
  // Float offsets store as bytes.
  let ok = InstanceOrder::parse(Some(2.0), None, None, true, None, None).expect("field key parses");
  assert_eq!(ok.key, Some(OrderKey::Field { offset: 8 }));
  assert!(ok.descending);
  assert_eq!(ok.key_buffer, None, "the key buffer defaults to the first instance-step one");
  // The key buffer: a pipeline buffer index, bounds-checked at parse.
  let slotted = InstanceOrder::parse(Some(0.0), None, None, false, Some(1.0), None).expect("buffer 1 parses");
  assert_eq!(slotted.key_buffer, Some(1));
  let big = InstanceOrder::parse(Some(0.0), None, None, false, Some(8.0), None);
  assert!(big.expect_err("buffer past the last").contains("integer 0.."));
  let fractional_slot = InstanceOrder::parse(Some(0.0), None, None, false, Some(0.5), None);
  assert!(fractional_slot.expect_err("fractional slot").contains("integer 0.."));
  let negative_slot = InstanceOrder::parse(Some(0.0), None, None, false, Some(-1.0), None);
  assert!(negative_slot.expect_err("negative slot").contains("integer 0.."));
}

#[test]
fn check_stride_bounds_the_key_bytes() {
  // A 16-byte record: float offsets 0..3 hold an f32, 3 is the last that fits.
  field_order(3).check_stride(16).expect("last float fits");
  assert!(field_order(4).check_stride(16).expect_err("one past").contains("does not fit"));
  let projected = InstanceOrder {
    key: Some(OrderKey::Projected { offset: 4, direction: [0.0, 0.0, 1.0] }),
    descending: false,
    key_buffer: None,
    indices: None,
    lod_threshold: 0.0,
    cells: None,
  };
  projected.check_stride(16).expect("vec3 at float 1 fits a 16-byte record");
  assert!(projected.check_stride(12).expect_err("vec3 past the record").contains("does not fit"));
}

#[test]
fn set_direction_is_projected_only() {
  let mut f = field_order(0);
  assert!(f.set_direction([0.0, 1.0, 0.0]).expect_err("field key").contains("no position key"));
  let mut p = InstanceOrder {
    key: Some(OrderKey::Projected { offset: 0, direction: [1.0, 0.0, 0.0] }),
    descending: false,
    key_buffer: None,
    indices: None,
    lod_threshold: 0.0,
    cells: None,
  };
  assert!(p.set_direction([0.0, 0.0, 0.0]).expect_err("zero direction").contains("zero vector"));
  p.set_direction([0.0, 2.0, 0.0]).expect("replace");
  assert_eq!(p.key, Some(OrderKey::Projected { offset: 0, direction: [0.0, 2.0, 0.0] }));
}

// The records of `src` (`stride`-byte records) in the order
// `order_permutation` sorts them into.
fn sorted(order: &InstanceOrder, stride: usize, src: &[u8], scratch: &mut OrderScratch) -> Vec<u8> {
  order_permutation(order, stride, src, scratch);
  let mut dst = vec![0u8; src.len()];
  gather_list(scratch.perm(), stride, src, &mut dst);
  dst
}

#[test]
fn the_sort_is_ascending_and_keeps_ties_stable() {
  // Two floats per record: [key, slot marker]. Keys cover negatives, a tie,
  // and NaN (which sorts last ascending).
  let src = bytes(&[3.0, 0.0, -1.0, 1.0, 3.0, 2.0, f32::NAN, 3.0, 0.0, 4.0]);
  let stride = 8;
  let mut scratch = OrderScratch::default();
  let dst = sorted(&field_order(0), stride, &src, &mut scratch);
  let order: Vec<f32> = (0..5).map(|i| record_float(&dst, stride, i, 1)).collect();
  // -1 first, then 0, then the two 3.0 records in slot order (stable), NaN last.
  assert_eq!(order, vec![1.0, 4.0, 0.0, 2.0, 3.0]);
}

#[test]
fn a_descending_sort_reverses() {
  let src = bytes(&[1.0, 0.0, 3.0, 1.0, 2.0, 2.0]);
  let stride = 8;
  let mut scratch = OrderScratch::default();
  let order = InstanceOrder { descending: true, ..field_order(0) };
  let dst = sorted(&order, stride, &src, &mut scratch);
  let got: Vec<f32> = (0..3).map(|i| record_float(&dst, stride, i, 1)).collect();
  assert_eq!(got, vec![1.0, 2.0, 0.0]);
}

#[test]
fn projected_key_follows_the_direction() {
  // Records: [x, y, z, slot marker]; three positions along +z.
  let src = bytes(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 3.0, 1.0, 0.0, 0.0, 2.0, 2.0]);
  let stride = 16;
  let mut scratch = OrderScratch::default();
  let mut order =
    InstanceOrder { key: Some(OrderKey::Projected { offset: 0, direction: [0.0, 0.0, 1.0] }), ..field_order(0) };
  let dst = sorted(&order, stride, &src, &mut scratch);
  let got: Vec<f32> = (0..3).map(|i| record_float(&dst, stride, i, 3)).collect();
  assert_eq!(got, vec![0.0, 2.0, 1.0], "depth ascending along +z");
  // The per-camera-move update: flip the direction, the order flips.
  order.set_direction([0.0, 0.0, -1.0]).expect("replace direction");
  let dst = sorted(&order, stride, &src, &mut scratch);
  let got: Vec<f32> = (0..3).map(|i| record_float(&dst, stride, i, 3)).collect();
  assert_eq!(got, vec![1.0, 2.0, 0.0], "depth ascending along -z");
}

#[test]
fn the_sort_round_trips_a_large_shuffled_population() {
  // Sprite-shaped records (13 floats), 30k of them, keys from a simple LCG:
  // the radix path must produce a sorted permutation of exactly the input.
  const COUNT: usize = 30_000;
  let stride_floats = 13;
  let mut floats = vec![0.0f32; COUNT * stride_floats];
  let mut state: u32 = 12345;
  for slot in 0..COUNT {
    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    let key = (state >> 8) as f32 / 1000.0 - 8000.0;
    floats[slot * stride_floats] = 0.0; // cx
    floats[slot * stride_floats + 1] = key; // cy - the orderBy "y" shape
    floats[slot * stride_floats + 2] = slot as f32; // marker
  }
  let src = bytes(&floats);
  let stride = stride_floats * 4;
  let mut scratch = OrderScratch::default();
  let dst = sorted(&field_order(1), stride, &src, &mut scratch);
  let mut seen = vec![false; COUNT];
  let mut last = f32::NEG_INFINITY;
  for i in 0..COUNT {
    let key = record_float(&dst, stride, i, 1);
    assert!(key >= last, "keys must be non-decreasing at record {i}");
    last = key;
    let marker = record_float(&dst, stride, i, 2) as usize;
    assert!(!seen[marker], "record {marker} sorted twice");
    seen[marker] = true;
  }
  // Scratch reuse: a second sort over the same population is identical.
  assert_eq!(dst, sorted(&field_order(1), stride, &src, &mut scratch), "reused scratch must not change the result");
}

#[test]
fn the_sort_handles_the_trivial_populations() {
  let mut scratch = OrderScratch::default();
  assert!(sorted(&field_order(0), 8, &[], &mut scratch).is_empty());
  let src = bytes(&[5.0, 7.0]);
  assert_eq!(sorted(&field_order(0), 8, &src, &mut scratch), src, "one record copies through");
}

// The index materialization: `indices.stride` is the handed-off record's
// byte stride (a positive multiple of 4 the key must fit), stored as-is;
// the sorted permutation writes as u32 ids with the sentinel filling the
// rest of the buffer, so no stale id survives a shrink.
#[test]
fn parse_and_materialize_indices() {
  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(32.0))
    .expect("an indexed position order parses");
  assert_eq!(indexed.indices, Some(32));
  assert_eq!(indexed.mirror_stride(64), 12, "the mirror holds the key column, not the id stream or the record");
  assert_eq!(field_order(0).mirror_stride(52), 52, "without indices the instance record is the record");
  let odd = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), false, None, Some(30.0));
  assert!(odd.expect_err("a stride off the float grid").contains("multiple of 4"));
  let zero = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), false, None, Some(0.0));
  assert!(zero.expect_err("a zero stride").contains("positive"));
  let tight = InstanceOrder::parse(None, Some(2.0), Some([0.0, 0.0, 1.0]), false, None, Some(16.0));
  assert!(tight.expect_err("a vec3 at float 2 of a 16-byte record").contains("does not fit"));

  // Three sorted slots into a buffer of six id slots: ids, then sentinels.
  let perm = [2u32, 0, 1];
  let mut dst = vec![0xAAu8; 6 * 4];
  materialize_indices(&perm, &mut dst);
  let ids: Vec<u32> = dst.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect();
  assert_eq!(ids, vec![2, 0, 1, INDEX_NONE, INDEX_NONE, INDEX_NONE]);
  // A trailing partial u32 is left alone; an empty permutation is all sentinel.
  let mut odd = vec![0x11u8; 9];
  materialize_indices(&[], &mut odd);
  assert_eq!(&odd[..8], &[0xFF; 8]);
  assert_eq!(odd[8], 0x11);
}

// The hand-off's key column: parsed from the API's byte stride and float
// offset, it names what the indexed mirror keeps of each record, and the
// entry's order must describe the same column when it attaches.
#[test]
fn key_column_parses_and_matches_the_order() {
  let column = KeyColumn::parse(32.0, None, Some(0.0), None).expect("a position key at float 0 of 32-byte records");
  assert_eq!(column, KeyColumn { stride: 32, offset: 0, len: 12, packed: None });
  let field_column = KeyColumn::parse(16.0, Some(3.0), None, None).expect("a field key at float 3 of 16-byte records");
  assert_eq!(field_column, KeyColumn { stride: 16, offset: 12, len: 4, packed: None });
  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(32.0))
    .expect("an indexed position order parses");
  assert_eq!(indexed.key_column(), Some(column), "the order expects the column the hand-off declared");
  assert_eq!(field_order(0).key_column(), None, "a gathered order keeps whole records");
  let shifted = InstanceOrder::parse(None, Some(1.0), Some([0.0, 0.0, 1.0]), true, None, Some(32.0)).expect("parses");
  assert_ne!(shifted.key_column(), Some(column), "a different offset is a different column");

  let both = KeyColumn::parse(32.0, Some(0.0), Some(0.0), None);
  assert!(both.expect_err("both keys").contains("not both"));
  let neither = KeyColumn::parse(32.0, None, None, None);
  assert!(neither.expect_err("no key").contains("needs field or position"));
  let odd = KeyColumn::parse(30.0, None, Some(0.0), None);
  assert!(odd.expect_err("a stride off the float grid").contains("multiple of 4"));
  let tight = KeyColumn::parse(16.0, None, Some(2.0), None);
  assert!(tight.expect_err("a vec3 at float 2 of a 16-byte record").contains("does not fit"));
  let fraction = KeyColumn::parse(16.0, None, Some(0.5), None);
  assert!(fraction.expect_err("a fractional offset").contains("float offset"));
}

// Extraction keeps the key bytes of every record, in slot order, and the
// sort reads the column with the key rebased to offset 0 - the same
// permutation the whole records would give.
#[test]
fn key_column_extracts_what_the_sort_reads() {
  // Three 16-byte records: [x y z w], the position at float 1.
  let records = bytes(&[9.0, 1.0, 2.0, 3.0, 9.0, 4.0, 5.0, 6.0, 9.0, 7.0, 8.0, 9.0]);
  let column = KeyColumn::parse(16.0, None, Some(1.0), None).expect("parses");
  assert!(column.check_records(records.len()).is_ok());
  assert!(column.check_records(records.len() - 1).expect_err("a torn record").contains("whole number"));
  let mut keys = vec![0xAAu8; 3];
  column.extract(&records, &mut keys);
  assert_eq!(keys, bytes(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]), "the column replaces the vector");

  // Depth along +z, descending: slot 2 (z = 9) first.
  let order = InstanceOrder::parse(None, Some(1.0), Some([0.0, 0.0, 1.0]), true, None, Some(16.0)).expect("parses");
  let mut scratch = OrderScratch::default();
  order_permutation(&order.mirror_order(), order.mirror_stride(64), &keys, &mut scratch);
  assert_eq!(scratch.perm(), &[2, 1, 0]);
  let mut whole = OrderScratch::default();
  order_permutation(&order, 16, &records, &mut whole);
  assert_eq!(scratch.perm(), whole.perm(), "the column sorts as the records do");
  assert_eq!(field_order(2).mirror_order(), field_order(2), "a gathered order reads its records as declared");
}

// The sort thread: a job's key column sorts to the same permutation the
// in-place sort gives, the ids land in the job's block with the sentinel
// past them, the `done` hook ran, and dropping the worker joins the
// thread.
#[test]
fn sort_worker_round_trips_a_job() {
  let keys = Arc::new(bytes(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]));
  let order = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(12.0))
    .expect("parses")
    .mirror_order();
  let worker = OrderWorker::spawn().expect("a sort thread");
  let done = Arc::new(AtomicBool::new(false));
  let flag = done.clone();
  let job = SortJob {
    entry: (7, 1),
    buffer: 3,
    generation: 1,
    order,
    stride: 12,
    packed: None,
    keys: keys.clone(),
    len: keys.len(),
    perm: Vec::new(),
    ids: Vec::new(),
    block: vec![0u8; 5 * 4],
    done: Some(Box::new(move || flag.store(true, Ordering::Relaxed))),
  };
  assert!(worker.submit(job));
  let mut results = Vec::new();
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
  while results.is_empty() && std::time::Instant::now() < deadline {
    results = worker.drain();
    std::thread::sleep(std::time::Duration::from_millis(1));
  }
  let result = results.pop().expect("the job came back");
  assert_eq!((result.entry, result.buffer, result.generation), ((7, 1), 3, 1));
  assert_eq!(result.perm, vec![2, 1, 0], "descending depth along +z");
  let ids: Vec<u32> = result.block.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect();
  assert_eq!(ids, vec![2, 1, 0, INDEX_NONE, INDEX_NONE]);
  assert!(done.load(Ordering::Relaxed), "the done hook ran");
  assert!(result.work_ms >= 0.0);
  drop(worker);
}

// A packed position key: the hand-off's column names the packing, an
// entry's float position key over the same stride and offset reads it,
// a field key cannot be packed.
#[test]
fn packed_key_column_parses_and_matches_the_order() {
  let packed = PackedKey { format: PackedFormat::parse("unorm16x3").expect("the format") };
  let column = KeyColumn::parse(16.0, None, Some(0.0), Some(packed)).expect("a packed position at float 0");
  assert_eq!(column, KeyColumn { stride: 16, offset: 0, len: 8, packed: Some(packed) });
  assert_eq!(column.mirror_len(), 8, "the mirror holds the two words alone");
  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(16.0))
    .expect("an indexed position order over 16-byte records");
  assert!(column.accepts(indexed.key_column().expect("indexed")), "a position key reads the packed column");
  let shifted = InstanceOrder::parse(None, Some(1.0), Some([0.0, 0.0, 1.0]), true, None, Some(16.0)).expect("parses");
  assert!(!column.accepts(shifted.key_column().expect("indexed")), "a different offset is a different column");
  let float = KeyColumn::parse(16.0, None, Some(0.0), None).expect("a float position");
  assert!(!float.accepts(column), "a float hand-off is not read as packed");

  let field = KeyColumn::parse(16.0, Some(0.0), None, Some(packed));
  assert!(field.expect_err("a packed field").contains("position"));
  assert!(PackedFormat::parse("unorm11-10-11").expect_err("an unknown format").contains("not supported"));
  // Two packed words fit where a vec3 would not.
  assert!(KeyColumn::parse(16.0, None, Some(2.0), Some(packed)).is_ok());
  assert!(KeyColumn::parse(16.0, None, Some(2.0), None).is_err());
  assert!(KeyColumn::parse(16.0, None, Some(3.0), Some(packed)).expect_err("past the end").contains("does not fit"));

  // The LOD threshold: an indexed order only, finite and non-negative.
  let lod = indexed.with_lod(0.5).expect("a threshold");
  assert_eq!(lod.lod_threshold, 0.5);
  assert!(field_order(0).with_lod(0.5).expect_err("a gathered order").contains("indexed"));
  assert!(indexed.with_lod(-1.0).expect_err("negative").contains("non-negative"));
  assert!(indexed.with_lod(f64::NAN).expect_err("NaN").contains("finite"));
}

// Records of 16 bytes: the packed position words at float 0 (x | y << 16,
// then z with junk in its high half), the rest junk; positions on the
// quantization grid of their run's box, so the float key and the packed
// key agree exactly. The runs are `run_len` records each (the last
// partial), their boxes 1 << 17 apart along every axis, and the ramp
// ranks the records of a run by (run length - rank): each run's
// importance falls along it, as a bake stores them.
fn packed_cloud(count: usize, run_len: usize) -> (Vec<u8>, RunTable, Vec<f32>) {
  let runs = count.div_ceil(run_len);
  let mut bounds = Vec::new();
  for c in 0..runs {
    // Box c: each axis over 65535 steps of 2 (exact in f32 at these
    // magnitudes).
    let min = [c as f32 * 131072.0, c as f32 * 131072.0, c as f32 * 131072.0];
    let max = [min[0] + 65535.0 * 2.0, min[1] + 65535.0 * 2.0, min[2] + 65535.0 * 2.0];
    bounds.push([min[0], min[1], min[2], max[0], max[1], max[2]]);
  }
  let (records, zs) = packed_records(count, &bounds, run_len);
  let starts: Vec<u32> = (0..runs).map(|c| (c * run_len) as u32).collect();
  let ramp = falling_ramp(count, &starts);
  (records, RunTable { bounds, starts, ramp }, zs)
}

// `count` packed records at random grid positions inside the box of their
// run (`run_len` per box), and each record's decoded z.
fn packed_records(count: usize, bounds: &[[f32; 6]], run_len: usize) -> (Vec<u8>, Vec<f32>) {
  let mut records = Vec::new();
  let mut zs = Vec::new();
  let mut state = 12345u32;
  let mut next = || {
    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    state >> 8
  };
  for i in 0..count {
    let c = i / run_len;
    let (qx, qy, qz) = (next() % 65536, next() % 65536, next() % 65536);
    records.extend_from_slice(&(qx | (qy << 16)).to_ne_bytes());
    records.extend_from_slice(&(qz | 0xEEEE_0000).to_ne_bytes());
    records.extend_from_slice(&[0xEEu8; 8]);
    zs.push(bounds[c][2] + qz as f32 * (bounds[c][5] - bounds[c][2]) / 65535.0);
  }
  (records, zs)
}

// A ramp whose run of `len` records has importance (len - rank) at rank:
// sample i at rank i x len / RUN_RAMP_SAMPLES.
fn falling_ramp(count: usize, starts: &[u32]) -> Vec<f32> {
  let mut ramp = Vec::new();
  for (r, &start) in starts.iter().enumerate() {
    let end = starts.get(r + 1).map_or(count, |&s| s as usize);
    let len = end - start as usize;
    for i in 0..RUN_RAMP_SAMPLES {
      ramp.push((len - i * len / RUN_RAMP_SAMPLES) as f32);
    }
  }
  ramp
}

// Every run whole: no view, no threshold, no budget.
const WHOLE: Selection = Selection { view: None, viewport: [1.0, 1.0], threshold: 0.0, budget: usize::MAX };

// The ids an index block holds.
fn block_ids(block: &[u8]) -> Vec<u32> {
  block.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect()
}

// The packed sort over the words in storage order gives the float sort's
// record order along the direction, and the materialization through the
// selected ids writes record ids.
#[test]
fn packed_key_sorts_as_the_float_key_does() {
  let count = 700;
  let (records, table, zs) = packed_cloud(count, 256);
  let packed = PackedKey { format: PackedFormat::Unorm16x3 };
  let column = KeyColumn::parse(16.0, None, Some(0.0), Some(packed)).expect("parses");
  column.check_packed(records.len(), &table).expect("a valid hand-off");
  let mut words = Vec::new();
  column.extract(&records, &mut words);
  assert_eq!(words.len(), count * 8);

  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(16.0))
    .expect("parses")
    .mirror_order();
  let mut scratch = OrderScratch::default();
  assert_eq!(order_packed(&indexed, packed, &words, &table, &WHOLE, &mut scratch), count);
  let mut dst = vec![0u8; (count + 3) * 4];
  materialize_indices_through(scratch.perm(), scratch.ids(), &mut dst);
  let ids = block_ids(&dst);
  assert_eq!(&ids[count..], &[INDEX_NONE; 3]);
  // Descending z: each drawn record's z is no larger than the previous.
  let mut last = f32::INFINITY;
  let mut seen = vec![false; count];
  for &id in &ids[..count] {
    let z = zs[id as usize];
    assert!(z <= last, "record {id} at z {z} drawn after z {last}");
    last = z;
    assert!(!seen[id as usize], "record {id} drawn twice");
    seen[id as usize] = true;
  }
  // The same order the float key column gives (equal z keep slot order
  // under both).
  let floats: Vec<u8> =
    (0..count).flat_map(|i| [0.0f32, 0.0, zs[i]].iter().flat_map(|f| f.to_ne_bytes()).collect::<Vec<u8>>()).collect();
  let mut whole = OrderScratch::default();
  order_permutation(&indexed, 12, &floats, &mut whole);
  assert_eq!(&ids[..count], whole.perm(), "the packed key sorts the depths the float key sorts");
}

// The packed hand-off's contract: a box, a start and a ramp per run,
// the runs tiling the records from 0, the ramps non-increasing.
#[test]
fn packed_hand_off_is_validated() {
  let (records, table, _) = packed_cloud(300, 256);
  let packed = PackedKey { format: PackedFormat::Unorm16x3 };
  let column = KeyColumn::parse(16.0, None, Some(0.0), Some(packed)).expect("parses");
  assert!(column.check_packed(records.len(), &table).is_ok());
  let float = KeyColumn::parse(16.0, None, Some(0.0), None).expect("parses");
  assert!(float.check_packed(records.len(), &table).expect_err("a float key").contains("not packed"));
  let short = RunTable { bounds: table.bounds[..1].to_vec(), ..table.clone() };
  assert!(column.check_packed(records.len(), &short).expect_err("one box for two runs").contains("boxes"));
  let ramp = RunTable { ramp: table.ramp[..RUN_RAMP_SAMPLES].to_vec(), ..table.clone() };
  assert!(column.check_packed(records.len(), &ramp).expect_err("one ramp for two runs").contains("ramp samples"));
  let late = RunTable { starts: vec![1, 256], ..table.clone() };
  assert!(column.check_packed(records.len(), &late).expect_err("a first run at 1").contains("not 0"));
  let backwards = RunTable { starts: vec![0, 300], ..table.clone() };
  assert!(column.check_packed(records.len(), &backwards).expect_err("an empty last run").contains("runs ascend"));
  let past = RunTable { starts: vec![0, 400], ..table.clone() };
  assert!(column.check_packed(records.len(), &past).expect_err("a run past the count").contains("runs ascend"));
  let mut rising = table.clone();
  rising.ramp[3] = rising.ramp[2] + 1.0;
  assert!(column.check_packed(records.len(), &rising).expect_err("a rising ramp").contains("non-increasing"));
  let mut nan = table.clone();
  nan.ramp[0] = f32::NAN;
  assert!(column.check_packed(records.len(), &nan).expect_err("a NaN sample").contains("finite"));
  // No records: no runs.
  let empty = RunTable { bounds: vec![], starts: vec![], ramp: vec![] };
  assert!(empty.check(0).is_ok());
  assert!(table.check(0).expect_err("runs for nothing").contains("no records"));
  assert!(empty.check(5).expect_err("records with no runs").contains("no runs"));
}

// Without a view the budget alone thins, by importance across the whole
// population: every run keeps a prefix, and the prefixes are cut at one
// importance floor.
#[test]
fn a_budget_without_a_view_is_an_importance_prefix() {
  let count = 700;
  let (records, table, _) = packed_cloud(count, 256);
  let packed = PackedKey { format: PackedFormat::Unorm16x3 };
  let column = KeyColumn::parse(16.0, None, Some(0.0), Some(packed)).expect("parses");
  let mut words = Vec::new();
  column.extract(&records, &mut words);
  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(16.0))
    .expect("parses")
    .mirror_order();
  let mut scratch = OrderScratch::default();
  let sel = Selection { budget: 300, ..WHOLE };
  let selected = order_packed(&indexed, packed, &words, &table, &sel, &mut scratch);
  assert!(selected <= 300, "{selected} over budget");
  assert!(selected >= 297, "{selected} under a 300 budget the step fill meets");
  assert_eq!(scratch.ids().len(), selected);
  // Each run keeps a prefix: its kept ids are its first records. The
  // importance floor is one number: the runs of 256 keep the same count
  // and the run of 188 (importance 188 - rank) keeps 68 fewer.
  let kept: Vec<usize> = scratch.runs().iter().map(|&(_, len)| len as usize).collect();
  for &(start, len) in scratch.runs() {
    for k in 0..len {
      assert!(scratch.ids().contains(&(start + k)), "record {} of run at {start} dropped before its tail", start + k);
    }
  }
  assert_eq!(kept.len(), 3);
  assert!((kept[0] as i64 - kept[1] as i64).abs() <= 1, "kept {kept:?}");
  assert!((kept[0] as i64 - kept[2] as i64 - 68).abs() <= 2, "kept {kept:?}");
  // A budget of 0 selects nothing; a budget at the population everything.
  assert_eq!(order_packed(&indexed, packed, &words, &table, &Selection { budget: 0, ..WHOLE }, &mut scratch), 0);
  assert_eq!(
    order_packed(&indexed, packed, &words, &table, &Selection { budget: count, ..WHOLE }, &mut scratch),
    count
  );
}

// A GL perspective (near 1, far 1000, focal f) looking down -z from the
// origin, column-major.
fn perspective(f: f32) -> OrderView {
  let (n, fa) = (1.0f32, 1000.0f32);
  let mut m = [0.0f32; 16];
  m[0] = f;
  m[5] = f;
  m[10] = -(fa + n) / (fa - n);
  m[14] = -2.0 * fa * n / (fa - n);
  m[11] = -1.0;
  OrderView { clip: m }
}

// Three runs of 100 records with boxes placed in model space: one in
// view near the eye, one in view far away, one behind the eye.
fn placed_cloud() -> (Vec<u8>, RunTable) {
  let bounds = vec![
    [-1.0, -1.0, -11.0, 1.0, 1.0, -10.0],
    [-1.0, -1.0, -101.0, 1.0, 1.0, -100.0],
    [-1.0, -1.0, 10.0, 1.0, 1.0, 11.0],
  ];
  let (records, _) = packed_records(300, &bounds, 100);
  let starts = vec![0, 100, 200];
  // Importance (len - rank) / len: 1 down to 0.01.
  let ramp = falling_ramp(300, &starts).iter().map(|v| v / 100.0).collect();
  (records, RunTable { bounds, starts, ramp })
}

// The view culls the run behind the eye whole and cuts the visible runs
// by their projected scale: at a threshold the near run keeps the share
// of its ramp above it and the far run nothing; a lower threshold keeps
// both whole; a box around the eye is kept whole whatever the threshold.
#[test]
fn a_view_culls_and_thins_the_runs_by_projected_scale() {
  let (records, table) = placed_cloud();
  let packed = PackedKey { format: PackedFormat::Unorm16x3 };
  let column = KeyColumn::parse(16.0, None, Some(0.0), Some(packed)).expect("parses");
  let mut words = Vec::new();
  column.extract(&records, &mut words);
  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), true, None, Some(16.0))
    .expect("parses")
    .mirror_order();
  let mut scratch = OrderScratch::default();
  let view = perspective(1.0);
  assert_eq!(view.direction(), Some([0.0, 0.0, -1.0]), "the w row is the depth direction");
  // No threshold: the two visible runs whole, the one behind the eye out.
  let sel = Selection { view: Some(view), viewport: [1000.0, 1000.0], threshold: 0.0, budget: usize::MAX };
  assert_eq!(order_packed(&indexed, packed, &words, &table, &sel, &mut scratch), 200);
  assert_eq!(scratch.runs(), &[(0, 100), (100, 100)]);
  // 1000 px: the near run's pixel scale squared is (500 / 10)^2 = 2500,
  // so its floor is 0.4 of importance: 60 records; the far run's is
  // (500 / 100)^2 = 25, a floor of 40: nothing.
  let sel = Selection { threshold: 1000.0, ..sel };
  let selected = order_packed(&indexed, packed, &words, &table, &sel, &mut scratch);
  assert_eq!(scratch.runs().len(), 1);
  let (start, kept) = scratch.runs()[0];
  assert_eq!(start, 0);
  assert!((58..=62).contains(&kept), "near run kept {kept}");
  assert_eq!(selected as u32, kept);
  // The drawn order is back to front: the ids are a prefix of the near
  // run, every one of them.
  let mut dst = vec![0u8; 100 * 4];
  materialize_indices_through(scratch.perm(), scratch.ids(), &mut dst);
  let ids = block_ids(&dst);
  assert!(ids[..kept as usize].iter().all(|&id| id < kept));
  assert!(ids[kept as usize..].iter().all(|&id| id == INDEX_NONE));
  // A threshold the far run clears: its floor at 1 px is 0.04, under the
  // ramp's last sample (rank 93, 0.07), so the run is whole.
  let sel = Selection { threshold: 1.0, ..sel };
  assert_eq!(order_packed(&indexed, packed, &words, &table, &sel, &mut scratch), 200);
  // A budget under the thinned total raises the floor until it fits.
  let sel = Selection { threshold: 1.0, budget: 120, ..sel };
  let selected = order_packed(&indexed, packed, &words, &table, &sel, &mut scratch);
  assert!(selected <= 120 && selected >= 110, "{selected}");
  // The eye inside a run's box: kept whole at any threshold, and a budget
  // below it cuts it in proportion.
  let mut inside = table.clone();
  inside.bounds[0] = [-1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
  let sel = Selection { threshold: 1e9, budget: usize::MAX, ..sel };
  assert_eq!(order_packed(&indexed, packed, &words, &inside, &sel, &mut scratch), 100);
  let sel = Selection { budget: 10, ..sel };
  assert_eq!(order_packed(&indexed, packed, &words, &inside, &sel, &mut scratch), 10);
  // A flat ramp (every record alike) is all or nothing to a threshold:
  // the budget still lands, filled in proportion across the step.
  let mut flat = table.clone();
  flat.ramp.iter_mut().for_each(|v| *v = 1.0);
  let sel = Selection { view: None, viewport: [1.0, 1.0], threshold: 0.0, budget: 100 };
  // (99: each run's share rounds down.)
  let selected = order_packed(&indexed, packed, &words, &flat, &sel, &mut scratch);
  assert!((99..=100).contains(&selected), "{selected}");
  assert_eq!(scratch.runs().len(), 3);
  assert!(scratch.runs().iter().all(|&(_, len)| (33..=34).contains(&len)), "{:?}", scratch.runs());
  // An orthographic matrix orders by its z row.
  let mut ortho = [0.0f32; 16];
  ortho[0] = 1.0;
  ortho[5] = 1.0;
  ortho[10] = -1.0;
  ortho[15] = 1.0;
  assert_eq!(OrderView { clip: ortho }.direction(), Some([0.0, 0.0, -1.0]));
  assert_eq!(OrderView { clip: [0.0; 16] }.direction(), None);
}

// The sort thread takes a packed job: the ids come back mapped through
// the selection, in depth order.
#[test]
fn sort_worker_sorts_a_packed_job() {
  let (records, table, zs) = packed_cloud(40, 256);
  let packed = PackedKey { format: PackedFormat::Unorm16x3 };
  let column = KeyColumn::parse(16.0, None, Some(0.0), Some(packed)).expect("parses");
  let mut words = Vec::new();
  column.extract(&records, &mut words);
  let keys = Arc::new(words);
  let indexed = InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), false, None, Some(16.0))
    .expect("parses")
    .mirror_order();
  let worker = OrderWorker::spawn().expect("a sort thread");
  let job = SortJob {
    entry: (1, 1),
    buffer: 9,
    generation: 1,
    order: indexed,
    stride: 8,
    packed: Some(PackedJob { key: packed, table: Arc::new(table), selection: Selection { budget: 30, ..WHOLE } }),
    keys: keys.clone(),
    len: keys.len(),
    perm: Vec::new(),
    ids: Vec::new(),
    block: vec![0u8; 44 * 4],
    done: None,
  };
  assert!(worker.submit(job));
  let mut results = Vec::new();
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
  while results.is_empty() && std::time::Instant::now() < deadline {
    results = worker.drain();
    std::thread::sleep(std::time::Duration::from_millis(1));
  }
  let result = results.pop().expect("the job came back");
  let ids = block_ids(&result.block);
  // The budget kept a prefix of the one run: 30 of 40.
  let kept = result.ids.len();
  assert_eq!(kept, 30);
  assert_eq!(result.perm.len(), kept);
  assert!(ids[kept..].iter().all(|&id| id == INDEX_NONE));
  let mut last = f32::NEG_INFINITY;
  for &id in &ids[..kept] {
    assert!(id < kept as u32, "a record of the kept prefix");
    assert!(zs[id as usize] >= last, "ascending z");
    last = zs[id as usize];
  }
  drop(worker);
}

// --- Cells ---

// Records of [cx, cy, w, h, rot, minScreenPx], the extent over them.
const CELL_RECORD: usize = 24;
const CELL_EXTENT: RecordExtent = RecordExtent { position: 0, size: 8, rotation: Some(16), min_screen_px: Some(20) };

fn cell_records(records: &[[f32; 6]]) -> Vec<u8> {
  bytes(&records.iter().flatten().copied().collect::<Vec<f32>>())
}

fn boxes_of(src: &[u8]) -> Vec<f32> {
  let mut boxes = Vec::new();
  CELL_EXTENT.boxes(CELL_RECORD, src, &mut boxes);
  boxes
}

// A 2d lattice of 10-unit cells over x and y.
const GRID: Lattice = Lattice { origin: [0.0; 3], cell: [10.0, 10.0, 0.0] };

#[test]
fn cells_combine_with_any_key_or_none() {
  let none = Lattice { origin: [0.0; 3], cell: [0.0; 3] };
  assert!(field_order(1).with_cells(none, None, None).expect_err("no cut axis").contains("positive"));
  let bad = Lattice { origin: [0.0; 3], cell: [-1.0, 1.0, 0.0] };
  assert!(field_order(1).with_cells(bad, None, None).is_err());
  let culled = field_order(1).with_cells(GRID, Some(CELL_EXTENT), Some(true)).expect("cells over a field key");
  assert_eq!(culled.cells.map(|c| c.lattice), Some(GRID));
  assert!(culled.culls());
  // The switch decides whether the cells cull; absent is off.
  assert!(!field_order(1).with_cells(GRID, None, None).expect("cells, no switch").culls());
  assert!(!field_order(1).with_cells(GRID, None, Some(false)).expect("cells, switched off").culls());
  let position =
    InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), false, None, None).expect("position order");
  assert!(position.with_cells(GRID, None, Some(true)).is_ok(), "a position key culls too");
  let indexed =
    InstanceOrder::parse(None, Some(0.0), Some([0.0, 0.0, 1.0]), false, None, Some(16.0)).expect("an indexed order");
  assert!(indexed.with_cells(GRID, None, Some(true)).expect_err("cells on an indexed order").contains("runs"));
  let margined = culled.with_cull_margin(12.0).expect("a margin on cells");
  assert_eq!(margined.cells.map(|c| c.margin), Some(12.0));
  assert!(culled.with_cull_margin(-1.0).expect_err("a negative margin").contains("non-negative"));
  assert!(culled.with_cull_margin(f64::NAN).is_err());
  assert!(field_order(1).with_cull_margin(1.0).expect_err("no cells").contains("cells"));
  // The extent's fields must fit the record.
  assert!(culled.check_stride(CELL_RECORD).is_ok());
  assert!(culled.check_stride(20).expect_err("minScreenPx past the record").contains("minScreenPx"));
}

#[test]
fn order_options_take_cells_beside_the_key() {
  let cells = |size| Some(CellOptions { size, origin: None, extent: None, cull: None, margin: None });
  let key = |field| Some(KeyOptions { field: Some(field), ..Default::default() });
  // Nothing declared: no order.
  assert_eq!(InstanceOrder::from_options(OrderOptions::default()).expect("nothing"), None);
  // Cells alone: slot order, culled under the switch.
  let culled = |size| Some(CellOptions { size, origin: None, extent: None, cull: Some(true), margin: None });
  let alone = OrderOptions { cells: culled(Some(CellSize::Lattice([10.0, 10.0, 0.0]))), ..Default::default() };
  let grid = InstanceOrder::from_options(alone).expect("cells alone").expect("an order");
  assert_eq!(grid.key, None);
  assert_eq!(grid.cells.map(|c| c.lattice), Some(GRID));
  assert!(grid.culls());
  // One number is square cells in x and y, under a key as without one.
  let square = OrderOptions { key: key(1.0), cells: cells(Some(CellSize::Square(16.0))), ..Default::default() };
  let square = InstanceOrder::from_options(square).expect("cells beside a field key").expect("an order");
  assert_eq!(square.key, Some(OrderKey::Field { offset: 4 }));
  assert_eq!(square.cells.map(|c| c.lattice.cell), Some([16.0, 16.0, 0.0]));
  assert!(!square.culls(), "cells without the switch cull nothing");
  let origin = Some(CellOptions {
    size: Some(CellSize::Square(16.0)),
    origin: Some([5.0, 0.0, 0.0]),
    extent: None,
    cull: None,
    margin: None,
  });
  let placed = InstanceOrder::from_options(OrderOptions { key: key(1.0), cells: origin, ..Default::default() })
    .expect("an origin")
    .expect("an order");
  assert_eq!(placed.cells.map(|c| c.lattice.origin), Some([5.0, 0.0, 0.0]));
  // Cells need a size.
  let sizeless = OrderOptions { cells: cells(None), ..Default::default() };
  assert!(InstanceOrder::from_options(sizeless).expect_err("no size").contains("size"));
  // A key object without a key, and lod off an indexed order, throw.
  let keyless = OrderOptions { key: Some(KeyOptions::default()), ..Default::default() };
  assert!(InstanceOrder::from_options(keyless).expect_err("no key").contains("needs a key"));
  let lod = OrderOptions { key: Some(KeyOptions { lod: Some(1.0), ..key(1.0).expect("key") }), ..Default::default() };
  assert!(InstanceOrder::from_options(lod).expect_err("lod on a field key").contains("indexed"));
}

#[test]
fn an_extent_reads_a_rotated_box_and_the_screen_floor_reach() {
  let half_turn = std::f32::consts::FRAC_PI_2;
  let src = cell_records(&[
    [5.0, 5.0, 4.0, 2.0, half_turn, 0.0],
    [0.0, 0.0, 0.0, 3.0, 0.0, 0.0],
    [1.0, 1.0, 2.0, 1.0, 0.0, 8.0],
  ]);
  let boxes = boxes_of(&src);
  assert_eq!(boxes.len(), 3 * CELL_BOX_FLOATS);
  // A quarter turn swaps the extents.
  let b = CellBox::read(&boxes, 0);
  for (got, want) in b.bounds.iter().zip([4.0, 3.0, 0.0, 6.0, 7.0, 0.0]) {
    assert!((got - want).abs() < 1e-5, "{:?}", b.bounds);
  }
  // A zero axis draws nothing.
  assert!(CellBox::read(&boxes, 1).is_empty());
  // A 2:1 sprite floored at 8 px reaches half its diagonal at the floor:
  // 8 * sqrt(1 + 4) / 2.
  assert!((CellBox::read(&boxes, 2).px - 8.0 * 5.0f32.sqrt() / 2.0).abs() < 1e-4);
  // Past the column's end, the empty box.
  assert!(CellBox::read(&boxes, 3).is_empty());
}

// Stand-ins (`StandIn`): where each draws in its host's order, and the
// runs the host is cut into around them.

mod stand_in {
  use crate::gpu::{
    check_stand_in_layouts, stand_in_breaks, stand_in_segments, BufferStride, CellBox, CellIndex, DrawList, ListOrder,
    OrderKey, OrderScratch, OrderView, StandInStep, StepMode, MAX_BUFFERS,
  };
  use crate::spatial::Lattice;

  // The target size a screen reach is measured in.
  const VIEWPORT: [f32; 2] = [1000.0, 1000.0];
  // A record: its sort key (float 0) and a marker (float 1).
  const STRIDE: usize = 8;
  // Stand-in entry ids, apart from any record index.
  const A: u64 = 101;
  const B: u64 = 102;
  const C: u64 = 103;

  fn records(keys: &[f32]) -> Vec<u8> {
    keys.iter().enumerate().flat_map(|(slot, k)| [*k, slot as f32]).flat_map(|f| f.to_ne_bytes()).collect()
  }

  fn rect(cx: f32, cy: f32, size: f32) -> CellBox {
    let h = size * 0.5;
    CellBox { bounds: [cx - h, cy - h, 0.0, cx + h, cy + h, 0.0], px: 0.0 }
  }

  // The y-down orthographic view over a `w` x `h` world rectangle at the
  // origin.
  fn view(w: f32, h: f32) -> OrderView {
    let mut m = [0.0f32; 16];
    m[0] = 2.0 / w;
    m[5] = -2.0 / h;
    m[10] = -1.0;
    m[12] = -1.0;
    m[13] = 1.0;
    m[15] = 1.0;
    OrderView { clip: m }
  }

  #[test]
  fn breaks_follow_slot_order_without_a_list() {
    // No list: the position is the record, sorted, and a record past the
    // drawn count draws no stand-in.
    let breaks = stand_in_breaks(&[(5, A), (1, B), (9, C)], None, 8);
    assert_eq!(breaks, vec![(1, B), (5, A)]);
  }

  #[test]
  fn breaks_follow_a_field_key() {
    // Keys 3, 1, 2, 0: drawn order 3, 1, 2, 0.
    let recs = records(&[3.0, 1.0, 2.0, 0.0]);
    let order = ListOrder { key: OrderKey::Field { offset: 0 }, descending: false, stride: STRIDE, records: &recs };
    let mut list = DrawList::default();
    list.build_all(4, Some(&order), &mut OrderScratch::default());
    assert_eq!(list.list(), &[3, 1, 2, 0]);
    let breaks = stand_in_breaks(&[(0, A), (2, B)], Some(&list), list.len());
    assert_eq!(breaks, vec![(2, B), (3, A)]);
    // The key moves record 0 to the front: its stand-in moves with it.
    let moved = records(&[-1.0, 1.0, 2.0, 0.0]);
    let order = ListOrder { key: OrderKey::Field { offset: 0 }, descending: false, stride: STRIDE, records: &moved };
    list.build_all(4, Some(&order), &mut OrderScratch::default());
    assert_eq!(stand_in_breaks(&[(0, A), (2, B)], Some(&list), list.len()), vec![(0, A), (3, B)]);
  }

  #[test]
  fn a_culled_record_draws_no_stand_in() {
    // Records 0 and 2 in a 100 x 100 view, record 1 far outside it.
    let boxes: Vec<f32> = [rect(10.0, 10.0, 4.0), rect(5000.0, 5000.0, 4.0), rect(50.0, 50.0, 4.0)]
      .iter()
      .flat_map(|b| b.floats())
      .collect();
    let mut index = CellIndex::new(Lattice { origin: [0.0, 0.0, 0.0], cell: [100.0, 100.0, 0.0] });
    index.update(&boxes, 0..3);
    let mut list = DrawList::default();
    list.build(&index, &boxes, Some(&view(100.0, 100.0)), VIEWPORT, None, &mut OrderScratch::default());
    assert_eq!(list.list(), &[0, 2]);
    // Record 2 sits at list position 1; record 1 is culled.
    assert_eq!(stand_in_breaks(&[(1, A), (2, B)], Some(&list), list.len()), vec![(1, B)]);
    // A list capped below its visible set draws no stand-in past the cut.
    assert_eq!(stand_in_breaks(&[(2, B)], Some(&list), 1), vec![]);
  }

  #[test]
  fn a_rebuild_that_moves_a_record_moves_its_break() {
    // Under the view, then the record's box moves out: the rebuilt list
    // drops it, and its stand-in with it.
    let place = |x: f32| -> Vec<f32> {
      [rect(10.0, 10.0, 4.0), rect(x, 20.0, 4.0), rect(30.0, 30.0, 4.0)].iter().flat_map(|b| b.floats()).collect()
    };
    let mut index = CellIndex::new(Lattice { origin: [0.0, 0.0, 0.0], cell: [100.0, 100.0, 0.0] });
    let boxes = place(20.0);
    index.update(&boxes, 0..3);
    let mut list = DrawList::default();
    let v = view(100.0, 100.0);
    list.build(&index, &boxes, Some(&v), VIEWPORT, None, &mut OrderScratch::default());
    assert_eq!(stand_in_breaks(&[(1, A)], Some(&list), list.len()), vec![(1, A)]);
    let boxes = place(5000.0);
    index.update(&boxes, 1..2);
    list.build(&index, &boxes, Some(&v), VIEWPORT, None, &mut OrderScratch::default());
    assert_eq!(stand_in_breaks(&[(1, A)], Some(&list), list.len()), vec![]);
  }

  #[test]
  fn segments_cut_the_host_around_its_stand_ins() {
    // No break: the host's whole range, as before.
    assert_eq!(stand_in_segments(5, &[]), vec![StandInStep::Host { first: 0, count: 5 }]);
    // Breaks at 0, 2 and 3 of 5: no empty run, each stand-in in place.
    assert_eq!(
      stand_in_segments(5, &[(0, A), (2, B), (3, C)]),
      vec![
        StandInStep::StandIn { draw: A, at: 0 },
        StandInStep::Host { first: 1, count: 1 },
        StandInStep::StandIn { draw: B, at: 2 },
        StandInStep::StandIn { draw: C, at: 3 },
        StandInStep::Host { first: 4, count: 1 },
      ]
    );
    // The last record stood in for; a break past the count draws nothing.
    assert_eq!(
      stand_in_segments(3, &[(2, A), (7, B)]),
      vec![StandInStep::Host { first: 0, count: 2 }, StandInStep::StandIn { draw: A, at: 2 }]
    );
    // A host drawing nothing draws no stand-in.
    assert_eq!(stand_in_segments(0, &[(0, A)]), vec![]);
  }

  fn strides(list: &[(StepMode, usize)]) -> [BufferStride; MAX_BUFFERS] {
    let mut out = [BufferStride::default(); MAX_BUFFERS];
    for (i, &(step, stride)) in list.iter().enumerate() {
      out[i] = BufferStride { step, stride };
    }
    out
  }

  #[test]
  fn a_stand_in_declares_the_hosts_instance_layouts() {
    let host = strides(&[(StepMode::Instance, 80), (StepMode::Instance, 24)]);
    let ok = strides(&[(StepMode::Instance, 80), (StepMode::Instance, 24), (StepMode::Vertex, 60)]);
    assert_eq!(check_stand_in_layouts(&host, &ok), Ok(()));
    let missing = strides(&[(StepMode::Instance, 80), (StepMode::Vertex, 60)]);
    assert!(check_stand_in_layouts(&host, &missing).expect_err("a missing layout").contains("layout 1"));
    let stride = strides(&[(StepMode::Instance, 64), (StepMode::Instance, 24)]);
    assert!(check_stand_in_layouts(&host, &stride).expect_err("another stride").contains("layout 0"));
    let extra = strides(&[(StepMode::Instance, 80), (StepMode::Instance, 24), (StepMode::Instance, 16)]);
    assert!(check_stand_in_layouts(&host, &extra).expect_err("an extra instance layout").contains("layout 2"));
    let vertex_host = strides(&[(StepMode::Vertex, 8)]);
    assert!(check_stand_in_layouts(&vertex_host, &ok).expect_err("no host records").contains("no instance records"));
  }
}
