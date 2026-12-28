---
title: taffy sizes an item of an auto-width column at the available width
description: In a flex column with no definite width, a stretched item gets its height at the width that is available to the column, not at the width that the column ends up with. An item whose text takes no part in the column's width (a flex basis of 0) is then too short for its text, which overflows.
project: taffy (github.com/DioxusLabs/taffy)
versions: taffy 0.17.0 (the tree's pin; src/compute/flexbox.rs, determine_flex_base_size); other versions not checked
status: unfiled
link:
created: 2026-12-27
---

# taffy: an item of an auto-width column gets its height at the wrong width

Found 2026-12-27 through a text field in a column that is as wide as its
label ([rich-text-lists](../done/rich-text-lists.md)). Three searches of the
upstream issues found no report of it; that is not a full search.

## The fault

`determine_flex_base_size` finds the main size (here the height) of each item
of a column. A stretched item with no width gets a known width for that:

    if child.align_self == AlignSelf::STRETCH && ... && ckd.cross(dir).is_none() {
        ckd.set_cross(dir, cross_axis_available_space.into_option());

When the column has no definite width, `cross_axis_available_space` is what
the column's parent offers. The column's own width is found later (step 15,
`determine_container_cross_size`), from the widths of its items. The items
are then stretched to it, and their heights stay the ones of the offered
width. A browser finds the shrink-to-fit width of the column first, and sizes
the items in it.

## Smallest case here

    <view flexDirection="column" alignItems="flex-start" width={600}>
      <view flexDirection="column">
        <text>label</text>
        <view flexDirection="row">
          <view flexDirection="column" flexGrow={1} flexBasis={0} minWidth={0}>
            <text>one two three four five six seven eight nine ten</text>
          </view>
        </view>
      </view>
    </view>

The inner column is as wide as the label, 45.1 px. Its text wraps in that
width and is 326.9 px tall. The column is 54.5 px tall: the label and one line
of text. With `width={40}` on the column it is 408.6 px tall and holds its
text.

A text that is an item itself does not show it: its longest line is then the
width of the column.

## What works

Give the column a width, or let it stretch.

## What a fix does

Find the fit-content width of the column first when it has none, and size the
items at that width. It costs a second measurement of the items of such a
column, so it needs a benchmark.
