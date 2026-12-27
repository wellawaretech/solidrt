use taffy::prelude::*;
use taffy::tree::LayoutInput;
use taffy::{
  compute_block_layout, compute_cached_layout, compute_flexbox_layout, compute_grid_layout, compute_hidden_layout,
  compute_leaf_layout, compute_oof_layout, CacheTree, CoreStyle, DetailedGridInfo, DetailedLayoutInfo, Dimension,
  ExpandedDimension, ExpandedLengthPercentageAuto, LayoutBlockContainer, LayoutContainingBlock, LayoutFlexboxContainer,
  LayoutGridContainer, RequestedAxis, ResolveOrZero, RunMode, SizingMode,
};

use super::super::tree::RenderTree;
use super::cache::LayoutCache;
use crate::rendertree::tree::NodeMap;
use crate::rendertree::{
  replaced_size, BoundaryMode, ElementKind, EventInterest, Measurable, MeasureContext, PlatformContext,
};

// Whether two layouts of one node differ only in where its box sits among
// its siblings (location, order, margin): what the node's own paint is made
// at is equal - its size, its border and padding (the content box,
// LayoutData::content_box_of), its scrollbars and its scrollable overflow.
fn only_placed(old: &Layout, new: &Layout) -> bool {
  old.size == new.size
    && old.border == new.border
    && old.padding == new.padding
    && old.scrollbar_size == new.scrollbar_size
    && old.scrollable_overflow_rect == new.scrollable_overflow_rect
}

pub struct LayoutData {
  pub style: Style,
  pub computed: Layout,
  pub cache: LayoutCache,
  pub layout_children: Vec<NodeId>,
  // True only when JSX explicitly set `position="relative"`. Every kind starts
  // relative (base_style), so this flag is what distinguishes a deliberately
  // declared positioning context from the implicit default. It is the stop
  // point when resolving a node's container-relative bounding box.
  pub positioning_context: bool,
  // `computed` is a real placement: written by a performing layout pass, not
  // the zero box taffy's hidden pass writes under a `display: none`. False
  // until the first layout and while hidden. Stated by the pass that wrote
  // the box (set_unrounded_layout), so no consumer has to infer it from the
  // box's values or from the cache: the layout-box queries (geometry.rs) and
  // the layout slide's diff (tree/transitions.rs) key on it.
  pub laid_out: bool,
  // CSS `contain: size`: the node sizes as if it had no content. A measured
  // leaf's intrinsic size is zero (a texture's pixels, a text's lines add
  // nothing), a container's children add nothing to its box and lay out
  // inside whatever box the parent solved (LayoutContext::boxed_layout).
  // What breaks the flex automatic minimum for a fill leaf whose texture
  // follows its own box (okf/done/fill-leaf-intrinsic-size.md). Written by
  // Element::set_contain_size.
  pub contain_size: bool,
  // A grid's tracks and item areas from its last performing pass
  // (set_detailed_grid_info): the out-of-flow pass resolves the insets of an
  // absolute item with a grid placement against its grid area from here.
  // None for any other display (container_layout drops it).
  pub detailed: DetailedLayoutInfo<String>,
}

impl LayoutData {
  pub fn new(style: Style) -> Self {
    Self {
      style,
      computed: Layout::new(),
      cache: LayoutCache::new(),
      layout_children: vec![],
      positioning_context: false,
      laid_out: false,
      contain_size: false,
      detailed: DetailedLayoutInfo::None,
    }
  }

  // The one seam where taffy's computed layout converts into the euclid paint
  // vocabulary. Everything downstream of layout (hit testing, bounding boxes,
  // compositing) reads the box through these instead of `computed` directly.
  pub fn location(&self) -> crate::renderer::Point {
    crate::renderer::Point::new(self.computed.location.x, self.computed.location.y)
  }

  pub fn size(&self) -> crate::renderer::Size {
    crate::renderer::Size::new(self.computed.size.width, self.computed.size.height)
  }

  /// The solved box in the parent's frame: location and size as the pass
  /// wrote them, whatever a layout slide paints (`Element::painted_box`).
  pub fn solved_box(&self) -> crate::renderer::Rect {
    crate::renderer::Rect::new(self.location(), self.size())
  }

