use std::collections::HashMap;
use std::rc::Rc;

use crate::gpu::{
  check_stand_in_layouts, BufferIds, BufferStride, DrawBounds, DrawRange, StandIn, UniformTable, MAX_BUFFERS,
};

// UI-side mirror of one shader/pipeline target, seeded by its create reply
// (fused paths, whose program is anonymous) or derived from the pipeline
// mirror (the split path). What update-path validation reads.
pub(super) struct TargetMirror {
  /// The program's active uniforms; Rc-shared with the program and pipeline
  /// mirrors on the split path. Empty (and unused) for a draw target, whose
  /// programs live per entry.
  pub(super) uniforms: Rc<UniformTable>,
  /// The target's current resolved draw range, what set_draw merges partial
  /// updates against. None for draw targets (whose ranges live per entry).
  pub(super) draw: Option<DrawRange>,
  /// The fetch bounds and range vocabulary for set_draw, captured at create
  /// (see `DrawBounds` for why a captured bound stays correct).
  pub(super) bounds: DrawBounds,
  /// The buffer ids the target's fixed-kind pass reads (layouts and
  /// index), so a buffer write can name the targets whose pixels it
  /// changes (see `note_buffer_content`) and a buffer swap has a current
  /// value to merge into. All zero for draw targets, whose buffers live per
  /// entry.
  pub(super) buffers: BufferIds,
  /// Some = a draw target: the mutable ordered draw list, mirrored per entry
  /// (the flat fields above then describe nothing). None for the fixed
  /// kinds, whose one pass the flat fields describe.
  pub(super) entries: Option<DrawListMirror>,
}

// UI-side mirror of a sub-target (a draw target created `into` another):
// the parent and the rectangle it renders into (top-left origin). What
// binding validation reads to keep a tile out of the sampler graph and to
// treat parent and tiles as one target for feedback and cycle questions.
pub(super) struct SubTargetMirror {
  pub(super) parent: u64,
  pub(super) x: i32,
  pub(super) y: i32,
  pub(super) width: u32,
  pub(super) height: u32,
}

// UI-side mirror of a draw target's entry list: stable id allocation plus
// per-entry validation state. Entry ids are target-scoped and never reused,
// so a stale id from a removed entry errors instead of aliasing.
pub(super) struct DrawListMirror {
  /// Whether the target owns depth storage (the addDraw depth-compatibility
  /// check reads this against the pipeline's declared depth state).
  pub(super) depth: bool,
  /// The registry id of the target's depth texture when it was created
  /// with `DepthStorage::Texture` (what `depth_texture` answers, and what
  /// reclaiming the target takes with it).
  pub(super) depth_texture: Option<u64>,
  pub(super) next_draw: u64,
  pub(super) entries: HashMap<u64, EntryMirror>,
  /// The entry ids in draw order, as the raster list stands: what a
  /// partial order from the spatial core is composed into.
  pub(super) order: Vec<u64>,
  /// How many entries are stand-ins: a list with none pays nothing for
  /// them on the per-call paths (update_draw, the rebuild point, the
  /// reorder).
  pub(super) stand_ins: usize,
}

// UI-side mirror of one draw entry: what per-entry update validation reads
// (the same shape as TargetMirror's flat half, per entry).
pub(super) struct EntryMirror {
  /// The entry's program's active uniforms, Rc-shared with the pipeline
  /// mirror.
  pub(super) uniforms: Rc<UniformTable>,
  /// The entry's current resolved draw range, what set_draw_range merges
  /// partial updates against.
  pub(super) draw: DrawRange,
  /// The entry's fetch bounds and range vocabulary (see `TargetMirror::bounds`).
  pub(super) bounds: DrawBounds,
  /// The buffer ids the entry reads (see `TargetMirror::buffers`).
  pub(super) buffers: BufferIds,
  /// The step and stride of each buffer layout of the entry's pipeline:
  /// what a stand-in's layouts are checked against.
  pub(super) strides: [BufferStride; MAX_BUFFERS],
  /// Present on a stand-in: the host record it draws in place of.
  pub(super) stand_in: Option<StandIn>,
  /// Whether the entry's vertex stage reads `gl_InstanceID`: such an entry
  /// takes no stand-in (its runs would restart the id at 0).
  pub(super) instance_id: bool,
  /// On a host: the breaks the raster thread holds (`stand_in_breaks`),
  /// so an unchanged set is not sent again.
  pub(super) breaks: Vec<(u32, u64)>,
}

