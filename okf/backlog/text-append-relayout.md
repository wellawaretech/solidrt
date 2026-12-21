---
title: Appending to a long text re-breaks every line
description: A content change to one long <text> breaks the whole text into lines again, so streamed text (a chat answer, a log, live captions) grows its layout cost with the length of the text, not with what was appended, and drops frames on phones; re-break from the first changed paragraph and reuse the lines before it.
created: 2026-12-21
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

## Done looks like

- An append to the end of a text costs about what the changed lines cost.
  When the width and the styles of the text before the change are the
  same, the lines before the first changed paragraph keep their breaks.
- A from-scratch repro (an example or a test app: one long `<text>` in a
  scroll view, a timer that appends) with `layoutMs` per frame read from
  `get_stats`, before and after, release build, on desktop and one Android
  device.
- An alloy test that an append re-breaks only from the changed paragraph
  and gives the same lines as a full break.
- If a part of the cost stays linear in the length (a measure pass on the
  whole node), core's AGENTS.md text section says so, and says that
  streamed content goes in one text per paragraph or block.

## Involves

- `alloy/src/rendertree/text/layout.rs`: `layout_wrap` and `break_lines`.
  A text's line-break result kept with the width and styles it was made
  for, and on a content change a re-break from the start of the paragraph
  of the first changed character onward. Hard breaks bound a paragraph,
  so the lines before it cannot change.
- Find first what else the layout pass does for the text on a change. The
  slow frames show more layout-cache misses than one text node explains,
  so the measure calls (min and max intrinsic width, the scroll content
  size) can be a part of the cost too.
- Related, separate: [text-multi-child-replacement](text-multi-child-replacement.md)
  (a whole text node replaced on an interpolation update).