  // A border box of `size` inset by this layout's padding and border,
  // origin included: the box a kind's own content sizes and places against,
  // matching the inset place_atoms applies to a text's inline atoms
  // (okf/done/padding-box-divergence.md). Paint and hit both derive it from
  // here (through Element::content_box, which passes the painted size), so
  // they cannot disagree.
  pub fn content_box_of(&self, size: crate::renderer::Size) -> crate::renderer::Rect {
    let c = &self.computed;
    let left = c.padding.left + c.border.left;
    let top = c.padding.top + c.border.top;
    let right = c.padding.right + c.border.right;
    let bottom = c.padding.bottom + c.border.bottom;
    crate::renderer::Rect::new(
      crate::renderer::Point::new(left, top),
      crate::renderer::Size::new(size.width - left - right, size.height - top - bottom),
    )
  }
}

pub struct LayoutContext<'a> {
  pub render_tree: &'a mut RenderTree,
  pub platform: &'a PlatformContext,
  pub alloy: &'a crate::Context,
  // Nesting depth of hidden passes in flight (`hidden_layout`): while it is
  // above zero every box written is the hidden pass's zero box, which
  // set_unrounded_layout records as not laid out.
  pub hidden_depth: u32,
  // An animated sub-layout is in flight (`animated_layouts`): the boxes
  // written are a resizing ancestor's animation, not a reflow, so
  // set_unrounded_layout starts no slide from them and drops any slide of
  // the nodes it places.
  pub animated: bool,
  // The nodes whose retained paint this pass has cleared (the `visited`
  // set of `invalidate_paint_batched`), each with whether its walk stopped
  // at a frozen node: a box write clears up to the first ancestor an
  // earlier write already cleared, so a resize that moves nearly every node
  // costs one walk per node, not one per node per depth.
  pub paint_cleared: NodeMap<bool>,
  // Whether the pass reads and fills the nodes' layout caches. Off only for
  // the uncached reference layout the layout fuzzer compares against
  // (composite::layout_phase_uncached): a cache's contract is to answer
  // what the layout without it computes.
  #[cfg(test)]
  pub cached: bool,
}

impl<'a> LayoutContext<'a> {
  // Padding and border of a node's style, a percentage resolved against
  // `basis` as taffy resolves them: the width of the containing block, the
  // `parent_size.width` of the node's own layout input (None: a percentage
  // counts as 0). The layout box's inset (`Layout::padding`/`border`) that
  // composite reads to derive the content box, so a measure inset by it
  // wraps at the width paint draws at.
  fn insets(&self, node_id: NodeId, basis: Option<f32>) -> (taffy::Rect<f32>, taffy::Rect<f32>) {
    let style = &self.render_tree.node(u64::from(node_id)).layout_data().style;
    let calc = |val, basis| self.resolve_calc_value(val, basis);
    (style.padding().resolve_or_zero(basis, calc), style.border().resolve_or_zero(basis, calc))
  }

  // `inputs` with each known dimension at least the node's padding, border
  // and scrollbar gutter in that axis: a box is never smaller than those, as
  // a browser floors its content box at zero. taffy's container algorithms
  // start from the known size minus them, unfloored (flexbox.rs:740 in
  // 0.17.0; block's percentage height basis, block.rs:1259; grid), so a
  // container whose padding exceeds its known size would resolve its
  // children's percentage padding, margin, inset, gap and size, and hand
  // them their percentage basis, against a negative content box (and trip
  // taffy's assertion that a box's overflow holds the origin, a panic in a
  // debug build). The box grows to them too where taffy kept the known size:
  // a 41 wide flex item with 64 of padding under a block parent was 41 wide
  // and is 64, as in a browser (under flex and grid parents it was 64).
  fn at_least_insets(&self, node_id: NodeId, inputs: LayoutInput) -> LayoutInput {
    let (padding, border) = self.insets(node_id, inputs.parent_size.width);
    let style = &self.render_tree.node(u64::from(node_id)).layout_data().style;
    let gutter = |scrolls: bool| if scrolls { style.scrollbar_width } else { 0.0 };
    let least = Size {
      width: padding.horizontal_axis_sum()
        + border.horizontal_axis_sum()
        + gutter(style.overflow.y == taffy::Overflow::Scroll),
      height: padding.vertical_axis_sum()
        + border.vertical_axis_sum()
        + gutter(style.overflow.x == taffy::Overflow::Scroll),
    };
    let known = inputs.known_dimensions;
    LayoutInput {
      known_dimensions: Size {
        width: known.width.map(|w| w.max(least.width)),
        height: known.height.map(|h| h.max(least.height)),
      },
      ..inputs
    }
  }

