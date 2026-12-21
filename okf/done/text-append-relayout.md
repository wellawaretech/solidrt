---
title: Appending to a long text re-breaks every line
description: A content change to one long <text> breaks the whole text into lines again, so streamed text (a chat answer, a log, live captions) grows its layout cost with the length of the text, not with what was appended, and drops frames on phones; re-break from the first changed paragraph and reuse the lines before it.
created: 2026-12-21
completed: 2026-12-21
---

# Appending to a long text re-breaks every line

## Symptom

One `<text>` inside a scroll container holds about a thousand words of
prose, and a timer appends a few words to it every half second. Each
append gives a slow frame on a mid-range phone, and the slow-frame log
puts almost all of it in `layout`. Shaping is not the cost: the new words
are few and the rest are word-cache hits. The cost grows with the length
of the text, also while the text is scrolled out of view, so it looks like
every line is broken again on each change.

Splitting the same content into one `<text>` per paragraph removes the
slow frames. An app cannot always split: a code block, a log line or one
long paragraph has no break to split at.

## Shape

Four parts, one item (the maintainer's decision of 2026-12-21: what the
plan and the baseline found is fixed here, not in follow-up items).

- **A. The layout of an append.** Prepare and break again from the last
  paragraph before the change; keep every cached width.
- **B. The glyph record in blocks of lines.** An append makes the quads of
  the changed blocks only, and a frame draws the blocks in view only.
- **C. The container.** A child whose box did not change is not performed
  again when its container's height changes, and a clean sibling costs
  less to pass.
- **D. `textWrap="balance"` bounded** to a number of lines, with a knob.

## Cost structure

Read from the code, then measured twice: a throwaway lib test in a
scratch worktree (release, desktop, no GL, UI-thread time only:
`tests::text_platform()` for the fonts, `tests::text_raster::stand_in()`
for the raster thread, anvil's `walk` for the raster side), and the
baseline run on the real client (below). The probes are gone from the
tree; the example and the drivers of the baseline become files of this
item (Work step 1).

### The path of one append

1. JS: Solid's universal renderer calls `replaceText(node, value)`
   (`packages/core/src/renderer.ts`), which is `setProperty(id, "text",
   whole string)`. No offset, no old value.
2. `flux/src/alloy_plugins/tree.rs` `set_property` -> `properties/text.rs`
   `apply_span` -> `Span::set_text` (a copy of the string, `Damage::Layout`).
3. `RenderTree::try_edit` -> `apply_damage` -> `invalidate_cache`: the
   taffy cache of the text and of every ancestor up to the root is
   cleared. Then `sync_span_parent` -> `sync_text`: `computed_text` and
   `runs` are built again from every span (copies).
4. `layout_phase`: taffy solves the dirty path again. Every sibling
   answers from its cache. The text is measured once per distinct input.
5. `Text::measure` -> `measure_owned` -> `prepare_owned` (text/shape.rs):
   the `ParaKey` does not match, so everything goes: `owned.runs` and
   `owned.layouts` are cleared, `layout::segments` runs UAX #14 over the
   whole text, every wrap unit is looked up in the word cache (a key
   allocation, a hash and an LRU move per unit) and its text is copied
   into a `ShapedRun`. Then `owned_layout(width)` breaks every line.
6. Every measure call, hit or not, collects a `Vec<Run>` from the pieces
   and folds the intrinsic widths over all of them.
7. Paint: `Text::build` -> `record_glyphs`. The shaping generation moved,
   so the glyph record is remade whole: `line_runs` joins every line's
   text, `glyph_quads` takes every line from the word cache, makes a slot
   per glyph, ensures every glyph in the atlas and reads every placement
   back.
8. Every frame that builds the text, changed or not: `draw_glyphs` folds
   the bounds of every quad of the run (anvil `record.rs`,
   `glyph_bounds`), and the raster thread's walk tests every quad against
   the clip (`walk.rs`, `push_glyphs`) to keep the ones on screen.

### Probe, desktop, UI thread

| text | layout per append | paint per append |
|---|---|---|
| 1 072 units, 204 lines, 25 paragraphs | 0.23 ms | 1.4 ms |
| 1 060 units, 188 lines, 1 paragraph | 0.21 ms | 1.3 ms |
| 4 110 units, 799 lines | 0.83 to 0.91 ms | 5.2 to 5.5 ms |
| 16 260 units, 3 163 lines | 3.2 to 5.8 ms | 23 ms |

Inside the layout time at 1 072 units: `prepare_owned` about 0.15 to
0.18 ms (segmenter 0.03, word-cache lookups 0.06, the rest copies and
allocations), the line break at the box width 0.03 to 0.04 ms, the other
measure calls 1 to 3 us each. Inside the paint time: `glyph_quads` is
nearly all of it (the slot loop 0.15 ms, `ensure` 0.54 ms, placements and
quads about 0.6 ms for 6 100 glyphs).

A frame that builds the text unchanged: 0.013 ms on the UI thread and
0.06 ms in the raster walk at 1 000 words; 0.18 ms and 0.56 ms at 16 000
words, for the same 1 315 instances on screen.

### Baseline on the real client (the "before")

Commit a074b078 plus the example, release, 2026-12-21. Desktop: Linux,
window 1280 x 720. Tablet: SM-T500 (Adreno 610). One `append 3` per
frame, 20 appends, median / max. "in": the end of the text on screen;
"out": the text fully out of view.

Desktop:

| mode | words | view | layoutMs | paintMs | measureCalls | cacheGets |
|---|---|---|---|---|---|---|
| one | 1 000 | in | 0.27 / 0.44 | 1.35 / 1.59 | 3 / 3 | 22 / 25 |
| one | 4 000 | in | 0.85 / 1.40 | 4.56 / 6.41 | 3 / 3 | 22 / 25 |
| one | 16 000 | in | 2.76 / 5.07 | 20.14 / 22.54 | 3 / 3 | 22 / 25 |
| one | 16 000 | out | 2.78 / 3.20 | 0.01 / 0.03 | 3 / 3 | 22 / 25 |
| blocks | 1 000 | in | 0.05 / 0.10 | 0.10 / 0.15 | 3 / 18 | 116 / 123 |
| blocks | 4 000 | in | 0.08 / 0.15 | 0.10 / 0.16 | 3 / 53 | 379 / 382 |
| blocks | 16 000 | in | 0.28 / 0.52 | 0.28 / 0.38 | 3 / 203 | 1429 / 1432 |

Tablet:

| mode | words | view | layoutMs | paintMs | measureCalls | cacheGets |
|---|---|---|---|---|---|---|
| one | 1 000 | in | 3.01 / 6.60 | 9.82 / 24.79 | 3 / 3 | 22 / 25 |
| one | 1 000 | out | 7.74 / 8.56 | 0.25 / 0.90 | 3 / 3 | 22 / 25 |
| one | 4 000 | in | 8.29 / 28.49 | 32.88 / 49.88 | 3 / 3 | 22 / 25 |
| one | 4 000 | out | 20.96 / 26.54 | 0.28 / 0.78 | 3 / 3 | 22 / 25 |
| one | 16 000 | in | 28.35 / 31.46 | 80.91 / 84.12 | 3 / 3 | 22 / 25 |
| one | 16 000 | out | 45.27 / 70.99 | 0.38 / 0.55 | 3 / 3 | 22 / 25 |
| blocks | 1 000 | in | 1.21 / 1.77 | 1.92 / 3.25 | 3 / 18 | 116 / 123 |
| blocks | 4 000 | in | 1.89 / 3.28 | 2.40 / 4.22 | 3 / 53 | 379 / 382 |
| blocks | 16 000 | in | 6.13 / 10.80 | 6.21 / 7.46 | 3 / 203 | 1429 / 1432 |

Timer (1 000 words, 3 words per 500 ms, 10 s): tablet mode one p50 29.9
ms, 19 slow frames of 19; mode blocks p50 5.8 ms, none slow. Desktop 1.9
and 0.5 ms.

At rest, the text in view, an unrelated repaint every frame (mode one,
4 s):

| device | words | frames | UI p50 | instances per frame | missed presents | cadence hold | frame work mean |
|---|---|---|---|---|---|---|---|
| tablet | 1 000 | 240 | 1.60 ms | 1 277 | 0 | 1 | 18.1 ms |
| tablet | 4 000 | 240 | 1.94 ms | 1 347 | 0 | 1 | 19.2 ms |
| tablet | 16 000 | 135 | 4.44 ms | 1 302 | 54 | 2 | 34.9 ms |

The picture check of the baseline (the text after 20 appends against a
fresh mount of the same string, raw RGBA of the bottom 600 px): equal
height, 0 of 960 000 bytes differ.

### What follows

- **The glyph record is the larger half of an append**: three times the
  layout on the tablet, five to seven times on the desktop. With the
  text out of view the paint is nothing and layout is all of it, which is
  how the symptom read.
- **The cache misses of the symptom are real and are not the cost.** One
  text three levels deep: the text and each ancestor are solved again
  under about three inputs each. The ancestors' misses are container
  arithmetic over children that answer from cache; the text is measured
  three times and only the first call works. A tree that asks for the
  min-content or max-content width adds a whole line break per width.
  The scroll content size is O(1).
- **A long text costs every frame, not only on a change.** The renderer
  draws the same 1 300 quads whatever the length, but both threads pass
  every quad of the text to get there (step 8). At 16 000 words that
  takes the tablet to a cadence hold of 2.
- **One `<text>` per block is linear in the blocks.** A dirty column
  asks each child seven times a frame, all hits (`cacheGets` 1429 at 203
  blocks; the count fits a column solved under three inputs, with two or
  three questions per child each, but the solves were not counted):
  about 1.2 us a block on the desktop and 26 us on the tablet. And every frame in which the column's height changes (a new
  line: about one append in three; a new block) performs every sibling
  again: `measureCalls` 203. Cause, read in taffy 0.15.1
  (`tree/cache.rs`, `Cache::get`): a final-layout entry matches on the
  whole key, the parent's height included; a measure entry compares the
  parent's width only. Tried in the probe: with the parent's height out
  of the key those frames measure 3 again, at the same layout (203
  blocks 0.22 -> 0.17 ms, 812 blocks 0.84 -> 0.58 ms).