// UI-side mirror of a registered render pipeline: its program's uniforms, the
// step and record stride of each declared buffer layout, and whether it
// declares depth state, for deriving target/entry mirrors and validating
// adds without an RPC.
pub(super) struct PipelineMirror {
  pub(super) uniforms: Rc<UniformTable>,
  pub(super) strides: [BufferStride; MAX_BUFFERS],
  pub(super) depth: bool,
  /// Whether the program's vertex stage reads `gl_InstanceID`.
  pub(super) instance_id: bool,
}

impl DrawListMirror {
  /// The ids of the entries that draw in their own place (every entry but
  /// the stand-ins): what `set_draw_order` permutes. The entries' own keys
  /// on a list without stand-ins (no allocation).
  pub(super) fn ordered_ids(&self) -> Vec<u64> {
    self.entries.iter().filter(|(_, e)| e.stand_in.is_none()).map(|(&id, _)| id).collect()
  }

  /// Host `host`'s stand-ins, as (record, stand-in id).
  pub(super) fn stand_ins_of(&self, host: u64) -> Vec<(u32, u64)> {
    self.entries.iter().filter_map(|(&id, e)| e.stand_in.filter(|s| s.draw == host).map(|s| (s.record, id))).collect()
  }

  /// Check a stand-in on `stand_in.draw` whose pipeline has the layout
  /// `strides`: the host is an entry of this list that is no stand-in
  /// itself and draws instance records, its record is free, and the
  /// pipeline declares exactly the host's instance-step layouts (index and
  /// stride). Returns the host's buffer ids.
  pub(super) fn check_stand_in(
    &self,
    stand_in: StandIn,
    strides: &[BufferStride; MAX_BUFFERS],
  ) -> Result<BufferIds, String> {
    let host = self
      .entries
      .get(&stand_in.draw)
      .ok_or_else(|| format!("standIn: draw {} not found on the target", stand_in.draw))?;
    if host.stand_in.is_some() {
      return Err(format!("standIn: draw {} is itself a stand-in", stand_in.draw));
    }
    if host.instance_id {
      return Err(format!(
        "standIn: draw {}'s vertex stage reads gl_InstanceID, which restarts at 0 in every run a stand-in cuts the draw into; such a host takes no stand-in",
        stand_in.draw
      ));
    }
    if self.entries.values().any(|e| e.stand_in == Some(stand_in)) {
      return Err(format!("standIn: record {} of draw {} already has a stand-in", stand_in.record, stand_in.draw));
    }
    check_stand_in_layouts(&host.strides, strides).map_err(|e| format!("standIn: draw {}: {e}", stand_in.draw))?;
    Ok(host.buffers)
  }
}

// The entry mirror for (target, draw), sharing the error spelling of every
// per-entry path.
pub(super) fn entry_mirror(
  targets: &HashMap<u64, TargetMirror>,
  target: u64,
  draw: u64,
) -> Result<&EntryMirror, String> {
  let mirror = targets.get(&target).ok_or_else(|| format!("shader texture {target} not found"))?;
  let Some(list) = mirror.entries.as_ref() else {
    return Err(format!("target {target} is not a draw target (create it with createDrawTarget)"));
  };
  list.entries.get(&draw).ok_or_else(|| format!("draw {draw} not found on target {target}"))
}