  fn margin(&self, node_id: NodeId) -> taffy::Rect<f32> {
    let style = &self.render_tree.node(u64::from(node_id)).layout_data().style;
    style.margin().resolve_or_zero(None, |val, basis| self.resolve_calc_value(val, basis))
  }

  // Lay out one inline atom of `text` as an independent shrink-to-fit root
  // (like an inline block: max-content in both axes, its own style size and
  // padding honored) and hand its margin box to the text's run: margins are
  // how an atom keeps its distance from the words around it.
  fn measure_atom(&mut self, text: u64, atom: NodeId) {
    let output = self.compute_child_layout(
      atom,
      LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Both,
        known_dimensions: Size::NONE,
        known_dimensions_are_definite: Size { width: false, height: false },
        parent_size: Size::NONE,
        available_space: Size::MAX_CONTENT,
        vertical_margins_are_collapsible: Line::FALSE,
      },
    );
    let margin = self.margin(atom);
    let size = crate::renderer::Size::new(
      output.size.width + margin.horizontal_axis_sum(),
      output.size.height + margin.vertical_axis_sum(),
    );
    if let crate::rendertree::ElementKind::Text(t) = &mut self.render_tree.node_mut(text).kind {
      t.set_atom_size(u64::from(atom), size);
    }
    // Position comes after the text's own layout (place_atoms); the box is
    // final now. The atom is its own root: no containing block, as its
    // layout input above says.
    let (padding, border) = self.insets(atom, None);
    let mut layout = self.render_tree.node(u64::from(atom)).layout_data().computed;
    layout.size = output.size;
    layout.scrollable_overflow_rect = output.scrollable_overflow_rect;
    layout.padding = padding;
    layout.border = border;
    layout.margin = margin;
    self.set_unrounded_layout(atom, &layout);
  }

  // Write each atom's location from the text's line layout at its final
  // (content) width, relative to the text's box; `basis` is the text's
  // containing block width (see insets).
  fn place_atoms(&mut self, text: u64, size: Size<f32>, basis: Option<f32>) {
    let (padding, border) = self.insets(NodeId::from(text), basis);
    let inset = padding + border;
    let width = size.width - inset.horizontal_axis_sum();
    let positions = match &self.render_tree.node(text).kind {
      crate::rendertree::ElementKind::Text(t) => t.atom_positions(self.platform, width),
      _ => return,
    };
    for (atom, point) in positions {
      // `point` is the margin box's top-left; the layout box sits inside it.
      let mut layout = self.render_tree.node(atom).layout_data().computed;
      layout.location =
        taffy::Point { x: inset.left + layout.margin.left + point.x, y: inset.top + layout.margin.top + point.y };
      self.set_unrounded_layout(NodeId::from(atom), &layout);
    }
  }
}

impl<'a> TraversePartialTree for LayoutContext<'a> {
  type ChildIter<'b>
    = std::iter::Cloned<std::slice::Iter<'b, NodeId>>
  where
    Self: 'b;

  fn child_ids(&self, parent: NodeId) -> Self::ChildIter<'_> {
    self.render_tree.node(u64::from(parent)).layout_data().layout_children.iter().cloned()
  }

  fn child_count(&self, parent: NodeId) -> usize {
    self.render_tree.node(u64::from(parent)).layout_data().layout_children.len()
  }

  fn get_child_id(&self, parent: NodeId, index: usize) -> NodeId {
    self.render_tree.node(u64::from(parent)).layout_data().layout_children[index]
  }
}

// Whether a height style resolves without the parent's height: `auto` or
// a length. A percentage, a calc or a sizing keyword may read it.
fn height_free(d: Dimension) -> bool {
  matches!(d.expand(), ExpandedDimension::Auto | ExpandedDimension::Length(_))
}