- **Half of what is left per sibling is the node map's hash.**
  `RenderTree::nodes` is a `HashMap<u64, Element>` on SipHash, and the
  layout traits look a node up on every style read, cache lookup and box
  write. Tried in the probe with a one-multiply hash: 812 blocks 0.58 ->
  0.33 ms per append, 203 blocks 0.164 -> 0.108 ms.
- **`textWrap="balance"` is a whole break per step.** Measured first
  measure at 16 000 words: 8.4 ms against 2.9 ms for `wrap` (two or three
  extra breaks; a long text stops early because narrowing soon adds a
  line). The worst case is few lines of many units: one step per unit of
  the widest line. Every change repeats it.
- **Out of view lays out slower than in view on the tablet** (7.7 against
  3.0 ms at 1 000 words, same counters, not an order effect). Not
  explained by this item's code: the work is identical. It fits what
  [sort-thread-core-placement](../done/sort-thread-core-placement.md)
  found for a thread that works a few milliseconds now and then: the
  scheduler answers its low average with a little core at a low clock,
  and an in-view frame is long enough to be moved up. See decision 20.

## Prior art

Checked at the sources on 2026-12-21.

- **Android `DynamicLayout.reflow(s, where, before, after)`**: widens the
  edit to whole paragraphs (back to the previous `\n`, forward to the
  next), lays out only those with a `StaticLayout`, and splices the line
  records in. The edit comes from the text watcher.
- **Godot `RichTextLabel`**: one shaped buffer per paragraph (`Line`),
  `first_invalid_line` and `first_resized_line`; `add_text` invalidates
  the current line only; `_process_line_caches` shapes from the first
  invalid line to the end; a resize wraps again without shaping.
- **Chrome, Blink LayoutNG, layout**: `InlineNode::SetTextWithOffset`
  keeps the items and shape results outside the changed range;
  `InlineNodeDataEditor::Run` finds that range itself by comparing the
  old and the new string from both ends (`MatchedLengths`).
  `FragmentItems::EndOfReusableItems` keeps the line boxes before the
  first dirty line, minus one: "If there is a dirty item in the middle of
  a line, its previous line is not reusable, because the dirty item may
  affect the previous line to wrap differently."
- **Chrome, paint**: `BoxFragmentPainter::PaintLineBoxChildItems` walks
  the line boxes and skips each one outside the cull rect in the block
  direction (`IntersectsVerticalRange`), and with it everything on the
  line; `PaintTextItem` skips an item whose ink overflow misses the cull
  rect. A linear walk over the lines, a cheap test per line.
- **Skia, SkParagraph and SkCanvas**: the text is fixed at build;
  `layout(width)` at a new width drops back to `kShaped` and breaks again
  without shaping. `ParagraphImpl::paint` loops over every line and every
  blob with no test of its own; the cull is `SkCanvas::onDrawGlyphRunList`,
  one `internalQuickReject` on the bounds of each text blob (one blob per
  run of a line). Whether Flutter's painter reaches that call was not
  read.
