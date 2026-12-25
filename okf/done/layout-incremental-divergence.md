---
title: One style write can leave a layout that differs from a fresh layout
description: In about 13 of 30 000 random trees, one style write (mostly a height or a min or max height near percentages) followed by an incremental layout leaves a box that differs from a fresh layout of the same tree; find the stale input and make an incremental layout always equal a fresh one.
created: 2026-12-21
completed: 2026-12-21
---

# One style write can leave a layout that differs from a fresh layout

## Symptom

A seeded fuzzer builds a random tree, lays it out, then makes six style
writes one at a time and lays it out again after each. After each layout
it builds the same tree from scratch, lays that out, and compares every
node's solved box. In about 13 of 30 000 trees, a write leaves at least one
box that differs from the fresh layout.

- The trees are biased toward block layout. They use percent, length and
  `auto` heights, min and max heights, aspect ratio, percent padding and
  gap, absolute boxes with insets, grid and text leaves.
- The writes that diverge are mostly a height, or a min or max height,
  near percentage sizes.
- The seeds that diverge: 1126, 5703, 10986, 11515, 20891, 22071, 22145,
  23046, 24219, 24381, 26150, 28122, 29494, with the fuzzer's generator.
  A different generator gives different seeds; the rate is what to compare.
- The same seeds diverge with the text-append change's layout cache keying
  ([text-append-relayout](text-append-relayout.md), part C) and without it.
  So that change does not cause it. The cause is under Root cause.

An app sees a box at the wrong size or place after a state change, until
something else forces that subtree to lay out again.

## Root cause (found 2026-12-21)