// The same for a minimum or a maximum.
fn bound_free(d: LengthPercentageAuto) -> bool {
  matches!(d.expand(), ExpandedLengthPercentageAuto::Auto | ExpandedLengthPercentageAuto::Length(_))
}

// Whether a node's layout may depend on its parent's height. taffy's
// algorithms (leaf, flexbox, block, grid) read the parent's size only to
// resolve the node's own padding and border (against the width) and its own
// size, minimum and maximum, so a node whose three height styles are each
// `auto` or a length gives the same layout under any parent height.
fn reads_parent_height(style: &Style) -> bool {
  !(height_free(style.size.height) && bound_free(style.min_size.height) && bound_free(style.max_size.height))
}

impl<'a> CacheTree for LayoutContext<'a> {
  fn cache_get(&self, node_id: NodeId, input: &LayoutInput) -> Option<taffy::LayoutOutput> {
    #[cfg(test)]
    if !self.cached {
      return None;
    }
    let out = self.render_tree.node(u64::from(node_id)).layout_data().cache.get(input);
    crate::rendertree::counters::note_cache_get(out.is_some());
    out
  }

  fn cache_store(&mut self, node_id: NodeId, input: &LayoutInput, layout_output: taffy::LayoutOutput) {
    #[cfg(test)]
    if !self.cached {
      return;
    }
    let data = self.render_tree.node_mut(u64::from(node_id)).layout_data_mut();
    let reads = reads_parent_height(&data.style);
    data.cache.store(input, reads, layout_output)
  }

  fn cache_clear(&mut self, node_id: NodeId) {
    self.render_tree.node_mut(u64::from(node_id)).layout_data_mut().cache.clear();
  }
}

impl<'a> LayoutContext<'a> {
  // taffy's hidden pass over `node_id` and its subtree, bracketed so every
  // box it writes is recorded as not laid out.
  fn hidden_layout(&mut self, node_id: NodeId) -> taffy::LayoutOutput {
    self.hidden_depth += 1;
    let output = compute_hidden_layout(self, node_id);
    self.hidden_depth -= 1;
    output
  }

  // taffy's container algorithm for a display, then the out-of-flow pass:
  // the algorithm leaves the absolute children out of the flow, and the pass
  // places them against the box it solved. Only a performing pass places
  // them, as in taffy's own tree, so a measure never writes a box that a
  // cached final pass would not rewrite.
  fn container_layout(&mut self, node_id: NodeId, display: Display, inputs: LayoutInput) -> taffy::LayoutOutput {
    let inputs = self.at_least_insets(node_id, inputs);
    let mut output = match display {
      Display::Flex => compute_flexbox_layout(self, node_id, inputs),
      Display::Block | Display::FlowRoot => compute_block_layout(self, node_id, inputs, None),
      Display::Grid => compute_grid_layout(self, node_id, inputs),
      Display::None => self.hidden_layout(node_id),
    };
    if inputs.run_mode == RunMode::PerformLayout {
      // The pass reads grid areas from whatever the node last stored; a node
      // that stopped being a grid has none to inset from.
      if display != Display::Grid {
        self.render_tree.node_mut(u64::from(node_id)).layout_data_mut().detailed = DetailedLayoutInfo::None;
      }
      compute_oof_layout(self, node_id, &mut output);
    }
    output
  }

