---
title: taffy measure cache answers a measurement made under another parent height
description: Cache::get matches a size-only entry on the parent's width alone, so a node whose height, min-height or max-height is a percentage keeps a measurement made under the old parent height when only that height changes; an incremental layout then differs from a fresh one. Also flexbox's unfloored inner size, which gives a child a negative percentage basis.
project: taffy (github.com/DioxusLabs/taffy)
versions: taffy 0.17.0 (the tree's pin, the newest release; src/tree/cache.rs:286) and 0.15.1 (line 268) both have it; unchanged on main at 1a67557f and in 0.16.1 per the upstream issue (checked 2026-12-21, the fix is not merged)
status: filed
link: https://github.com/DioxusLabs/taffy/issues/1499
created: 2026-12-21
---

# taffy: the measure cache answers a measurement made under another parent height

Found 2026-12-21 through the seeded layout fuzzer
(okf/done/layout-incremental-divergence.md). Filed upstream by someone
else on 2026-12-16 as issue 1499, with a fix offered as pull request 1523
(open on 2026-12-21). Nothing of ours is filed; the issue says what we
found.

## The fault

`src/tree/cache.rs`, `Cache::get`, the `RunMode::ComputeSize` arm:

    if entry.key.kd_available_space == key.kd_available_space
        && entry.key.known_dimensions_are_definite == key.known_dimensions_are_definite
        && (entry.key.x_axis_parent_size() == key.x_axis_parent_size())
        && entry.key.size_is_valid_for(&key)

`CacheKey` holds both axes of `parent_size`; a measure hit compares the x
axis only. Every algorithm (leaf, flexbox, block, grid) resolves the
node's own `size`, `min_size` and `max_size` against `parent_size`, so a
node with a percentage (or calc) `height`, `min-height` or `max-height`
measures differently under another parent height. The first entry that
matches without the height answers.

Two things follow.

- Across passes: a write dirties the written node and its ancestors only.
  A child or a sibling's subtree keeps its entries, and they were made
  under the old parent height. Its container asks again with the new
  height and gets the old size. The final-layout entry compares the whole
  key, so the stale size becomes the box.
- Inside one pass: a container that is measured with no height and then
  laid out with one asks its child under both. Which answer the child
  gives depends on which entry was stored first.

The pull request that added `parent_size` to the key (911, "More correct
caching logic") says so: "Only key cache on x-axis parent size (for
measure) ... This is not fully correct, but it stills enables a
significant correctness improvement over the previous implementation
without causing unacceptable performance regressions."

## Smallest case here

Seed 26150 of the fuzzer, reduced. A 400 x 300 row holds a column with no
size of its own. The column holds a box with `min-height: 80%` and an
aspect ratio of 1.5, and an empty box. Write `height: 45` on the empty
box.

- The write clears the empty box, the column and the root. The percentage
  box keeps its entries.
- The column now asks the percentage box for its size with
  `known_dimensions (None, 0)` and `parent_size (None, 45)`. Before the
  write it asked the same with a parent height of 0 (inferred: it is the
  only entry of that shape) and stored 0 x 0. That entry answers. A fresh
  tree computes 54 x 0 for the same input: 80% of 45 is 36, times the
  aspect ratio.
- Incremental: the column is 0 x 45 and the box 0 x 36. Fresh: the column
  is 54 x 81 and the box 54 x 64.8 (taffy 0.15.1; 0.17.0 gives the box
  97.2 x 36 and the same column, and the incremental layout is stale the
  same way).

The thirteen seeds found in 30 000 all reduce to this shape: a percentage
`min-height` or `max-height` (in flow, or on an absolute box) on a node
that the write does not dirty, under a container whose height the write
changes.

## Upstream fix

Pull request 1523 compares the whole parent size in the `ComputeSize` arm.
The issue names the cost (a node is measured again when only the parent's
height changed, whether it reads it or not) and the remedy: clear the axes
of `parent_size` a node cannot read before the lookup.

## A second fault: flexbox does not floor its inner size

Found by the same fuzzer after the tree moved to taffy 0.17.0. Not filed:
whether to report it is the maintainer's call.

- `src/compute/flexbox.rs:740` (0.17.0; line 697 in 0.15.1):
  `node_inner_size = node_outer_size.maybe_sub(content_box_inset.sum_axes())`,
  with no floor at zero. Block layout floors its inner width
  (`block.rs:1251`, `.max(0.0)`); flexbox does not, and later in the pass
  flexbox floors the main size it solves (`flexbox.rs:1794`), not this
  first one.
- A flex container whose padding and border exceed its width resolves
  its children's percentages against the negative inner width: padding
  and border (`flexbox.rs:851`), margin (`:889`), relative inset
  (`:880`), size, minimum and maximum (`:862-875`), and its own gap
  (`:745`).
- 0.17.0 added a `debug_assert!` that a box's scrollable overflow holds
  the origin (`tree/layout.rs:32`, `ScrollableOverflow::new`); a negative
  padding trips it.

Reduced, checked against plain taffy 0.17.0 (no alloy code): a 400 x 300
root holding a flex item `width: 41px; padding: 8%` (32 px a side, 64 in
all), holding a leaf `width: 50%; padding: 8%`.

- Under a BLOCK root: a debug build panics on that assertion; a release
  build gives the item width 41 and the leaf a padding of -2 (8% of
  41 - 64 = -23, rounded).
- Under a COLUMN flex root: a debug build panics; the release result
  matches Chrome.
- Under a ROW flex root or a GRID root: no panic; the leaf is 0 wide with
  padding 0.
- Chrome 159, the block-root case (`box-sizing: border-box`): the item is
  64 x 64 with padding 32, the leaf 0 x 0 with padding 0. A browser
  floors the content box at zero.
- The item keeping its 41 px width under a block root (Chrome: 64) may be
  a separate matter of how block layout sizes a child whose padding
  exceeds its width; not looked into. Ours gave 41 too, and gives 64
  with the workaround below, which hands the item a known width and
  height of at least its padding (the height grows the same way).

Workaround here: `LayoutContext::at_least_insets`
(alloy/src/rendertree/layout/context.rs), called by `container_layout`
before the flex, block or grid algorithm runs, raises each known
dimension of the container to at least its padding, border and
scrollbar gutter in that axis. The content box taffy then starts from is
never negative, which covers the children's padding, margin, inset, size
and basis and the container's gap in one place (and block's percentage
height basis, `block.rs:1259`, which is unfloored too). It comes out when
a release floors the flex container's inner size.

## Local impact and workaround

`LayoutCache` (alloy/src/rendertree/layout/cache.rs) behind our
`CacheTree` impl (`LayoutContext::cache_get` and `cache_store`): a node
that reads its parent's height (`reads_parent_height`: its `height`,
`min-height` or `max-height` is neither `auto` nor a length) keeps its
measure entries in one `taffy::tree::Cache` per parent height, at most
`MEASURE_PARENT_HEIGHTS` (4) of them, the least recently used out first
(a recency stamp per entry, since `Cache::get` takes `&self`). Its final
layout stays one entry in the node's base `Cache`, keyed with the whole
parent size. A node that does not read the height keeps everything in
the base `Cache`, and its final entry is keyed without the parent's
height (`without_parent_height`). Whether the node reads the height is
evaluated when an entry is stored and kept with the entries (a style
write clears them), so a lookup costs what taffy's own does. That is the
upstream fix plus the remedy the issue names, made from taffy's own
cache. The seeded fuzzer (alloy/src/tests/layout_fuzz.rs) compares an
incremental layout with the uncached one and holds the found cases.

On `resolved` (a release with the whole parent size in the measure
comparison, in our tree): `LayoutCache` and its tests come out,
`LayoutData.cache` is `taffy::tree::Cache` again, and a node that does
not read the parent's height is keyed without it in both run modes.
The fuzz test stays.