One cause for all thirteen seeds, and it is in taffy (0.15.1, and still
in 0.17.0, the tree's pin since this item), not in our damage path:
`Cache::get` answers a size-only (measure) lookup from an entry made
under another parent height.

- `taffy-0.17.0/src/tree/cache.rs:286` (0.15.1: line 268): the
  `RunMode::ComputeSize` arm compares
  `entry.key.x_axis_parent_size() == key.x_axis_parent_size()`. The key
  holds both axes of `parent_size`; the height is masked out.
- Every taffy algorithm resolves the node's own `size`, `min_size` and
  `max_size` against `parent_size` (0.17.0: `leaf.rs:47-54`,
  `flexbox.rs:274-287`, `block.rs:448-459` and `565-577`,
  `grid/mod.rs:122-133`). So a node whose `height`, `min-height` or
  `max-height` is a percentage (or a calc, or a sizing keyword) measures
  differently under another parent height. Nothing else in those files
  reads `parent_size.height`: flexbox's constants read the width only,
  and block's percentage basis for its children comes from the known
  size and the node's own resolved `height` and `min-height`. Audited on
  0.15.1 and again on 0.17.0.
- A write clears the caches of the written node and its ancestors
  (`alloy/src/rendertree/tree/mod.rs`, `invalidate_cache`). That is
  right: nothing in a sibling or a child changed. But the container then
  asks that sibling or child again under a new parent height, and the old
  entry answers. Our `CacheTree` impl handed taffy's answer on
  (`alloy/src/rendertree/layout/context.rs`, `cache_get`).
- The final-layout entry compares the whole key, so it misses and the
  node is laid out from the stale measurement: the stale size becomes the
  box.

Evidence:

- With measure hits switched off, no seed diverges. With final hits
  switched off, all thirteen still do.
- The trace of seed 26150, reduced to 4 nodes (a row, a column in it, in
  the column a box with `min-height: 80%` and an aspect ratio beside an
  empty box; the write is `height: 45` on the empty box). After the write
  the column asks the percentage box with `known (None, 0)`, `parent
  (None, 45)`, and the cache answers `0 x 0`, an entry from before the
  write. A fresh tree computes `54 x 0` for the same input. Incremental:
  column 0 x 45. Fresh: column 54 x 81.
- All thirteen seeds reduce to 4 to 6 nodes and one write, and each has a
  percentage `min-height` or `max-height` on a node the write does not
  dirty, under a container whose height the write changes (table under
  Tests).
- A prototype of decision 2 (measure entries per parent height) has no
  divergent seed in 0..30 000. The base has exactly the thirteen in the
  same range.

Upstream knows: the pull request that added `parent_size` to the key
(taffy 911) says the x-axis-only comparison "is not fully correct", issue
1499 (2026-12-16, open) reports this fault, and pull request 1523 (open)
compares the whole parent size. No release has it; 0.17.0 is the newest
and still has the fault.
The write-up is
[taffy-measure-cache-ignores-parent-height](../upstream/taffy-measure-cache-ignores-parent-height.md).

Two things that are not the cause, checked:

- The early stop in `invalidate_cache` (an empty cache ends the walk up)
  is sound: every node a pass lays out ends the pass with a final entry,
  so an empty cache means the node was never laid out or is under a
  hidden node, and its ancestors need nothing. A hidden node's own cache
  is not empty: its container lays it out through the cache
  (`flexbox.rs:538-545`). taffy's own `mark_dirty` stops the same way
  (taffy 801).
- The test helper `layout()` marks the window size dirty on every call,
  which clears the root. It hides nothing here: every write clears up to
  the root anyway.

## Prior art

- **taffy** (issue 1499, pull request 1523): compare the whole parent
  size for measurements. The issue names the cost (a node is measured
  again when only the parent's height changed, read or not) and the
  remedy: clear the axes of `parent_size` a node cannot read before the
  lookup. That is the shape of this plan.
- **Blink** (`core/layout/layout_utils.cc`, `BlockSizeMayChange` and
  `CalculateSizeBasedLayoutCacheStatusWithGeometry`): a cached result is
  a hit under a new constraint space unless the fragment
  `DependsOnPercentageBlockSize()` and the
  `PercentageResolutionBlockSize()` changed. The dependence is a flag on
  the result; the parent's block size is compared only for a node that
  reads it.
- **Servo** (`components/layout/layout_box_base.rs`): the cached inline
  content sizes and the cached layout result each carry
  `depends_on_block_constraints`; the containing block's block size is
  compared only when it is set (`applicable_for_block_size`). One entry
  per box; the source carries a TODO: "Should we keep multiple caches for
  various block sizes?"

The shape they share: key on the parent's block size only for a node that
reads it. Two deviations, each a decision below: the dependence comes
from the node's style, not from a flag the algorithm sets (decision 4),
and a reader keeps more than one parent height (decision 2).

## Decisions

1. **Fix it now, on our side of the `CacheTree` seam.** Rejected: wait for
   a taffy release (GUARDRAILS: no waiting; no release has the fix).
   Rejected: a patched taffy from git or a vendored copy (the pin rule: an
   exact crates.io version, nothing fetched at build time).

2. **A node that reads its parent's height keeps its measure entries per
   parent height.** A new `LayoutCache` holds taffy's `Cache` for the
   final entry and for the measure entries of a node that does not read
   the height, and for a reader up to `MEASURE_PARENT_HEIGHTS` further
   taffy `Cache`s, one per parent height, least recently used out first.
   All of taffy's own rules (the mode, the axis guard, the clock eviction,
   the margin-collapse rule) stay taffy's. Since taffy 0.16.0,
   `Cache::get` and `CacheTree::cache_get` take `&self`, so a hit cannot
   move its entry in a `Vec`: each per-height entry carries a recency
   stamp (an `AtomicU64`, so it never wraps, written with plain `Relaxed`
   stores as taffy's own recently-used flags are), and an eviction takes
   the entry with the lowest stamp. A measure under a new height is
   stored into a fresh `Cache` first and takes a slot only if taffy kept
   it (taffy refuses a measure that carries margin-collapse metadata), so
   a refused one evicts nothing. Counters of the prototype, a
   flex-grown panel with fixed-width columns that are `height: 100%`,
   cards with a percentage `min-height`, 10 text writes in one column
   (misses = gets - hits):

   | Sibling columns | Base (stale hits) | Per parent height | Clear on change |
   |---|---:|---:|---:|
   | 0 | 338 | 347 | 2 880 |
   | 2 | 338 | 347 | 8 400 |
   | 5 | 338 | 347 | 16 680 |

   Over the 30 000 seeds: 3 128 916 hits (base 3 133 643, stale ones
   included; clear on change 3 019 451).

   Rejected: **clear the node's cache when a measure arrives under a new
   parent height** (one height per node, as Servo). Correct (no divergent
   seed in 30 000) and 15 lines, but a container that is measured with no
   height and then laid out with one asks its child under both in every
   pass, so each reader child is cleared twice a pass and its reader
   subtree is solved again: the table's last column grows with the
   siblings.

   Rejected: **our own cache in place of taffy's** (the `LayoutCache` of
   okf/done/layout-cache.md, removed on 2026-09-21). It would copy the
   mode, the axis guard, the eviction and the margin-collapse rule, which
   upstream is still correcting; the wrapper reuses them.

   Rejected: **no measure cache for a reader.** A chain of `height: 100%`
   nodes then measures exponentially in its depth.

   Rejected: **a wider invalidation** (clear the percentage children of a
   node when a write may change its height; Blink's old percent-height
   descendant map). Which heights change is known only after the layout;
   the key comparison is exact and needs no such guess.

3. **The final layout stays one entry per node**, in the base `Cache`.
   Only measure lookups go per parent height. A final hit skips the
   node's algorithm, so the boxes of its children must be the ones that
   entry's pass wrote; with a final entry per parent height, a hit on an
   older one leaves the children at the boxes of a newer pass. The first
   prototype kept finals per parent height too and 28 new seeds diverged;
   with one final, none does. (That mechanism is the reading of those two
   runs; no seed of the 28 was traced.) A unit test holds it.

4. **"Reads its parent's height" is a function of the node's own style**:
   `size.height`, `min_size.height` or `max_size.height` is not `auto`
   and not a length. It is the predicate the text-append change adds for
   the final entry (`cache_input`, part C); one function serves both.
   Since decision 12 it is evaluated when an entry is stored, not per
   lookup.
   The audit of taffy's four algorithms is under Root cause. Rejected: a
   flag the algorithm reports (Blink, Servo): taffy has no such output,
   and the style predicate is exact for what taffy reads.

5. **`MEASURE_PARENT_HEIGHTS = 4`**, a private constant (an internal
   ceiling, CLAUDE.md "API design"). A pass asks under two heights (none
   and the solved one); two more keep the previous frame's while a height
   animates. Fuzzer, 8 000 seeds: unbounded 825 375 hits (at most 17
   heights on one node); 4 gives 825 303 with 409 evictions; 2 gives
   823 842 with 6 224. Every bound passes the fuzzer: an eviction costs a
   miss, never a wrong answer. An evicted `Cache` is cleared and used
   again, so a height that animates allocates nothing per frame. Memory:
   a taffy `Cache` is 408 bytes (0.15.1 and 0.17.0); a node that reads no
   height gains an empty `Vec` (24 bytes: `LayoutCache` is 432, on
   `LayoutData`'s 1 120 with 0.17.0), a reader up to 4 entries of a
   `Cache`, a height and a stamp each.

6. **`invalidate_cache` and its early stop do not change** (Root cause).
   `LayoutCache` has `clear()` and `is_empty()` with taffy's meaning, over
   all its caches, so `tree/mod.rs` is not touched.

7. **The fuzzer's oracle is a fresh tree laid out with the cache off**,
   and the first (cached) layout of the incremental tree is compared with
   it too. "Incremental equals a cached fresh layout" cannot see a wrong
   answer that both make inside one pass (a container asks a child under
   two heights in one pass); "equals the layout without a cache" is the
   contract of a cache. With the prototype, 4 000 seeds agree with the
   cache-off layout. Cost: `LayoutContext` gains a `#[cfg(test)]`
   `cached: bool` (`cache_get` answers `None` and `cache_store` stores
   nothing when it is false; a release pass has no such branch) and
   `composite.rs` gains a `#[cfg(test)]` `layout_phase_uncached`.
   Rejected: a cached fresh tree as the only oracle (the reviewer's
   fuzzer): weaker for the same run time.

8. **The fuzzer moves to `alloy/src/tests/layout_fuzz.rs`** with the
   reviewer's generator unchanged, so the seeds and the rate stay
   comparable. In CI: seeds 0..`FUZZ_SEEDS` (1 200, about 4 s in a debug
   build; 2 000 took 8.6 s) and the named cases. 1 200, not 1 000: the
   first seed that diverges without `LayoutCache` against the uncached
   layout is 1126, so 0..1 000 alone could not fail on this fault. By hand: an
   `#[ignore]` run of 0..30 000 (about 130 s in debug) and the `#[ignore]`
   reducer, which prints a failing seed as its smallest tree and write.
   The platform and the context are built once, not per seed (per seed
   the 30 000 took 450 s).

9. **A release measurement before and after is needed**: `cache_get` and
   `cache_store` run for every node a pass asks (Measurement).

10. **Upstream: nothing to file.** The issue and a fix exist, written by
    others. The okf/upstream note has status `filed`; when a release with
    the whole parent size in the measure comparison is in the tree,
    the per-height entries and their tests come out, and a non-reader's
    key drops the parent height in both run modes (`LayoutCache`'s
    `without_parent_height`).

11. **A container's known size is at least its padding, border and
    scrollbar gutter** (taffy's second fault, found by this item's fuzzer
    after the bump; decided by GUARDRAILS 2, reachable input never
    panics). taffy's flexbox starts from its known size minus its padding
    and border without a floor (`flexbox.rs:740` in 0.17.0, line 697 in
    0.15.1); block floors its inner width (`block.rs:1251`) but not its
    percentage height basis (`block.rs:1259`). So a flex item whose
    percentage padding exceeds its box (`width: 41px; padding: 8%`, 32 px
    a side, under a block parent) resolves its children's percentage
    padding (`flexbox.rs:851`), margin (`:889`), relative inset (`:880`),
    size, minimum and maximum (`:862-875`) and its own gap (`:745`)
    against a negative content box, and hands them that as their basis.
    taffy 0.17.0 asserts that a box's overflow holds the origin
    (`tree/layout.rs:32`), so a debug build panicked: 10 of the 30 000
    fuzz seeds; and a child with `margin-left: 50%` sat at x 20.5, left of
    the content box at 32 (a browser: margin 0, x 32). A browser floors the
    content box at zero. Ours: `LayoutContext::at_least_insets`, before
    the container algorithm runs (`container_layout`, which the boxed
    inner pass goes through too), raises each known dimension to at least
    the node's padding, border and scrollbar gutter in that axis. One
    place covers padding, margin, inset, gap and size, for flex, block
    and grid. Visible beyond the negative values: the box grows to its
    padding and border where taffy kept the known size. The flex item
    `width: 41px; padding: 8%` under a block parent was 41 wide (its child
    with `margin-left: 50%` at x 20.5) and is 64 wide (the child at 32),
    Chrome's answer; under row flex, column flex and grid parents it was
    64 wide already. The height grows the same way: under a block parent
    an in-flow flex item `width: 11px; height: 7px; padding: 40px` was
    80 x 7 and is 80 x 80. The maintainer accepted this change on
    2026-12-21. Rejected: flooring the basis
    handed to each child and the padding recorded from a container's pass
    (the first version of this decision): it missed the margin, inset,
    gap and size taffy resolves inside the container, and cost 2 to 4% a
    pass. A leaf whose own padding exceeds its box is separate: its
    measure gets a zero available space (the bump commit). Reporting it
    upstream is the maintainer's call.

12. **A lookup does not evaluate the style** (the profile of the `rows`
    regression). `LayoutCache` keeps whether its node reads the parent's
    height, as `store` was told: every entry held was made under one
    style, since a style write clears the node's cache (layout damage,
    `RenderTree::invalidate_cache`; every write of the height styles in
    the property layer returns layout damage). A debug assertion in
    `store` checks it, and a unit test holds the assertion. The key rule
    of a non-reader's final entry (`cache_input`) moved into `LayoutCache`
    with it (`without_parent_height`), and `get` and `store` are
    `#[inline]`. Rejected: evaluating the predicate per lookup, the first
    version: three `Dimension::expand` calls on every lookup, measures
    included, which the base did not make (Findings).

## Work

The lane's worktree holds, uncommitted: the reviewer's fuzzer plus the
plan step's generator split, checker, reducer and reader-chain counter
test, appended to `alloy/src/tests/layout.rs` under a `REVIEW FUZZ`
comment (all named `review_*`; two of them fail on the base, as they
must). The prototype is `../wt-layout-divergence-prototype.patch` (beside the checkout)
(env switches `FIX=byheight|clear`, `BOUND`, `ORACLE`, `TRACE`): read it
for the experiments, do not apply it.

1. **Base.** If the text-append change is on `main`, rebase the lane onto
   it first (Fit). Then run the scratch tests once and see the thirteen
   seeds fail: the check proves it can fail (GUARDRAILS 5).
   Then **bump taffy to 0.17.0**, its own commit (the maintainer's call,
   2026-12-21): the pins in alloy, flux and lattice, `cache_get` on
   `&self`, and what the bump's new assertions catch (Findings). The
   wrapper is built on 0.17.0.
2. **`alloy/src/rendertree/layout/cache.rs`** (new): `LayoutCache`.

   ```rust
   pub struct LayoutCache {
     // The final layout, and the measure entries of a node that does not
     // read its parent's height.
     base: taffy::tree::Cache,
     // The measure entries of a node that reads its parent's height, per
     // parent height, least recently used first.
     by_parent_height: Vec<(Option<f32>, taffy::tree::Cache)>,
   }
   pub fn get(&mut self, input: &LayoutInput, reads_parent_height: bool) -> Option<LayoutOutput>
   pub fn store(&mut self, input: &LayoutInput, reads_parent_height: bool, output: LayoutOutput)
   pub fn clear(&mut self)
   pub fn is_empty(&self) -> bool
   ```

   Routing: `RunMode::PerformLayout`, or a node that does not read the
   height, goes to `base`. A reader's `ComputeSize` goes to the entry of
   `input.parent_size.height` (compared by bits, `None` its own value); a
   hit or a store stamps that entry as the most recently used; a store
   under a new height at the bound clears the least recently used
   entry's `Cache` and uses it (decision 2: `get` takes `&self`). The
   module comment says why this exists and names the upstream note.
3. **`layout/context.rs`**: `LayoutData.cache: LayoutCache`;
   `reads_parent_height(style: &Style) -> bool`; `cache_get`,
   `cache_store` and `cache_clear` forward with it; `LayoutContext.cached`
   (decision 7). `layout/mod.rs` declares the module.
   `composite.rs`: `layout_phase` passes `cached: true`; the
   `#[cfg(test)]` `layout_phase_uncached`.
4. **Tests** (below), the scratch block removed from `layout.rs`.
5. **Measurement** (below), the figures into Findings.
6. `okf/upstream/taffy-measure-cache-ignores-parent-height.md` is written
   (it describes the landed state); check it against the code. The item
   moves to `okf/done/`, both notes `git add`ed, the index regenerated.
   `bun scripts/audit.ts` clean, clippy with no new warning on alloy.

Files: `alloy/src/rendertree/layout/cache.rs` (new), `layout/mod.rs`,
`layout/context.rs`, `alloy/src/rendertree/composite.rs`,
`alloy/src/tests/layout_cache.rs` (new), `alloy/src/tests/layout_fuzz.rs`
(new), `alloy/src/tests/layout.rs`, `alloy/src/tests/mod.rs`, the two okf
files and `okf/index.md`. No `.d.ts`, no AGENTS file and no doc changes:
nothing an app can name changes in this item's code, a box only stops
being stale. The taffy bump changes some layouts (Findings, the bump).

## Fit with the text-append change

That change (staged on `main`, lands first) rewrites the same six lines
of `cache_get` and `cache_store` to key a final entry without the
parent's height when the node does not read it (`cache_input`,
`height_free`, `bound_free`), and moves `paint_cleared` and the node maps
to rustc-hash (`NodeMap`). The two changes are the two halves of one
rule: the parent's height is part of a node's key exactly when the node
reads it. That change takes the height out for a non-reader's final
entry; this one puts it in for a reader's measure entries.