  // A layout boundary: a container that lays out on both sides of its box.
  //
  // Outside, it is a replaced element with `intrinsic` as its intrinsic size
  // (the texture's <img> rules), except that it compresses: a min-content
  // query gets zero, so a `flex={1}` boundary fits a parent smaller than its
  // intrinsic size instead of overflowing it the way a texture would.
  //
  // Inside, the children are their own root in the box `inner` names,
  // whatever the outside settled on. The node's own size styles belong to
  // the outer box, so the inner pass runs in ContentSize mode, where only
  // the known dimensions count; its output is not what the parent sees, the
  // children's placements are the point. An inner box that does not change
  // re-solves nothing below the node: the children's caches answer.
  fn boxed_layout(
    &mut self,
    node_id: NodeId,
    inputs: LayoutInput,
    intrinsic: crate::renderer::Size,
    inner: impl FnOnce(Size<f32>) -> Size<f32>,
    display: Display,
  ) -> taffy::LayoutOutput {
    let style = &self.render_tree.node(u64::from(node_id)).layout_data().style;
    let output = compute_leaf_layout(
      inputs,
      style,
      |_, _| 0.0,
      |known, available| {
        let min_content = |a: AvailableSpace| matches!(a, AvailableSpace::MinContent);
        if min_content(available.width) || min_content(available.height) {
          return Size::ZERO;
        }
        let size = replaced_size(known, intrinsic);
        Size { width: size.width, height: size.height }
      },
    );
    if inputs.run_mode == RunMode::PerformLayout {
      let inner = inner(output.size);
      let known = Size { width: Some(inner.width), height: Some(inner.height) };
      let inputs = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::ContentSize,
        axis: RequestedAxis::Both,
        known_dimensions: known,
        known_dimensions_are_definite: Size { width: true, height: true },
        parent_size: known,
        available_space: Size {
          width: AvailableSpace::Definite(inner.width),
          height: AvailableSpace::Definite(inner.height),
        },
        vertical_margins_are_collapsible: Line::FALSE,
      };
      self.container_layout(node_id, display, inputs);
    }
    output
  }

  // A design-size view lays out on both sides of its fit
  // (okf/done/viewbox-layout-space.md): outside a replaced element with the
  // design size as intrinsic size (zero under size containment, like any
  // contained node), inside the children at the design size, which the space
  // paint, hit testing, culling and bounding boxes already hand them and the
  // fit maps onto the box. The inner input is constant, so a resize
  // re-solves nothing below the view.
  fn design_size_layout(
    &mut self,
    node_id: NodeId,
    inputs: LayoutInput,
    design: crate::renderer::Size,
    display: Display,
  ) -> taffy::LayoutOutput {
    let contained = self.render_tree.node(u64::from(node_id)).layout_data().contain_size;
    let intrinsic = if contained { crate::renderer::Size::zero() } else { design };
    self.boxed_layout(node_id, inputs, intrinsic, |_| Size { width: design.width, height: design.height }, display)
  }

  // A contained container (LayoutData::contain_size): outside a replaced
  // element of zero intrinsic size, so its children never reach its parent;
  // inside the children in the box the parent solved, as any container lays
  // them out.
  fn contained_layout(&mut self, node_id: NodeId, inputs: LayoutInput, display: Display) -> taffy::LayoutOutput {
    self.boxed_layout(node_id, inputs, crate::renderer::Size::zero(), |solved| solved, display)
  }
}

impl<'a> LayoutPartialTree for LayoutContext<'a> {
  type CustomIdent = String;
  type CoreContainerStyle<'b>
    = &'b Style
  where
    Self: 'b;