- **Chrome, `text-wrap: balance`**: `kMaxLinesForBalance = 6` and
  `kMaxLinesForOptimal = 4` (`score_line_break_context.h`).
  `ParagraphLineBreaker::AttemptParagraphBalancing` gives up when the
  greedy break has more lines ("Abort if not applicable or `max_lines`
  exceeded"), and the block is then broken greedily. No property sets
  the limit. Firefox's limit was not found in the part of its pref list
  that was read.
- **taffy 0.15.1** itself, for part C: `Cache::get` matches a measure
  entry on the parent's width only (`x_axis_parent_size`), and the
  algorithms (`leaf.rs`, `flexbox.rs`, `block.rs`, `grid/mod.rs`) read
  `parent_size` only to resolve the node's own padding and border
  (against the width) and its own size, minimum and maximum.

The shapes they share, and this plan takes:

- Shaping is cached apart from line breaking; a new width breaks again
  without shaping; a content change invalidates from a point forward; a
  hard-break-bounded paragraph cannot be affected by what comes after it
  (Android, Godot).
- Text is drawn as pieces with bounds of their own, and a piece outside
  the visible region is rejected by one test (Blink per line box, Skia
  per blob).
- Balancing is for a few lines; past a limit the text breaks greedily
  (Chrome).

Deviations, with reasons:

- Paragraph, not line, as the unit of layout reuse (Blink goes to the
  line). Decision 2.
- The changed range is found by comparing, not carried from the mutation
  (Android, Godot). Decision 3. Blink compares too.
- Everything from the restart point to the end is done again; no re-sync
  with unchanged lines after an edit (Android splices). The case is an
  append.
- Blocks of lines, not lines or blobs, as the unit of drawing. Decision
  13.
- The balance limit has a knob; Chrome's has none. Decision 10.

## Decisions

1. **Four parts in one item** (Shape). Rejected: layout only, the item's
   title. It would take the tablet's append frame at 1 000 words from
   13.3 ms to about 10.5 ms.

2. **The unit of layout reuse is the paragraph: a stretch that ends at a
   hard break.** A mandatory break resets UAX #14, the breaker closes its
   line there, glue never crosses it, and nothing after it reaches back.
   Rejected: a line-level restart inside a paragraph (Blink). It needs
   the previous-line rule, a safe point to restart the segmenter from
   (UAX #14 looks back over spaces, combining marks, regional indicators
   and number runs with no fixed bound) and a diff of units; a second
   mechanism for one case. What stays: one paragraph with no hard break
   in it is prepared and broken whole on each change to it.

3. **The first changed character comes from a comparison in
   `prepare_owned`, not from the mutation.** `ParaKey` already holds the
   runs the cache was made from and already compares them on every call;
   it gains the answer "where". Rejected: an edit carried from JS (an
   `appendText` call): the renderer gets the whole new value and nothing
   else, so JS would have to compare, and a new native call would save
   only passes at memory-copy speed. Rejected: comparing at the write
   (`Span::set_text`, `sync_text`): several writes in one frame would
   compare several times, and a `Text`'s fields are written from several
   places, which is why the cache is checked by fingerprint.

4. **The restart point is the last paragraph that starts before the
   first changed byte**: the paragraph of the last unchanged character.
   At a paragraph boundary the text before the edit can change its
   segmentation (`"abc\r"` plus `"\n..."` joins into one break, and a
   UAX #14 rule can read what follows a position). The segmentation test
   holds this against the segmenter. A change at byte 0, a change of any
   other key field, or a last prepare that the shaper cut short, is a
   full prepare as today.

5. **Runs are compared as runs.** The first run that does not shape
   alike gives the offset: when only its text differs, the run's start
   plus the common prefix of the two texts (cut back to a character
   boundary); for any other difference (the node, an atom's box, float,
   clear, a shaping override) or a run added or removed, the run's
   start. Several children, styled spans, an interpolation in the middle
   and an atom whose box changed all restart at the right paragraph by
   one rule. A paint or underline change is not a difference (as today).

6. **The prepared pieces are a stack of paragraphs.** `OwnedCache` keeps,
   beside the pieces, one mark per paragraph: its first byte, its first
   piece, and the intrinsic widths of the text up to and including it
   (running maxima). A restart truncates pieces and marks and prepares
   from there. The text's intrinsic widths are the last mark's: O(1) per
   measure. The breaker's `Run`s live in a vector parallel to the pieces
   (and leave `ShapedRun`), so no measure and no layout collects them.

7. **A line layout stays across a content change and is taken up
   again.** Each `OwnedLayout` is marked stale from a paragraph (the
   minimum over the changes since it was last asked for) and re-broken
   from there when a caller asks for its width. A layout nobody asks for
   stays stale and costs nothing. Readers that scan the list by width
   (`hit_run`, `detached_bounds`) skip stale entries. Eviction at
   `MAX_CACHED_WIDTHS` takes a stale entry first, then the oldest.

8. **The breaker is resumable at a checkpoint.** `layout.rs` gains the
   breaker's state at a paragraph start as a value (`Checkpoint`: closed
   lines, placed runs, floats, exclusions, overflowing units, pen y,
   width and tallest line so far) and the breaker in a form that is fed
   a stretch of runs at a time, can take a checkpoint, rewind to one and
   finish. `Layout` keeps the float exclusions, and its tallest line's
   height (what `raster_box` and `painted_extent` fold over every line
   on every frame today). `layout`, `layout_wrap` and `break_lines` keep
   their results and run on the same breaker. A checkpoint is taken
   only where the lines before it cannot depend on what follows: at a
   paragraph start with the open line empty; with no float waiting for a
   line top; below the line cap (with `maxLines` N, only while fewer
   than N lines are closed). A truncated layout rewinds like any other.
   Alignment, justify and `textIndent` need nothing: they are per line
   and read the global line index, which the checkpoint restores.

9. **The grapheme re-split (`overflowWrap: "anywhere"`, the default) is
   done per paragraph.** `owned_layout` drives the breaker a paragraph at
   a time: feed the paragraph; when a unit of it overflowed, rewind to
   the paragraph's checkpoint, split those units, feed again. A layout
   with a split paragraph owns its pieces (a copy of the unsplit prefix,
   made once at its first split). Rejected: a full break for any layout
   that holds a split (one long URL in a log would make every later
   append linear again), and today's two whole passes applied to the
   tail ("the same lines as a full break" would get an exception).
   Visible change, accepted by the maintainer: with floats in the text,
   a unit wider than its line is judged where it lands after the splits
   of the paragraphs before it, not before them.

10. **`textWrap`.** `wrap` and `pretty` resume: `pretty` only moves a
    unit between the last two lines, and only when both are in the last
    paragraph, which is always broken again. **`balance` is bounded**: a
    text whose greedy break has more than `balanceMaxLines` lines keeps
    the greedy break. The default is `BALANCE_MAX_LINES = 6` in
    `layout.rs`, a named constant whose comment names Chrome's
    `kMaxLinesForBalance`. A text past the limit is a `wrap` text and
    resumes; a text within it is broken whole on a change, which is at
    most that many lines.
    The limit is behaviour, not an internal ceiling: it decides where
    lines break, an app sees that, and an app can want the other answer
    (a pull quote of nine lines). So by the API rule it gets a knob and
    an observable, where Chrome has neither:
    - the knob: `balanceMaxLines` on `<text>` and in `breakLines`'
      options (the same breaker): a positive integer or `Infinity` (no
      limit: today's behaviour, and the whole text is broken again on
      every change, the app's choice); `null` is the default; anything
      else throws a TypeError naming the accepted values;
    - the observable: the tree record of a `<text>` with
      `textWrap="balance"` carries `balanced: true | false` from its
      last layout (`/tree`, `get_render_tree`, `app.find`); for
      `breakLines` the result's `length` is the greedy line count, so
      `length > balanceMaxLines` says it.
    Rejected: an internal ceiling as in Chrome (a hidden policy).
    Rejected: a cap on the steps of the balance loop as well: within
    the line limit the loop is bounded by the units of the widest line,
    which the box bounds, not the text.
    The rules (the caps, the acceptance test, the limit) stay in
    `layout.rs` as functions both `layout_wrap` and the paragraph driver
    call.

11. **Width and style.** A new width is a full break at that width from
    the prepared pieces: arithmetic, no word lookup (0.03 ms per 1 000
    words on the desktop). A shrink-to-fit or anchored text whose width
    is its own max-content width gets a new width when its widest
    paragraph grows, and breaks whole then. A style change that shapes
    is a full prepare.

12. **Bidi.** The breaker is LTR-only today
    ([text-bidi](text-bidi.md)). Paragraph reuse fits UAX #9, which
    resolves levels per paragraph. One point for that item: U+2028, VT
    and FF end a line and not a bidi paragraph (they are not class B),
    so when levels arrive the paragraph marks are taken at class B
    breaks only. The mark is made in one place; a comment there says so.

13. **The glyph record is made, kept and drawn in blocks of lines.**
    A text's record is a list of blocks, block i holding lines
    `i * GLYPH_BLOCK_LINES` up to the next multiple
    (`GLYPH_BLOCK_LINES = 16`: a named constant; a screen shows two to
    four blocks, an append remakes at most one block more than it
    changed, and a text of up to 16 lines is one block and draws as
    today). A block holds one glyph run per paint, in first-use order
    within the block, each run with the bounds of its quads, made once
    with the run.
    - **Bounds made once.** anvil gains `GlyphRun` (the shared quads and
      their bounds, made together) and `draw_glyphs` takes it; the
      per-call fold in `record.rs` goes. The type carries the invariant
      that the bounds are of these quads.
    - **An append** keeps the blocks that end at or before the first
      re-broken line, by reference, and makes the rest. Everything else
      the record was made for must hold (width, scale, hinting, text
      rendering, atlas generation, the raster box origin, paints that
      are current or a recolor); else the record is remade whole, as
      today. The layout side is one pair on `OwnedLayout`: the
      generation of the record's last make and the count of lines
      unchanged since (lowered at each resume, set by the record when it
      is made). When the atlas generation moves during a make, the
      build remakes every block in the same call: the kept placements
      are into the old texture.
    - **A frame** draws the blocks whose bounds meet the walk's cull
      rect (`BuildContext::cull`, in the text's frame; a rect test per
      block, 200 tests for 16 000 words). Where the walk has no cull
      rect (inside a recording or a snapshot, which hold the whole
      subtree) every block is recorded, and the raster thread's walk
      rejects each block outside the clip by its bounds, one test per
      run instead of one per quad (`push_glyphs` does that test
      already). Underlines are drawn for the lines of the drawn blocks.
    - **Gradients.** A gradient paint is resolved once per text and
      paint against the text's box and shared by every block (the ramp
      table gives one row per shared gradient). A kept block takes the
      new one when the box changed; its quads do not depend on it. So a
      gradient text extends too.
    - **Visible change, small**: where ink of two paints overlaps
      across a block boundary, it composes in block order (the later
      block over the earlier), where today all of the first-used paint
      lies under all of the next. Within a block the order is as today.
      A text of one paint, and any text of up to 16 lines, is
      unchanged. `paintOps.draws` counts a run per paint per drawn
      block.
    Rejected: one run per paint, extended by a copy (the first plan). It
    fixes the append and leaves every frame passing every quad on both
    threads. Rejected: a run per line (Blink's unit) or per piece
    (Skia's): up to 16 times the ops for a cull that is at most 15
    lines finer. Rejected: culling quads on the UI thread per frame: it
    is the pass over every quad again. Rejected: the raster thread's
    reject alone, with no cull at record time: right inside recordings,
    but outside them it records an op per block of the whole text every
    frame.

14. **Observables.** `linesBroken` (lines the breaker closed in the
    rebuild, beside `measureCalls`) and `paintOps.glyphsPlaced` (glyphs
    whose quads the rebuild made, beside `textRasters`, which still
    counts a text any block of which was made). Names accepted by the
    maintainer. `wordHits` already shows the prepare.

15. **A final layout is keyed without the parent's height, unless the
    node reads it.** `LayoutContext::cache_get` and `cache_store` hand
    taffy's cache the input with `parent_size.height` cleared for a
    performing pass, when the node's own `size.height`, `min_size.height`
    and `max_size.height` are each `auto` or a length (a percentage, a
    calc or any other form keeps the height in the key). Why it is
    right: taffy's algorithms read the parent's size only to resolve the
    node's own padding and border (against the width) and its own size,
    minimum and maximum; and taffy's measure entries already ignore the
    parent's height. Effect: a child whose box did not change answers
    from its cache when its container grows; a sibling that is itself a
    container is not run again. Rejected in
    [layout-cache](../done/layout-cache.md) "for now" as more reasoning
    surface; the measurement and the reading of taffy above are that
    reasoning. Rejected: skipping the ancestors when a changed leaf
    measures the same (it helps two appends in three and leaves the
    worst frame as it is). Rejected: a fork or a patch of taffy: the
    cache is reached through a trait we implement.

16. **The node maps hash by one multiply.** Every map keyed by a node id
    in `RenderTree` and `LayoutContext` takes `rustc-hash`'s hasher
    (`=2.1.3`, the version the lock file holds: a crate edge to a crate
    in the tree, no new dependency). Node ids are the app's own
    counters, not input from outside, so the flooding resistance of
    SipHash buys nothing there. Rejected: a hasher of our own (a proven
    crate does it). Rejected: nodes in a slab or a slot map: the ids
    come from JS, and it is a change of the tree's storage for what one
    line gives half of.

17. **No knob and no tuning for parts A to C.** Their results are the
    results of a full break, a whole record and an uncached layout,
    checked by the tests; what is kept is a cache. The two tuning
    values are named constants: `BALANCE_MAX_LINES` (behaviour, with a
    knob) and `GLYPH_BLOCK_LINES` (cost only, internal).

18. **Public surface.** New: `balanceMaxLines` on `<text>` and in
    `BreakLinesOptions`; `balanced` in the tree record of a text;
    `linesBroken` and `paintOps.glyphsPlaced` in `get_stats`. Changed:
    `textWrap="balance"` past six lines breaks greedily;
    `paintOps.draws` for a long text. Crate surface: `Checkpoint` and
    the resumable breaker in alloy's `text::layout`, `GlyphRun` in
    anvil. The renderer in core and the rendertree's engine-free rule
    are untouched; the plugin gains one decoded prop and one option.

19. **What stays linear is written down** in core's AGENTS.md (Work step
    9).

20. **The out-of-view slowdown on the tablet is checked, not fixed
    here.** The device run reads which core sol-ui ran on and at what
    clock, in view and out (Measurement). If it is placement, the fix is
    a policy for the frame-building thread on sparse frames (ore's
    thread placement, lattice's choice), for every app and with a
    battery cost: unrelated to text, so a backlog item of its own,
    written from that read. After part A the same append is about a
    tenth of the work, which shrinks the effect and does not explain it.

## What stays linear after this

- A pass over the characters per change, at memory-copy speed: the
  string from JS, `Span::set_text`, `sync_text`, the key comparison (also
  on every measure, build and cull of the text) and the key's copy.
  About 6 KB per 1 000 words.
- The last paragraph: prepared and broken whole (decision 2).
- A new width, a shaping style change, a balanced text with
  `balanceMaxLines: Infinity`: the whole text.
- An edit in the middle: from its paragraph to the end.
- Per frame: one rect test per block of 16 lines, and inside a recording
  one bounds test per block on the raster thread.
- A container passes every direct child when one of them changes: all
  cache hits, about 0.35 us a child on the desktop after decisions 15
  and 16 (from 0.66 us in the probe; the tablet figure is the
  measurement's to give). Windowing a list of thousands is a component,
  not this item (open question 3).
- Inline atoms: each is measured and placed on every layout of its text.

## Work

Placement: scene and rendering code in alloy and anvil, the stats
plumbing in lattice, one prop and one option in flux's alloy plugin. No
OS code. GPU side: read `okf/notes/gpu-driver-faults.md`; part B adds no
pass, target, extension, shader or state. It records the glyph ops it
recorded before, fewer per frame outside recordings and more ops with
the same instances inside them, and the walk joins consecutive glyph
runs into the batches of today. The entries looked at, none of which the
change touches, each with the check that would show it:

- "ours, fbo, Adreno 610: a frame that leaves the window's framebuffer
  for a layer and comes back": no layer is added; a text in a layer
  draws as before. Check: the sweep on the tablet, missed presents and
  the look list.
- "ours, context, Adreno 610: a long pass trips a kernel GPU fault": the
  instances of a frame fall or stay. Check: `rendererInstancesPerFrame`.
- Open check "a draw from a nonzero first vertex, on Adreno": anvil
  draws from 0, unchanged.

The parts are stages: each leaves the tree green and measured, in this
order. C first, because it is independent and every later number sits
on it.

1. **Example and driver.** `packages/core/examples/text-stream.tsx` from
   the baseline's file (kept beside the baseline; it is the "before"
   example, with `seed`, `append`, `auto`, `mode`, `follow`, `scrollTo`,
   `pulse`, `state`), plus two commands: `wrap { value }` sets
   `textWrap` on the text, `sweep { px, frames }` scrolls by `px` a
   frame for `frames` frames from `onFrame`. Its line in
   `packages/core/examples/README.md`. `scripts/text-stream-bench.ts`:
   the baseline's four drivers (`measure.ts`, `timer.ts`, `rest.ts`,
   `pic.ts`) as one script with subcommands `append`, `timer`, `rest`,
   `sweep`, `picture`, port and client as arguments. The example uses
   existing API only, so it runs on the base commit.
2. **C.** `alloy/src/rendertree/layout/context.rs`: the keyed input
   (decision 15), one helper used by `cache_get` and `cache_store`.
   `alloy/Cargo.toml`: `rustc-hash = "=2.1.3"`; a `NodeMap` alias in the
   rendertree and every node-id-keyed map on it (decision 16).
3. **A, the breaker.** `alloy/src/rendertree/text/layout.rs`: the state
   the `Breaker` holds beside its borrows becomes a struct that lives
   across feeds; `Checkpoint`; rewind; `Layout::exclusions` and the
   tallest line; the pretty and balance rules as functions;
   `layout_capped` as "feed everything, finish"; `note_line_broken` in
   `close_line`. The file header says what is true now.
4. **A, the text.** `alloy/src/rendertree/text/shape.rs`:
   `ParaKey::first_difference` beside `matches`; the pieces as parallel
   vectors with one push and one truncate; the paragraph marks;
   `prepare_owned` as "restart at paragraph q"; `OwnedLayout` with its
   own pieces when split, its paragraph starts and checkpoints,
   `stale_from`, the kept-lines pair and `balanced`; `owned_layout` as
   the paragraph driver; eviction. `text/mod.rs`: `measure_owned` and
   `shaping_width` read the cached widths; readers of `runs[..].run`
   read the parallel vector; `hit_run` and `detached_bounds` skip stale
   layouts; `raster_box` and `painted_extent` read the tallest line.
5. **D.** `layout.rs`: `BALANCE_MAX_LINES`, the limit in the balance
   rule, `break_lines` with the limit. `text/mod.rs`:
   `Text::balance_max_lines` and its setter. `flux/src/alloy_plugins/
   properties/text.rs` (the prop), `tree.rs` (`breakLines`' option),
   `properties/read.rs` and the tree record (`balanced`).
   `packages/core/src/types.d.ts` (`TextProps`),
   `packages/flux-types/gui/rendertree.d.ts` (`BreakLinesOptions`, the
   record).
6. **B.** `anvil/src/glyphs.rs` (`GlyphRun`), `contract.rs`,
   `renderer/record.rs`, `renderer/ops.rs`, `renderer/walk.rs` (reads
   the run), the alloy renderer seam. `alloy/src/rendertree/text/
   mod.rs`: `TextRaster` as blocks; `line_runs` for a range of lines;
   `glyph_quads` per block; `record_glyphs` with the keep and the cull;
   the underlines per drawn block; `rasterize` on the same maker; the
   comments. `text/decoration.rs`: a line range.
7. `alloy/src/rendertree/counters.rs`: `lines_broken`, `glyphs_placed`.
   `lattice/src/stats.rs`, `stats_query.rs` (top level, `window.worst`,
   `paint_ops_json`). `packages/cli/src/mcp/main.ts` (the `get_stats`
   text: the two counters, `draws` per drawn block) and
   `packages/cli/agents/debugging.md` (the same, and `balanced` in the
   node record).
8. Tests (next section), written with each stage.
9. Docs. `packages/core/AGENTS.md`, the text bullets of the element
   model:

   > A `<text>` whose content changes is prepared, broken and drawn
   > again from the last paragraph that starts before the change (a
   > paragraph ends at a `\n`), and a long text draws only the lines
   > near the screen: appending to a long text costs its last paragraph
   > plus what was added. What still grows: one paragraph with no line
   > break in it is done whole on every change, a new width or a font
   > change breaks every line, and the whole string crosses from JS on
   > every change. Streamed or long content can also go in one `<text>`
   > per paragraph or block, a `<For>` over the blocks where only the
   > last one changes: nothing of a finished block is touched, and a
   > change costs a cache lookup per sibling block in the same
   > container, so keep that container to hundreds of blocks (one
   > container per message, not one for the whole history)
   > (examples/text-stream.tsx).
   >
   > `textWrap="balance"` is for a few lines: a text of more than
   > `balanceMaxLines` lines (default 6) breaks as `wrap`.

   `packages/core/agents/performance.md` rule 10: what a content change
   and a long text cost, and the per-sibling cost of a changing child.
   `packages/core/docs/text.md`: `balanceMaxLines` under `textWrap`, and
   a "Streamed text" section after "Long texts", in Simplified Technical
   English.
10. Measure (section below), write the numbers under Findings.
11. Close: `git mv` this file to `okf/done/`, cut the measurements to
    `okf/notes/` if they stand alone, regenerate the index.

Before staging: `bun scripts/audit.ts`, `cargo clippy -p alloy -p anvil
-p lattice -p flux`, `bun run sol check`, formatting. Never `make test`
or `cargo test --workspace` (GUARDRAILS 11).

## Tests

A bound that the old code passes checks nothing: write each counter
test first and see it fail on the unchanged code.

`alloy/src/tests/layout.rs` (part C):

- root > column > N leaves, the last one growing: the frame in which
  the column's height changes performs no sibling (`measure_calls`
  stays at what the changed leaf asks), and every box equals a tree
  laid out from nothing. The same with siblings that are containers:
  none of their children is asked.
- A sibling with a percentage height, minimum or maximum is performed
  again when the parent's height changes, and gets the new size.
- A child inserted at the end, at the start and in the middle; a child
  removed: boxes equal a fresh tree's.
- The existing layout tests pass unchanged on the new map type.

`alloy/src/tests/text_layout.rs` (the breaker, no fonts):

- A resumed break equals a full break, as `Layout` values. Seeded
  pseudo-random runs (an LCG in the test, no new crate): words, hard
  breaks, glued pieces, left and right floats, clears, mixed heights.
  For every paragraph k of an old list and a new list that share the
  runs before k: break the old one, resume to the new one from k,
  compare with the new one broken from nothing. Over the four
  alignments, widths from narrower than a word to wider than a
  paragraph, an indent extent, `maxLines` 0 and small with and without
  an ellipsis.
- No checkpoint while a float waits; none at or past the line cap; the
  text at exactly N lines that ends in a hard break, then more text.
- Balance: at the limit balanced, one line past it greedy, the limit
  set higher balanced again, no limit as today; `break_lines` the same.
- `lines_broken` counts the lines closed. The existing tests of
  `layout`, `layout_wrap` and `break_lines` pass unchanged.

`alloy/src/tests/text_append.rs` (new; a `Text` with
`tests::text_platform()`), each case compared with a fresh `Text` of the
final content (layout at each asked width, piece texts, marks,
intrinsic widths):

- An append to the last paragraph: `lines_broken` and `word_hits +
  word_shapes` are bounded by the last paragraph plus the addition.
- An append after a trailing newline; `"\r"` then `"\n"`; an append
  that adds paragraphs; a deletion at the end; an edit in a middle
  paragraph; an edit in the first paragraph.
- Segmentation: random texts over CR, LF, CRLF, NEL, U+2028, U+2029,
  space, NBSP, quotes of both kinds, hyphen, digits and punctuation,
  ideographs, regional indicators, combining marks and ZWJ; every split
  point as an append; the incremental pieces equal the fresh ones.
- Several runs: the difference in a later run, a run added, a run
  removed, a span's font size changed in the middle, an atom's box
  changed; a paint-only change keeps everything.
- Widths: a second cached width asked for only after two appends; the
  min-content and max-content measures after appends; a new width
  after appends; a font size change prepares whole.
- `overflowWrap`: a too-long unit in an early paragraph with appends
  later; a too-long unit arriving in the append; `normal` leaves it
  whole.
- `textWrap`: pretty over a run of appends, including one that starts a
  new paragraph after an adjusted one; balance growing across the limit
  by appends (balanced, then greedy and resumed), and with no limit.
- `maxLines` with an ellipsis: appends before the cap, across it and
  past it.
- `hit_run` and `detached_bounds` with a stale layout in the list.

`alloy/src/tests/text_raster.rs` (the `stand_in` stage; part B):

- A text of several blocks records a run per paint per block; a text
  of up to 16 lines records what it records today (the existing tests
  pass unchanged).
- An append: `glyphs_placed` is bounded by the changed blocks; the kept
  blocks are the same slices (by reference); the frame's runs equal, by
  value and in order, those of a fresh stage with the final text.
- The cull: with the text taller than the window, the frame records
  only the blocks that meet the window, and the union of what a sweep
  of scroll offsets records is every block; a frame at rest records
  the same runs by reference. Inside a Recording boundary every block
  is recorded, and anvil's `walk` yields the instances of the blocks in
  the clip only.
- Two paints, one first used in the appended lines; a color change in
  the same frame as an append; a gradient text after an append (one
  shared gradient, kept quads).
- A scale change, a text rendering change, a font reset before the
  append, and the atlas generation moving in the frame of an append:
  the record is remade whole (`glyphs_placed` is the text's) and equal.
- An underlined long text draws its underlines for the drawn blocks.

`anvil/src/tests/`: a `GlyphRun`'s bounds are the union of its quads;
a run outside the clip yields no instance.

`packages/core/tests/text-prepare.test.tsx` (where `breakLines` is
tested today): `balanceMaxLines` at its default, a number, `Infinity`
and a refused value. `cargo test -p flux --lib --features gui` for the
prop's decode.

`packages/core/tests/text-append.test.tsx` (app test, the path a real
host takes; in CI under `sol test --only app`): a long `<text>` in a
clipped view fed by a signal; after an append and `app.settle()`,
`app.stats({ windowFrames: 1 })` reads `linesBroken`, `wordHits` and
`paintOps.glyphsPlaced` far under the first frame's; the text's height
and captured pixels equal those of a second `<text>` mounted fresh with
the same string; captured pixels at several scroll offsets equal those
of the same text inside a `repaintBoundary` (the culled record against
the whole record); a seven-line `textWrap="balance"` text reads
`balanced: false` and with `balanceMaxLines={8}` reads `true`; a column
of blocks where the last grows a line reads `measureCalls` at the
changed block's own.

Run: `cargo test -p alloy --lib`, `cargo test -p anvil`, `cargo test -p
flux --lib --features gui`, `cargo test -p lattice --features go` if the
stats structs have tests, `bun run sol test`, `bun run sol check`.

## Measurement

Release builds only. Before: the baseline tables above (a074b078), plus
the cells the baseline did not take, taken on the same commit with the
extended example: `wrap balance` per append, and the sweep. After: the
finished change, and once after stage 2 alone (part C), so its share is
known.

Desktop (the measuring agent, Opus medium), `scripts/text-stream-bench.ts`
against `sol run packages/core/examples/text-stream.tsx --project --port
<N>` (or `--file` and curl when the repo root has a server), input muted:

1. `append`: modes one and blocks, 1 000, 4 000 and 16 000 words, in
   view and out, 20 appends each, `window.worst` of each frame:
   `layoutMs`, `paintMs`, `jsMs`, `measureCalls`, `wordHits`,
   `wordShapes`, `cacheGets`, `cacheHits`, `dirtiedNodes`,
   `paintOps.textRasters`, `linesBroken`, `paintOps.glyphsPlaced`,
   `paintOps.draws`; median and maximum; `worst.frame` moves by one.
2. `append` with `wrap balance`, mode one: the same cells.
3. `timer`: 1 000 words, 10 s: `frames`, `p50Ms`, `p95Ms`, `maxMs`,
   `slowFrames`, `missedPresents`.
4. `rest`: the pulse for 4 s at 1 000, 4 000 and 16 000 words: `frames`,
   UI `p50Ms`, `worst.paintMs`, `rendererInstancesPerFrame`,
   `rendererDrawCallsPerFrame`, `missedPresents`, the cadence hold and
   the frame work mean.
5. `sweep`: 16 000 words, mode one, 8 px a frame for 600 frames: the
   same figures as `rest`.
6. `picture`: (a) the text after 20 appends against a fresh mount of the
   same string, raw RGBA, 0 bytes differ; (b) raw snapshots of the
   viewport at ten scroll offsets through the 16 000-word text, against
   the same offsets on the "before" build, 0 bytes differ.

Measured (Findings, "Measurement"): desktop 1 000 words layout 0.29 ->
0.04 ms, paint 1.32 -> 0.29 ms, flat to 16 000 words (0.06 and 0.27 ms);
blocks' `measureCalls` maximum 203 -> 3, its layout per append 0.22 ->
0.15 ms on the desktop and 5.33 -> 4.96 ms on the tablet (not halved);
`rest` at 16 000 words like 1 000 words on both.

Tablet (SM-T500, the maintainer's device for this item): steps 1 to 6 with both builds, the picture
steps first. Then:

- The cadence at rest at 16 000 words: 240 frames in 4 s, hold 1, no
  missed presents (before: 135 frames, hold 2, 54 missed).
- Decision 20: during step 1, mode one, 1 000 words, in view and out,
  read the core sol-ui last ran on and that core's clock around each
  append (`/proc/<pid>/task/<tid>/stat` and
  `/sys/devices/system/cpu/cpu<n>/cpufreq/scaling_cur_freq` over adb),
  before and after.
- One look by the maintainer, at the end, with this list: on the
  16 000-word text, a slow drag and a fling from top to bottom and
  back: no band of lines missing or late at the top or bottom edge, no
  flicker where a block enters, the text the same after it rests; the
  timer running at the end of the text: the new words appear with no
  flash of the lines above.

Leave the device clean (GUARDRAILS 10).

## Done looks like

- An append to the end of a text costs about what its last paragraph
  costs in layout, and what its last 16-line glyph block costs in
  paint. When the width and the styles of the text before the change
  are the same, the lines before the restart paragraph keep their breaks
  and the blocks before it keep their glyph quads. Measured on the
  tablet at 1 000 words: paint 4.7 ms per append in one `<text>`, against
  1.7 ms with one `<text>` per paragraph, which remakes about 240 glyphs
  where a block remakes about 860. Accepted by the maintainer.
- A frame draws the lines of a long text that are near the screen, on
  both threads; the tablet holds 60 frames a second at rest with a
  16 000-word text in view.
- With one `<text>` per block, a frame in which the container's height
  changes measures the changed block only (`measureCalls` at most 3 at
  203 blocks, from 203). The layout per sibling block went from 1.1 to
  0.7 us on the desktop and from 26 to 24 us on the tablet; the plan
  expected half, and the maintainer accepted the measured figures.
- A balanced text of more than `balanceMaxLines` lines breaks greedily;
  the limit has its knob and its observable.
- The example and the driver are in the tree; `layoutMs` and `paintMs`
  per append frame, the rest and sweep figures, before and after,
  release, on the desktop and on the SM-T500, are under Findings, with
  the picture checks and the look.
- The tests above pass: an append re-breaks only from the changed
  paragraph and gives the same lines and the same glyph runs as a full
  break; a culled record draws what a whole record draws.
- Core's AGENTS.md says what stays linear and how to stream content.
- `bun scripts/audit.ts` clean, clippy with no new warning on the
  crates touched, the item in `okf/done/` and the index regenerated.

## Size

The item is now four parts over alloy, anvil, lattice, flux and core,
with one review. GUARDRAILS does not ask for a split (the parts are
findings of the item), and the plan does not split it. It stages it: C,
A, D, B, each stage green, tested and measured before the next, so a
review can read stage by stage. If the review rounds stop converging,
the lines to split along are the stages: C stands alone (it touches no
text code and helps every scroller), D stands alone after A's breaker
work, B needs A only for the count of kept lines.

## Answered questions

1. **The SM-T500 for the measurement:** given, and used for the before
   and after runs and the look.
2. **`balanceMaxLines` and `balanced`:** accepted as written.
3. **Thousands of blocks stay linear per change** after part C, at about
   0.7 us per sibling block on the desktop and 24 us on the tablet.
   Windowing would be a new component; it is decided separately. The
   AGENTS bullet gives the bound.
4. **The out-of-view slowdown:** confirmed as placement on the little
   cores (Findings, "Core and clock"). This item no longer feels it. A
   placement policy for the frame-building thread is every app's sparse
   frame, not text; it is a line in `okf/ideas.md`, low priority.
5. **The float, indent and split ordering change** and **the two plan
   figures not reached** (paint per block, the cost per sibling):
   accepted by the maintainer.

## Findings

(Appended during the work.)

### Implementation (2026-12-21)

Stages C, A, D and B are in, in that order, each green before the next;
the measurement (Work step 10) is below; the close is still to do. What the
code does where the plan left a choice:

- The pretty rule re-breaks from the latest checkpoint at or before the
  line above the last (the first paragraph's always qualifies), not only
  when both lines are in the last paragraph: the result is the full capped
  break in every case, and the cost is the last paragraph in the case the
  plan names. A taken candidate clears the checkpoints after that point; a
  refused one is fed again greedily from it.
- The overflow re-split (decision 9) judges a unit where it lands after
  the splits of the paragraphs before it. Beside floats, a `textIndent`
  can also change that (a hanging indent narrows the lines after the
  first): the same accepted family of change.
- A refused `balanceMaxLines` on an element is a TypeError: the binding
  checks the value in `setProperty` before the property path (as
  `timeScale` does), since the property path throws plain Errors. The rule
  and its words are alloy's (`layout::balance_max_lines_of`,
  `BALANCE_MAX_LINES_RULE`), shared with `breakLines`.
- `properties/read.rs` reads no wrap prop back today (not `textWrap`
  either), so `balanceMaxLines` is not read back; `balanced` is in the node
  record (`flux/src/alloy_plugins/inspect.rs`), from the text's last
  layout: the layout pass's at the box's content width
  (`Text::note_box_width`), so an undrawn text reads it too, or a
  detached text's build. On another kind `balanceMaxLines` is an unknown
  property, as every text-only prop is there.
- A block is culled by its glyphs' ink alone. Underlines choose their
  lines themselves (`decoration::lines_in_view`, from the underlines'
  reach below the baseline), since an underline reaches below the ink: a
  culled record draws what a whole record draws at every half pixel of
  scroll.
- What a line draws joined is a fact of its pieces: a piece made by the
  grapheme re-split (`ShapedRun::split`) joins nothing, the other pieces
  join as in any text. A layout drops its own pieces when it is broken
  again from the paragraph of its first split or before.
- A text whose lines all go (an empty text) keeps its last record but
  draws nothing, as before: the raster box is empty and the build stops
  before the record.

### Measurement (2026-12-21)

Release builds. Before: 271dde41 plus the example and the bench script.
After: the staged change. Desktop: Linux, window 1280 x 720. Tablet:
SM-T500 over `adb reverse`, window 1333 x 728, GPU thermal zone between
23.6 and 30.2 C for every row (rule: below 35 C). One `append 3` per
frame, 20 appends, median / max. "B" is before, "A" is after. The stage C
share alone (a build after stage 2 only) was not measured.

Append, mode one, `textWrap="wrap"`: `layoutMs` and `paintMs`.

| words | view | desktop layout B -> A | desktop paint B -> A | tablet layout B -> A | tablet paint B -> A |
|---|---|---|---|---|---|
| 1 000 | in | 0.29 / 0.49 -> 0.04 / 0.13 | 1.32 / 1.98 -> 0.29 / 0.41 | 5.20 / 7.95 -> 0.72 / 1.38 | 18.03 / 23.69 -> 4.70 / 6.85 |
| 1 000 | out | 0.26 / 0.35 -> 0.04 / 0.10 | 0.01 -> 0.01 | 7.82 / 9.63 -> 0.97 / 1.35 | 0.25 -> 0.22 |
| 4 000 | in | 0.85 / 1.11 -> 0.05 / 0.09 | 4.43 / 4.93 -> 0.22 / 0.30 | 8.21 / 30.55 -> 1.15 / 1.64 | 33.52 / 46.32 -> 4.05 / 5.30 |
| 4 000 | out | 0.79 / 1.01 -> 0.04 / 0.08 | 0.01 -> 0.01 | 20.84 / 28.27 -> 0.96 / 1.54 | 0.28 -> 0.23 |
| 16 000 | in | 2.62 / 2.72 -> 0.06 / 0.08 | 20.79 / 21.31 -> 0.27 / 0.43 | 29.25 / 31.86 -> 1.97 / 2.74 | 80.65 / 83.44 -> 5.48 / 6.35 |
| 16 000 | out | 2.77 / 3.31 -> 0.06 / 0.11 | 0.02 -> 0.01 | 32.16 / 68.34 -> 2.42 / 3.26 | 0.32 -> 0.45 |

The counters after, the same on both devices: `linesBroken` 6 / 10 at
1 000 words, 4.5 / 8 at 4 000, 4 / 7 at 16 000; `glyphsPlaced` 858 / 981,
591 / 751, 746 / 884 in view (one or two blocks of 16 lines), 0 out of
view; `wordHits` 17 893 -> 53 at 16 000 words in view; `draws` 2 -> 4 in
view; `cacheGets` 22 / 25 -> 22 / 22; `measureCalls` 3 / 3 before and
after.

Append, mode one, `textWrap="balance"`: `layoutMs` (paint as with wrap).

| words | view | desktop B -> A | tablet B -> A |
|---|---|---|---|
| 1 000 | in | 0.38 / 0.55 -> 0.04 / 0.06 | 9.66 / 14.48 -> 0.86 / 1.57 |
| 1 000 | out | 0.37 / 0.50 -> 0.05 / 0.07 | 11.83 / 15.18 -> 0.97 / 1.68 |
| 4 000 | in | 1.21 / 1.79 -> 0.04 / 0.05 | 12.73 / 38.36 -> 1.06 / 1.49 |
| 4 000 | out | 1.19 / 1.31 -> 0.04 / 0.07 | 29.35 / 41.32 -> 1.10 / 1.65 |
| 16 000 | in | 5.88 / 6.02 -> 0.07 / 0.10 | 57.97 / 62.66 -> 2.00 / 2.73 |
| 16 000 | out | 6.07 / 6.75 -> 0.06 / 0.10 | 57.68 / 63.91 -> 2.35 / 3.26 |

Append, mode blocks: `layoutMs`, `paintMs` and `measureCalls`, in view
(out of view the layout is the same).

| words | desktop layout B -> A | desktop paint B -> A | tablet layout B -> A | tablet paint B -> A | measureCalls B -> A |
|---|---|---|---|---|---|
| 1 000 | 0.06 / 0.08 -> 0.05 / 0.09 | 0.11 / 0.15 -> 0.10 / 0.15 | 1.03 / 1.77 -> 0.96 / 1.71 | 1.17 / 3.33 -> 1.71 / 3.26 | 3 / 18 -> 3 / 6 |
| 4 000 | 0.08 / 0.15 -> 0.07 / 0.11 | 0.10 / 0.18 -> 0.10 / 0.13 | 2.16 / 3.92 -> 1.80 / 2.54 | 2.64 / 3.66 -> 2.41 / 3.75 | 3 / 53 -> 3 / 3 |
| 16 000 | 0.22 / 0.45 -> 0.15 / 0.20 | 0.23 / 0.33 -> 0.15 / 0.25 | 5.33 / 10.84 -> 4.96 / 7.04 | 5.85 / 15.99 -> 6.03 / 8.09 | 3 / 203 -> 3 / 3 |

`cacheGets` stays 1 429 at 203 blocks: the column still asks every child.
The append's layout over 203 blocks, per block: about 0.7 us on the
desktop and 24 us on the tablet after (from 1.1 and 26 us), not the half
the plan expected.

Timer (1 000 words, 3 words per 500 ms, 10 s, 19 frames): desktop mode one
p50 1.92 -> 0.58 ms, max 2.31 -> 0.88 ms; blocks 0.54 -> 0.43 ms. Tablet
mode one p50 33.12 -> 8.43 ms, p95 37.68 -> 10.22 ms, slow frames 19 -> 0;
blocks p50 7.13 -> 6.17 ms. No missed presents in any run.

Rest (mode one, text in view, the pulse repaints every frame, 4 s) and the
sweep (16 000 words, 8 px a frame, 600 frames). Instances per frame are
the same before and after (1 277, 1 347, 1 302; sweep about 1 340), 2 draw
calls.

| device | run | frames B -> A | UI p50 B -> A | worst paint B -> A | missed B -> A | hold B -> A | frame work mean B -> A |
|---|---|---|---|---|---|---|---|
| desktop | rest 1 000 | 240 -> 239 | 0.10 -> 0.09 | 0.04 -> 0.02 | 0 -> 0 | 1 -> 1 | - |
| desktop | rest 16 000 | 239 -> 240 | 0.31 -> 0.22 | 0.26 -> 0.07 | 0 -> 0 | 1 -> 1 | - |
| desktop | sweep | 600 -> 598 | 0.32 -> 0.12 | 0.30 -> 0.05 | 0 -> 0 | 1 -> 1 | - |
| tablet | rest 1 000 | 240 -> 240 | 1.68 -> 1.43 | 1.80 -> 0.25 | 0 -> 0 | 1 -> 1 | 18.2 -> 17.3 |
| tablet | rest 4 000 | 240 -> 240 | 1.97 -> 1.50 | 1.07 -> 0.26 | 0 -> 0 | 1 -> 1 | 19.5 -> 17.3 |
| tablet | rest 16 000 | 111 -> 240 | 4.93 -> 1.74 | 6.76 -> 0.44 | 2 -> 0 | 2 -> 1 | 29.5 -> 17.4 |
| tablet | sweep | 292 -> 598 | 4.94 -> 1.74 | 6.14 -> 0.46 | 14 -> 1 | 2 -> 1 | 32.7 -> 18.8 |

(The desktop frame work mean includes the wait for the swap and is not
comparable between runs.)

Picture checks:

- (a) Appended against fresh, raw RGBA of the bottom 600 px: desktop 0
  bytes differ before and after. Tablet: 0 in the warm runs of both
  builds; a run started cold right after a launch differs by 1 595 to
  1 802 bytes after and by 1 721 bytes before, every value within 2 of
  255. The same run-to-run noise in both builds.
- (b) The viewport at ten offsets through 16 000 words, after against
  before. Desktop: 7 offsets byte-equal; 3 (offsets 3, 6 and 8) differ in
  two lines each, where before moves a short word at the right edge of a
  paragraph's line to the next line and after keeps it. The paragraph of
  offset 3 laid out alone breaks as after does on both builds (identical
  PNGs): before's break of the long text depended on where the paragraph
  sat in it, after breaks each paragraph as it breaks alone. Tablet: no
  line differs; every offset differs by 2 000 to 2 500 pixels with values
  within 2, the same as before against before over two cold launches
  (2 300 to 2 700 pixels); warm runs of after repeat byte for byte.
- Frame counters: 240 frames in 4 s at rest on the tablet at every length
  after (60 Hz), no missed present.

Core and clock (decision 20), read on the tablet. Clusters: cpu0 to cpu3
little (`cpu_capacity` 572, up to 1.80 GHz), cpu4 to cpu7 big (1 024, up to
2.02 GHz). The UI thread (named "Thread-4", nice -4; there is no thread
named sol-ui) was sampled on the device every 30 ms during the mode one
appends (`schedstat` for whether it ran, `stat` field 39 for the CPU, that
CPU's `scaling_cur_freq`). Share of its CPU time on the big cores:

| words | view | before | after |
|---|---|---|---|
| 1 000 | in | 33 % | 20 % |
| 1 000 | out | 0 % | 0 % |
| 4 000 | in | 82 % | 3 % |
| 4 000 | out | 4 % | 4 % |

Out of view the append's work ran on the little cores, mostly at their top
clock while sampled; in view the frame was long enough (15 to 40 ms with
the paint) to be moved to a big core. So the out-of-view slowdown is
placement on a slow core. The sampler loads the little cluster itself, and
the sampled runs were faster than the plain ones (before, 1 000 words out:
3.12 ms sampled, 7.82 ms plain), so a lower clock in the plain runs is
likely as well but was not read. After, the append is short in both views
and stays on the little cores: 0.72 ms in view against 0.97 ms out
(sampled 0.45 against 0.47).