After the rebase:

- One predicate. `reads_parent_height(style)` is the negation that
  `cache_input` computes inline today; `cache_input` takes the flag.
- `cache_get`: `let reads = reads_parent_height(&data.style);
  data.cache.get(&cache_input(reads, input), reads)`; `cache_store` the
  same.
- `cache_input`'s comment ends "taffy's measure entries already compare
  the parent's width alone"; it becomes a pointer to `LayoutCache`, which
  now holds the height for a reader's measure entries.
- `tree/mod.rs` is not touched by this lane, so the `NodeMap` move does
  not conflict. The expected conflict is the `CacheTree` impl in
  `context.rs` only.

The divergence is the same with and without that change (the item's
Symptom), and the prototype passes on the lane's base without it. The
implementer runs the fuzzer's 30 000 seeds once more after the rebase:
part C widens what a final hit covers, and the fuzzer is its test too.

## Tests

`alloy/src/tests/layout_cache.rs`, on `LayoutCache` alone (inputs made by
hand, as taffy's own cache tests):

- `a_reader_measured_under_another_parent_height_misses`: store a measure
  under parent height 100; the same input under 200 misses, under 100
  hits, and both answer after both are stored.
- `a_node_that_reads_no_height_answers_under_any`: the same input, not a
  reader: a hit under 200 (what keeps a sibling container from being
  solved again).
- `the_final_layout_is_one_entry`: a reader's final stored under parent
  height 100, then under 200; the lookup under 100 misses (decision 3).
- `the_oldest_parent_height_goes_first`: `MEASURE_PARENT_HEIGHTS + 1`
  heights; the first misses, a height that was hit in between stays.
- `clear_empties_every_height`: `is_empty()` is false with only a
  per-height entry, true after `clear()`, and nothing answers.
- `a_refused_measure_evicts_nothing`: at the bound, a measure taffy will
  not keep takes no slot (decision 2).
- `a_changed_reading_without_a_clear_is_caught` (debug builds): a store
  that reads the parent's height differently from the entries held,
  without a clear, trips the assertion (decision 12).

`alloy/src/tests/layout.rs`, one focused test per face of the cause,
each comparing with a fresh tree and with literal boxes:

- `percent_min_height_follows_a_sibling_write`: the 4 nodes of seed
  26150; after `height: 45` on the sibling the column is 54 x 81.
- `absolute_percent_max_height_follows_its_containing_block`: the 4
  nodes of seed 22071 (the shape of the upstream issue's first case): the containing
  block goes from 14 to 80 high and the box's `max-height: 25%` follows
  (20, not 3.5).
- `percentages_inside_an_over_padded_flex_item_resolve_against_zero`:
  the reduced case of decision 11 under a block, a row flex, a column
  flex and a grid parent; no panic, the item is 64 wide, the text's
  padding and width are 0, it sits at (32, 32), and paint's content box
  holds the lines the layout measured.
- `margins_insets_and_gaps_inside_an_over_padded_flex_item_resolve_against_zero`:
  the same item as a row with `gap: 50%`, holding a child with
  `margin-left: 50%`, one with `left: 50%` and a plain one, 10 x 10
  each, under the same four parents: they sit at x 32, 42 and 52, every
  margin 0 (decision 11).
- `a_write_costs_no_more_with_reader_siblings`: the panel of decision 2
  with 1 and with 6 fixed-width columns; the misses of one text write
  are equal. This holds the reason for decision 2 against a later
  "simplification" to clear on change. Counters, so it is the same in
  any build profile.

`alloy/src/tests/layout_fuzz.rs`:

- `incremental_layout_equals_uncached`: seeds 0..`FUZZ_SEEDS`; after the
  first layout and after each of the six writes, every node's solved box
  equals the cache-off fresh tree's. A failure prints the seed, the step,
  the write and the first differing boxes.
- `divergent_seeds_stay_fixed`: a table of the fourteen cases, each named
  by its seed and written out as its reduced tree and write, so that a
  change to the generator does not lose them:

  | Seed | Nodes | The stale node | The write |
  |---|---:|---|---|
  | 1126 | 5 | `min-height: 80%`, aspect, in a column | `height: 32` on its sibling |
  | 5703 | 4 | `min-height: 100%`, aspect, in a column | width 60 to 41 on a text sibling |
  | 10986 | 4 | `max-height: 50%`, aspect, grow, `margin-top: 80%` | parent height 82 to 42 |
  | 11515 | 5 | block, `max-height: 25%`, aspect | `width: 25%` on a text sibling |
  | 20891 | 5 | absolute, `max-height: 100%`, `top: 100%` | `min-height: 153` on a sibling |
  | 22071 | 4 | absolute, `max-height: 25%`, `bottom: 100%` | parent height 14 to 80 |
  | 22145 | 6 | `min-height: 50%`, aspect, in a column | `min-height` 100% to 95 on a sibling's child |
  | 23046 | 4 | absolute, `max-height: 25%`, top and bottom 122 | parent height 88 to 124 |
  | 24219 | 4 | `min-height: 100%`, aspect, in a column | height 50% to 19 on its sibling |
  | 24381 | 5 | `min-height: 100%`, aspect, in a column | `max-height: 25%` removed from the column |
  | 26150 | 4 | `min-height: 80%`, aspect, in a column | `height: 45` on its sibling |
  | 28122 | 4 | absolute, `max-height: 50%`, `top: 100%` | `height: 80%` on the parent |
  | 29494 | 5 | absolute, `max-height: 50%`, in an absolute box | `height: 25%` on that box |
  | 18759 | 3 | `min-height: 25%` | parent height 100% to `auto` (taffy 0.17.0 only) |

  The reducer printed each as its node list; the table's cases are those
  lists (in the generator's spelling: every reduced node keeps the
  generator's `margin-top: auto` and `flex-shrink: 0`).
- `negative_basis_seeds_stay_fixed`: the ten seeds of decision 11 (7493,
  11000, 11755, 14606, 14701, 19797, 21132, 23388, 25400, 26642), written
  out the same way: a flex item padded past its box, a percentage padding
  inside it.
- `#[ignore] incremental_layout_equals_uncached_long`: seeds 0..30 000.
  The implementer and the reviewer each run it once.
- `#[ignore] reduce_a_seed`: the reducer, for the next divergence.

The generator's types lose the `R` prefix and the block its `REVIEW`
comment; tuning literals (the seed mix, the weights) get names.

Every test here runs in `cargo test -p alloy --lib` and in CI
(`.github/workflows/ci.yml`, the workspace test step, which holds alloy).
The tests build no files.

## Measurement

Release only. An `#[ignore]` test `layout_cost` in
`alloy/src/tests/layout_fuzz.rs` (run by hand, like
`write_text_baseline`), with
`cargo test --release -p alloy --lib layout_cost -- --ignored --nocapture --test-threads=1`
through the lane's wrapper. Before: the lane's base after the rebase
(the test alone cherry-picked onto it). After: the lane's head. Same
machine, same session, three runs each, the median.

Trees:

1. `rows`: a column of 1 000 rows, each a row of a fixed-size box and a
   text; no node reads a parent height. The common case: expect no
   change beyond the predicate (three matches per lookup).
2. `readers`: the panel of decision 2 with 6 columns of 30 cards.
3. `deep`: 12 levels of `height: 100%` columns, 3 children each at the
   last 5 levels.

For each tree: (a) 200 passes, each after one text write, the median and
the maximum of `layout_phase` in microseconds; (b) 20 passes, each after
a window height change of 1 px (every reader sees a new parent height:
the eviction path), the same figures; (c) per pass `cache_gets`,
`cache_hits`, `measure_calls` and `dirtied`.

Expected: `rows` within noise on (a) and (b). `readers` and `deep`:
fewer hits than the base where the base answered stale, the time within
a few percent. A regression above 5% on `rows`, or a miss count on
`readers` or `deep` that grows with the siblings, stops the lane: bring
the figures.

Not asked: a device run or a client run. Nothing on the paint or the
raster path changes, and the lane does not run `sol run`. If the
maintainer wants `layoutMs` of an example on the client, the measuring
step takes it after the lane is on the integration branch.

## Open questions

None open.

1. **`rows` was about 11% slower with the first fix, above the 5% stop.**
   Answered by the profile (Findings): our own overhead, a predicate
   evaluated on every lookup and two floors on every node. Decisions 11
   and 12 remove it; `rows` is within noise of the base.

## Findings

### Plan step (2026-12-21)

- Seeds 0..30 000 on the lane's base (271dde41): exactly the thirteen
  listed seeds diverge; 9 698 473 cache lookups, 3 133 643 hits.
- Measure hits off: 0 of the thirteen diverge. Final hits off: 13.
- Measure entries per parent height, finals too (first prototype): the
  thirteen pass and 28 other seeds diverge (decision 3).
- Measure entries per parent height, one final: 0 of 30 000; with a
  bound of 2 or 4 heights, 0 of 8 000; against the cache-off layout, 0
  of 4 000 (the base: seed 1126 of those 4 000).
- Clear on a new parent height: 0 of 30 000, 3 019 451 hits.
- All counts are from a debug build; none is a timing.

### Implementation step (2026-12-21)

The lane: the text-append change as its base commit, then the bump, then
the wrapper.

Taffy 0.15.1 to 0.17.0 (the bump commit):

- `cargo test -p alloy --lib`: 1239 passed on 0.15.1 and on 0.17.0,
  nothing changed. flux (`gui`) and lattice build unchanged.
- The fuzzer's 30 000 seeds, the fresh-tree oracle (the reviewer's):
  0.15.1, the thirteen listed seeds diverge, 9 682 609 lookups,
  3 142 925 hits. 0.17.0, the thirteen and 18759, which reduces to the
  same cause: a `min-height: 25%` child measured under a parent height of
  300 answers after its parent's height went from 100% to `auto` (0.16.1
  resolves a percentage against an indefinite height as `auto`).
- 0.17.0's new overflow assertion caught two faults in debug builds:
  - Ours, fixed in the bump commit: a measured leaf whose padding and
    border exceed its box got a negative content width from
    `compute_leaf_layout`, and a text answered a negative width. Our
    measure closure now floors the available space at zero, as it
    already floored the known size (`context.rs`, the measure closure;
    test `a_leaf_padded_past_its_width_measures_in_zero_space`, which
    panics without the floor). The box is unchanged; the leaf's overflow
    rect no longer ends left of its padding.
  - taffy's: decision 11, its own commits after the wrapper.
- What the bump changes for an app, from taffy's changelog: 0.16.0, a
  scroll container clips the overflow scrolling cannot reach, and
  reversed (`row-reverse`, `column-reverse`, `wrap-reverse`) containers
  keep reachable negative overflow; 0.16.1, a percentage height no longer
  resolves against an indefinite cross size in a row flex container, nor
  inside a content-measured grid item or absolute box, and a flex item's
  width counts as definite for percentages inside it; 0.17.0, a
  `flex-grow: 0` item adds no positive contribution to its container's
  max-content size, a stretched cross size is no longer clamped by a
  minimum or maximum transferred through `aspect-ratio`, a flex gap is
  no longer subtracted twice when the flex factors sum below one, and a
  flex container measures to the size it lays out to. The 1239 existing tests
  passed unchanged, and no AGENTS file or doc states the old behaviour.

The wrapper on 0.17.0 (the fix commit):

- Fuzzer, 30 000 seeds against the uncached layout (the first layout
  and each write): no divergent seed; the ten seeds of decision 11
  panicked until its floor landed. With it: no divergent seed
  and no panic in 30 000, 107 s in a debug build.
- With `LayoutCache` bypassed (every node routed to the base `Cache`):
  all fourteen named cases diverge, the CI range fails on 1126, and the
  focused tests of 26150 and 22071 fail. With one parent height in place
  of four (close to clear on change), the counter test fails: 1 970
  misses with 1 column, 9 620 with 6.
- `a_write_costs_no_more_with_reader_siblings`: 317 misses for 10
  writes with 1 and with 6 columns (308 without the wrapper).

`layout_cost`, release, microseconds per pass. Binaries built from the
lane's commits (each with the test alone added where it is missing), run
in one sitting, interleaved, five rounds, load average under 2; the
median. Base: main on taffy 0.15.1. Bump: the bump commit. First fix: the
three commits as first reviewed (the wrapper with a per-lookup predicate,
the downstream floors). Head: with decisions 11 and 12 as they are now.

| Tree | Pass | Base | Bump | First fix | Head | Head: gets / hits |
|---|---|---:|---:|---:|---:|---|
| rows | text | 206 | 207 | 229 | 205 | 3 015 / 3 001 |
| rows | resize | 194 | 197 | 217 | 193 | 3 002 / 3 000 |
| readers | text | 32 | 33 | 36 | 34 | 332 / 303 |
| readers | resize | 387 | 392 | 415 | 416 | 2 538 / 1 802 (bump 2 592 / 1 829) |
| deep | text | 18 | 18 | 20 | 20 | 103 / 74 |
| deep | resize | 100 | 102 | 113 | 113 | 742 / 613 |

- `rows` (no reader): the head is within noise of the base and the bump
  (-1%). The first fix was 11% slower (open question 1).
- `readers` and `deep`: 3 to 11% slower than the bump, with the same or
  fewer lookups and hits; the maintainer accepted this cost on
  2026-12-21. That is the fix's own path for a reader: a
  search over its per-height entries and a second taffy `Cache` per
  height, where the bump answered from one cache, stale where the height
  changed. Skipping the recency store on a hit of the newest entry moved
  nothing and made evictions wrong (two entries with one stamp); not
  kept.
- A run in separate sittings, or under another session's build, moves a
  figure by 5% or more (one run while a build was going read 219 to 415
  for the same binary): only the interleaved runs at a low load compare.

The profile of the first fix (`perf`, a scratch test laying out `rows`
20 000 times after a text write, release; instructions are exact, so they
do not move with the load):

| Binary | Instructions | us a pass |
|---|---:|---:|
| Bump | 59.19 G | 210 to 216 |
| Wrapper (20b32eaf) | 60.84 G | 207 to 211 |
| First fix (e2dc9284) | 63.61 G | 225 to 230 |
| Head | 57.38 G | 211 to 214 |

- The flat profile of `layout_cost` put the wrapper's share in the cache
  path: from about 17% of the samples (the bump) to 22%. `cache_get`
  evaluated the height predicate (three `Dimension::expand` calls) on
  every lookup, measures included, which the bump made only for a final
  lookup, and `LayoutCache::get` and taffy's `Cache::get` stopped being
  inlined. Decision 12 removes the per-lookup predicate; `#[inline]` on
  `get` and `store`. The head runs fewer instructions than the bump: no
  lookup evaluates the style any more.
- The downstream floors cost a `Layout` copy in every
  `set_unrounded_layout` and a rebuilt input in every
  `compute_child_layout` (about 35 instructions a call). The floor at
  the source (decision 11) runs once per container pass, on a miss.
- Ruled out on the way: `LayoutData`'s 24 more bytes (the per-height
  entries behind a `Box`: no change).

- The measured trees' roots fill the window, and the readers panel has
  `min-height: 0` (a scroll region), so a window resize reaches every
  reader; without it the panel's content kept it taller than the window.

## Done looks like

- The cause is found and fixed in the cache or the damage path, not
  hidden by a wider invalidation without a reason.
- A seeded property test in `alloy/src/tests/layout_fuzz.rs` lays out a
  random tree incrementally after each of several style writes and
  compares it with a fresh layout made without a cache. It has no
  divergence, with a case count that is cheap enough for CI. Each found
  seed is kept as a named case.
- A release measurement of the three layout-heavy trees before and
  after, under Findings.
- The upstream note is current, the item is in `okf/done/` and the index
  is regenerated.

## Involves

- `alloy/src/rendertree/layout/context.rs` (`cache_get`, `cache_store`),
  the damage and dirtying path (`invalidate_cache`, which ancestors are
  cleared), and taffy 0.15.1's `Cache` and its use of `parent_size` and
  `known_dimensions`.
- Start by reducing one divergent seed to the smallest tree and write.
  Then name the stale input: which node kept which cache entry, and why
  that entry no longer matches.