  fn get_core_container_style(&self, node_id: NodeId) -> Self::CoreContainerStyle<'_> {
    &self.render_tree.node(u64::from(node_id)).layout_data().style
  }

  fn set_unrounded_layout(&mut self, node_id: NodeId, layout: &Layout) {
    let id = u64::from(node_id);
    let laid_out = self.hidden_depth == 0;
    let animated = self.animated;
    let element = self.render_tree.node_mut(id);
    let slides = element.transitions.as_ref().is_some_and(|t| t.layout.is_some());
    let observed = element.interaction.as_ref().is_some_and(|i| i.listens.has(EventInterest::RESIZE));
    let parent = element.parent;
    // The node's own retained paint is stated relative to its own origin, so
    // a move leaves it valid: a View boundary's origin is on a whole device
    // pixel wherever it lands (composite::snapped_own) and a snapshot is a
    // raster of its own. Not a Recording boundary of another kind: it
    // records its box offset (composite::record_node), the fraction of a
    // device pixel where it sits.
    let origin_relative =
      element.repaint_boundary != BoundaryMode::Recording || matches!(element.kind, ElementKind::View(_));
    let frozen = element.frozen();
    let data = element.layout_data_mut();
    // A changed layout moves or resizes painted content without any element
    // mutation (e.g. a sibling grew); retained boundary recordings above this
    // node are stale, and the node's own where its box changed.
    if data.computed != *layout {
      // The layout slide (tree/transitions.rs start_layout_slides) needs
      // the box a declaring node had before this write, and this is the
      // one seam a solved box changes at. A box that was never a placement
      // (before the first layout, or hidden) is no previous box. Under an
      // animated sub-layout the write is a resizing ancestor's animation
      // carrying the node (one motion, as a SwiftUI transaction), never a
      // reflow of its own.
      let moved =
        slides && !animated && (data.computed.location != layout.location || data.computed.size != layout.size);
      let old = data.laid_out.then(|| data.solved_box());
      let placed_only = only_placed(&data.computed, layout);
      let was = data.computed;
      data.computed = *layout;
      // A node that only moved keeps its own cache (a card pushed down by
      // an insert above it, by a sibling that grew): the clear starts at
      // the parent, whose paint holds the old place. Its envelope (cull.rs) is
      // stated in its own slot frame, the parent's walk translating it to
      // the place, so it stays valid too.
      //
      // A frozen node (Element::frozen) holds a picture its quad draws at
      // this frame's box, so a change of its box's size or place is the one
      // clear that passes it, from the parent: the ancestors hold the old
      // quad. A size change stretches the quad over a picture of the old
      // box: its snapshot is marked stale and its envelope goes. Any other
      // change of its layout (its padding, its border, its content's
      // overflow) is inside the picture, which the write that made it
      // already marked stale (it stopped there): no clear, nothing seen.
      let (start, seen) = if frozen {
        let resized = was.size != layout.size;
        if resized {
          let element = self.render_tree.node(id);
          element.mark_snapshot_stale();
          element.envelope.clear();
        }
        let quad_moved = resized || was.location != layout.location;
        (parent.filter(|_| quad_moved), quad_moved)
      } else {
        match parent {
          Some(parent) if placed_only && origin_relative => (Some(parent), true),
          _ => (Some(id), true),
        }
      };
      let stopped =
        start.is_some_and(|start| self.render_tree.invalidate_paint_batched(start, &mut self.paint_cleared));
      // Partial repaint: this is the one place a node moved by someone
      // else's relayout (a sibling grew) becomes visible, so its old and
      // new extents join the frame damage. Not under a frozen node, whose
      // held picture the box does not change (the clear stopped there).
      if seen && !stopped {
        self.render_tree.note_damage(id);
      }
      if moved {
        self.render_tree.note_reflow(id, old);
      }
    }
    if animated && slides {
      self.render_tree.drop_slide(id);
    }
    self.render_tree.node_mut(id).layout_data_mut().laid_out = laid_out;
    // Compared with what was last reported once the pass is over: an
    // animated sub-layout may write the box again.
    if observed && laid_out {
      self.render_tree.note_relaid(id);
    }
  }

  fn compute_child_layout(&mut self, node_id: NodeId, inputs: LayoutInput) -> taffy::LayoutOutput {
    // An ancestor is display none: the hidden pass zeroes this node and
    // recurses into its children whatever its own display says. Ahead of the
    // leaf branch as well, since compute_leaf_layout has no hidden arm.
    if inputs.run_mode == RunMode::PerformHiddenLayout {
      return self.hidden_layout(node_id);
    }
    compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| tree.perform(node_id, inputs))
  }
}

impl<'a> LayoutContext<'a> {
  // The layout of one node for `inputs`, uncached: the kind's measure for a
  // leaf, the container algorithm for a display. compute_child_layout wraps
  // it in the node's cache; animated_layouts calls it straight, since a
  // cached answer would skip placing the children.
  fn perform(&mut self, node_id: NodeId, inputs: LayoutInput) -> taffy::LayoutOutput {
    let tree = self;
    {
      let id = u64::from(node_id);
      // A Text's computed_text and runs are kept current eagerly by
      // RenderTree::sync_text on every span or structural change, so the
      // layout pass reads them as-is.
      let element = tree.render_tree.node(id);
      if element.kind.is_measured_leaf() {
        // A text's laid-out children are its inline atoms: each is measured
        // as its own shrink-to-fit root and its box handed to the text before
        // the text measures itself.
        let atoms = match element.kind {
          crate::rendertree::ElementKind::Text(_) => element.layout_data().layout_children.clone(),
          _ => Vec::new(),
        };
        for &atom in &atoms {
          tree.measure_atom(id, atom);
        }
        let platform = tree.platform;
        let alloy = tree.alloy;
        let (padding, border) = tree.insets(node_id, inputs.parent_size.width);
        let inset = padding + border;
        let layout = tree.render_tree.node(id).layout_data();
        let style = &layout.style;
        let contained = layout.contain_size;
        let kind = &tree.render_tree.node(id).kind;
        let output = compute_leaf_layout(
          inputs,
          style,
          |_, _| 0.0,
          |known, available| {
            // taffy's known dimensions are border-box; measure sees the
            // content box, matching the content-box available space
            // compute_leaf_layout itself passes, so a padded text wraps at
            // the width it will paint at
            // (okf/done/padding-box-divergence.md).
            // A content box is never negative: a leaf whose padding and
            // border exceed its box measures in zero space, both in the
            // known size and in the space compute_leaf_layout hands over
            // (its size minus the inset), so no kind answers a negative
            // size (taffy asserts the leaf's overflow holds the origin).
            let known = taffy::Size {
              width: known.width.map(|w| (w - inset.horizontal_axis_sum()).max(0.0)),
              height: known.height.map(|h| (h - inset.vertical_axis_sum()).max(0.0)),
            };
            let available = available.map(|space| space.map_definite_value(|v| v.max(0.0)));
            // Size containment: the leaf measures as if empty, so nothing
            // of its content reaches the parent and the kind's own measure
            // is not consulted (a text still lays its lines out at paint).
            let size = if contained {
              replaced_size(known, crate::renderer::Size::zero())
            } else {
              kind.measure(&MeasureContext { platform, alloy, known, available })
            };
            Size { width: size.width, height: size.height }
          },
        );
        if inputs.run_mode == RunMode::PerformLayout {
          if let ElementKind::Text(t) = &tree.render_tree.node(id).kind {
            t.note_box_width(platform, output.size.width - inset.horizontal_axis_sum());
          }
          if !atoms.is_empty() {
            tree.place_atoms(id, output.size, inputs.parent_size.width);
          }
        }
        output
      } else {
        let display = element.layout_data().style.display;
        // A design-size view and a contained container are layout boundaries
        // (design_size_layout, contained_layout); a hidden one is hidden first.
        let contained = element.layout_data().contain_size && display != Display::None;
        let design = match &element.kind {
          ElementKind::View(v) if display != Display::None => v.design_space(),
          _ => None,
        };
        match design {
          Some(design) => tree.design_size_layout(node_id, inputs, design, display),
          None if contained => tree.contained_layout(node_id, inputs, display),
          None => tree.container_layout(node_id, display, inputs),
        }
      }
    }
  }

  /// Layout slides that change size (okf/done/transition-layout-size.md):
  /// the children of every node whose painted box is in flight are laid
  /// out against the painted box, so a card growing to fit a second line
  /// re-wraps its text and re-flows its rows on every frame of the motion,
  /// as under SwiftUI, Compose or a CSS width transition - never clipped or
  /// scaled from their final layout. The parent keeps placing the node at
  /// its solved box (the pass above wrote it; nothing here returns a size
  /// to it). One subtree layout per resizing node per frame, on the node's
  /// own children caches; the node's own cache is bypassed, since a hit
  /// there would place nothing. Runs after the pass and the slide diff, so
  /// a reflow that re-solved the children is overwritten at once, and
  /// re-runs while the node is in flight (`RenderTree::resizing`, which
  /// remembers the size each run used so the frame's second layout_phase
  /// skips an unchanged box); the last run, at the solved size, lands the
  /// children exactly on their solved boxes. Boxes written here are the
  /// animation, not a reflow: they start no slide and drop the slides of
  /// the nodes they place.
  pub(crate) fn animated_layouts(&mut self) {
    let resizing = self.render_tree.take_resizing();
    if resizing.is_empty() {
      return;
    }
    self.animated = true;
    for (id, last) in resizing {
      let Some(el) = self.render_tree.try_node(id) else { continue };
      let Some(layout) = el.layout.as_ref() else { continue };
      if !layout.laid_out || el.is_hidden() {
        continue;
      }
      let solved = layout.size();
      let painted = el.painted_size().unwrap_or(solved);
      let display = layout.style.display;
      let known = Size { width: Some(painted.width), height: Some(painted.height) };
      // Only the known dimensions count (ContentSize mode): the node's own
      // size styles belong to the box its parent solved, not to the one its
      // children see mid-motion.
      let inputs = LayoutInput {
        run_mode: RunMode::PerformLayout,
        sizing_mode: SizingMode::ContentSize,
        axis: RequestedAxis::Both,
        known_dimensions: known,
        known_dimensions_are_definite: Size { width: true, height: true },
        parent_size: known,
        available_space: Size {
          width: AvailableSpace::Definite(painted.width),
          height: AvailableSpace::Definite(painted.height),
        },
        vertical_margins_are_collapsible: Line::FALSE,
      };
      if display == Display::None {
        continue;
      }
      if last != Some(painted) {
        self.perform(NodeId::from(id), inputs);
      }
      if painted != solved {
        self.render_tree.keep_resizing(id, painted);
      }
    }
    self.animated = false;
  }
}

impl<'a> LayoutContainingBlock for LayoutContext<'a> {
  type OofItemStyle<'b>
    = &'b Style
  where
    Self: 'b;

  fn get_oof_item_style(&self, node_id: NodeId) -> Self::OofItemStyle<'_> {
    &self.render_tree.node(u64::from(node_id)).layout_data().style
  }

  // No hoisted lists are kept. Every node starts relative (base_style), so an
  // absolute box's containing block is its parent: the out-of-flow pass
  // writes its box in the parent's frame, and paint, hit testing and culling
  // reach it through the element tree like any child. Only taffy's
  // round_layout reads the lists back, and alloy snaps its own boxes.
  fn clear_hoisted_children(&mut self, _node_id: NodeId) {}

  fn add_hoisted_children(&mut self, _node_id: NodeId, _hoisted: &[NodeId]) {}

  fn get_detailed_layout_info(&self, node_id: NodeId) -> &DetailedLayoutInfo<String> {
    &self.render_tree.node(u64::from(node_id)).layout_data().detailed
  }
}

impl<'a> LayoutFlexboxContainer for LayoutContext<'a> {
  type FlexboxContainerStyle<'b>
    = &'b Style
  where
    Self: 'b;
  type FlexboxItemStyle<'b>
    = &'b Style
  where
    Self: 'b;

  fn get_flexbox_container_style(&self, node_id: NodeId) -> Self::FlexboxContainerStyle<'_> {
    &self.render_tree.node(u64::from(node_id)).layout_data().style
  }

  fn get_flexbox_child_style(&self, child_node_id: NodeId) -> Self::FlexboxItemStyle<'_> {
    &self.render_tree.node(u64::from(child_node_id)).layout_data().style
  }
}

impl<'a> LayoutBlockContainer for LayoutContext<'a> {
  type BlockContainerStyle<'b>
    = &'b Style
  where
    Self: 'b;
  type BlockItemStyle<'b>
    = &'b Style
  where
    Self: 'b;

  fn get_block_container_style(&self, node_id: NodeId) -> Self::BlockContainerStyle<'_> {
    &self.render_tree.node(u64::from(node_id)).layout_data().style
  }

  fn get_block_child_style(&self, child_node_id: NodeId) -> Self::BlockItemStyle<'_> {
    &self.render_tree.node(u64::from(child_node_id)).layout_data().style
  }
}

impl<'a> LayoutGridContainer for LayoutContext<'a> {
  type GridContainerStyle<'b>
    = &'b Style
  where
    Self: 'b;
  type GridItemStyle<'b>
    = &'b Style
  where
    Self: 'b;

  fn get_grid_container_style(&self, node_id: NodeId) -> Self::GridContainerStyle<'_> {
    &self.render_tree.node(u64::from(node_id)).layout_data().style
  }

  fn get_grid_child_style(&self, child_node_id: NodeId) -> Self::GridItemStyle<'_> {
    &self.render_tree.node(u64::from(child_node_id)).layout_data().style
  }

  fn set_detailed_grid_info(&mut self, node_id: NodeId, detailed_grid_info: DetailedGridInfo<String>) {
    self.render_tree.node_mut(u64::from(node_id)).layout_data_mut().detailed =
      DetailedLayoutInfo::Grid(Box::new(detailed_grid_info));
  }
}
