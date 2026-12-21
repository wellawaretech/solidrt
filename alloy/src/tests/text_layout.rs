use crate::rendertree::text::layout::{
  break_lines, layout, layout_wrap, max_intrinsic_width, min_intrinsic_width, segments, Align, BreakInput, Checkpoint,
  Clear, Layout, LineBreaker, LineCursor, LineExtent, PlacedRun, Run, RunMetrics, Side, Wrap, BALANCE_MAX_LINES,
};

fn full(width: f32) -> impl Fn(LineCursor) -> Vec<LineExtent> {
  move |_| vec![LineExtent::full(width)]
}

fn word(advance: f32, ink: f32) -> Run {
  Run {
    metrics: RunMetrics { advance, ink_width: ink, ascent: 8.0, descent: 2.0 },
    hard_break: false,
    glue: false,
    float: None,
    clear: None,
  }
}

fn glued(advance: f32, ink: f32) -> Run {
  Run { glue: true, ..word(advance, ink) }
}

fn hard(advance: f32, ink: f32) -> Run {
  Run { hard_break: true, ..word(advance, ink) }
}

#[test]
fn segments_keep_trailing_whitespace_and_flag_hard_breaks() {
  let text = "Hello world\nfoo";
  let segs = segments(text);
  let parts: Vec<(&str, bool)> = segs.iter().map(|s| (&text[s.start..s.end], s.hard_break)).collect();
  assert_eq!(parts, vec![("Hello ", false), ("world\n", true), ("foo", false)]);
}

// A text ending in a break character has a hard-broken last segment - the
// blank line after it is real, and an editor sits its caret there - whatever
// the break character; a text ending in a word does not.
#[test]
fn segments_flag_a_trailing_break() {
  let flags = |text: &str| segments(text).iter().map(|s| (s.end, s.hard_break)).collect::<Vec<_>>();
  assert_eq!(flags("abc"), vec![(3, false)]);
  assert_eq!(flags("abc\n"), vec![(4, true)]);
  assert_eq!(flags("abc\n\n"), vec![(4, true), (5, true)]);
  assert_eq!(flags("abc\r\n"), vec![(5, true)]);
  assert_eq!(flags("abc\u{2029}"), vec![(6, true)]);
  assert_eq!(flags("abc\u{85}"), vec![(5, true)]);
  assert_eq!(flags("\n"), vec![(1, true)]);
}

#[test]
fn segments_split_between_ideographs() {
  let text = "\u{4f60}\u{597d}";
  assert_eq!(segments(text).len(), 2);
  assert!(segments("").is_empty());
}

#[test]
fn greedy_breaks_on_ink_not_advance() {
  // Three words of ink 10 with a 2px gap: two fit in 22 only because the
  // trailing gap of the second hangs past the edge.
  let runs = [word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(22.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.runs[1].x, 12.0);
  assert_eq!(l.runs[2].x, 0.0);
  assert_eq!(l.runs[2].y, 10.0);
  assert_eq!(l.width, 22.0);
  assert_eq!(l.height, 20.0);
}

#[test]
fn hard_break_ends_line_and_max_lines_caps() {
  let runs = [hard(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(100.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.runs[1].y, 10.0);
  let capped = layout(&runs, &full(100.0), Align::Left, 1, None);
  assert_eq!(capped.lines.len(), 1);
  assert_eq!(capped.runs.len(), 1);
}

// The trailing hard break of "abc\n" closes the line it ends and nothing
// more: a plain text stays one line tall (the editor adds the blank caret
// line itself), and a capped layout is not truncated by it.
#[test]
fn trailing_hard_break_adds_no_line() {
  let runs = [hard(12.0, 10.0)];
  let l = layout(&runs, &full(100.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 1);
  assert_eq!(l.height, 10.0);
  assert!(!l.truncated);
  let capped = layout(&runs, &full(100.0), Align::Left, 1, None);
  assert_eq!(capped.lines.len(), 1);
  assert!(!capped.truncated);
  assert_eq!(max_intrinsic_width(&runs), 10.0);
}

#[test]
fn oversized_run_gets_its_own_line() {
  let runs = [word(5.0, 4.0), word(50.0, 50.0), word(5.0, 4.0)];
  let l = layout(&runs, &full(20.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 3);
}

#[test]
fn baseline_alignment_and_right_align() {
  let tall =
    Run { metrics: RunMetrics { advance: 10.0, ink_width: 10.0, ascent: 16.0, descent: 4.0 }, ..word(0.0, 0.0) };
  let runs = [word(10.0, 10.0), tall];
  let l = layout(&runs, &full(40.0), Align::Right, 0, None);
  assert_eq!(l.lines[0].height, 20.0);
  // Small run's top drops so its baseline meets the tall run's.
  assert_eq!(l.runs[0].y, 8.0);
  assert_eq!(l.runs[1].y, 0.0);
  assert_eq!(l.runs[0].x, 20.0);
}

// An inline atom is all ascent; text beside it descends below the
// baseline. The line box holds both: the atom's ascent plus the text's
// descent, not the taller of the two alone, so the next line starts below
// the descenders.
#[test]
fn line_box_is_highest_ascent_plus_deepest_descent() {
  let atom =
    Run { metrics: RunMetrics { advance: 20.0, ink_width: 20.0, ascent: 20.0, descent: 0.0 }, ..word(0.0, 0.0) };
  let text =
    Run { metrics: RunMetrics { advance: 10.0, ink_width: 10.0, ascent: 13.0, descent: 4.0 }, ..word(0.0, 0.0) };
  let runs = [atom, Run { hard_break: true, ..text }, text];
  let l = layout(&runs, &full(100.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.lines[0].ascent, 20.0);
  assert_eq!(l.lines[0].height, 24.0);
  assert_eq!(l.runs[1].y + text.metrics.ascent + text.metrics.descent, 24.0, "the text's bottom is the line's");
  assert_eq!(l.lines[1].y, 24.0, "the next line starts below the descenders");
  assert_eq!(l.height, 24.0 + 17.0);
}

// The ellipsis line's box follows the same rule over what stays on it.
#[test]
fn ellipsis_line_box_keeps_the_deepest_descent() {
  let deep =
    Run { metrics: RunMetrics { advance: 10.0, ink_width: 10.0, ascent: 6.0, descent: 6.0 }, ..word(0.0, 0.0) };
  let runs = [word(10.0, 10.0), deep, word(10.0, 10.0), word(10.0, 10.0)];
  let ellipsis = RunMetrics { advance: 5.0, ink_width: 5.0, ascent: 8.0, descent: 2.0 };
  let l = layout(&runs, &full(28.0), Align::Left, 1, Some(ellipsis));
  assert!(l.truncated);
  assert_eq!(l.lines[0].ascent, 8.0);
  assert_eq!(l.lines[0].height, 14.0);
}

// break_lines is the breaker on a plain column: the same lines as
// `layout`, as run ranges with each line's box and ink width.
#[test]
fn break_lines_reports_the_breakers_lines() {
  let runs = [word(10.0, 8.0), word(10.0, 8.0), hard(10.0, 8.0), word(10.0, 8.0), glued(10.0, 8.0)];
  let lines = break_lines(&runs, 25.0, Wrap::Wrap, Some(BALANCE_MAX_LINES));
  let ranges: Vec<_> = lines.iter().map(|l| (l.first, l.end)).collect();
  assert_eq!(ranges, vec![(0, 2), (2, 3), (3, 5)]);
  assert_eq!(lines[0].width, 18.0, "the last unit's ink, not its advance");
  assert!(!lines[0].hard_break);
  assert!(lines[1].hard_break);
  assert_eq!(lines[1].y, 10.0);
  assert_eq!((lines[2].ascent, lines[2].height), (8.0, 10.0));
  // The glued pair is one unit: its ink is the first piece's advance plus
  // the second's ink.
  assert_eq!(lines[2].width, 18.0);
}

#[test]
fn break_lines_at_infinity_breaks_at_hard_breaks_only() {
  let runs = [word(10.0, 8.0), hard(10.0, 8.0), word(10.0, 8.0), word(10.0, 8.0)];
  let lines = break_lines(&runs, f32::INFINITY, Wrap::Wrap, Some(BALANCE_MAX_LINES));
  let ranges: Vec<_> = lines.iter().map(|l| (l.first, l.end)).collect();
  assert_eq!(ranges, vec![(0, 2), (2, 4)]);
  assert!(break_lines(&[], 100.0, Wrap::Wrap, Some(BALANCE_MAX_LINES)).is_empty());
}

#[test]
fn break_lines_balances_like_a_text() {
  let runs: Vec<Run> = (0..5).map(|_| word(10.0, 8.0)).collect();
  let greedy = break_lines(&runs, 40.0, Wrap::Wrap, Some(BALANCE_MAX_LINES));
  let balanced = break_lines(&runs, 40.0, Wrap::Balance, Some(BALANCE_MAX_LINES));
  assert_eq!(greedy.iter().map(|l| l.end - l.first).collect::<Vec<_>>(), vec![4, 1]);
  assert_eq!(balanced.iter().map(|l| l.end - l.first).collect::<Vec<_>>(), vec![3, 2]);
}

#[test]
fn intrinsic_widths() {
  let runs = [word(12.0, 10.0), hard(12.0, 10.0), word(30.0, 30.0)];
  assert_eq!(max_intrinsic_width(&runs), 30.0);
  assert_eq!(min_intrinsic_width(&runs), 30.0);
  let one_line = [word(12.0, 10.0), word(12.0, 10.0)];
  assert_eq!(max_intrinsic_width(&one_line), 22.0);
}

#[test]
fn glued_pieces_break_as_one_unit() {
  // "foo" + "," (glued) + "bar": the unit foo, is 14 wide; at 20 the second
  // unit must wrap even though "foo" alone would leave room for "bar"'s ink.
  let runs = [word(10.0, 10.0), glued(6.0, 4.0), word(10.0, 8.0)];
  let l = layout(&runs, &full(20.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.runs[1].x, 10.0);
  assert_eq!(l.runs[2].y, 10.0);
  // A glued piece never starts a line, even when its own ink does not fit.
  let runs = [word(10.0, 10.0), glued(20.0, 20.0)];
  let l = layout(&runs, &full(12.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 1);
  assert_eq!(min_intrinsic_width(&runs), 30.0);
}

#[test]
fn justify_spreads_slack_over_wrapped_lines_only() {
  // Two lines of two units each; the first wraps (justified), the second is
  // last (left).
  let runs = [word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(30.0), Align::Justify, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.runs[0].x, 0.0);
  assert_eq!(l.runs[1].x, 20.0);
  assert_eq!(l.lines[0].segments[0].ink, 30.0);
  assert_eq!(l.runs[2].x, 0.0);
  assert_eq!(l.runs[3].x, 12.0);
  // A glued piece moves with its unit, it does not open a gap.
  let runs = [word(10.0, 10.0), glued(2.0, 2.0), word(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(30.0), Align::Justify, 0, None);
  assert_eq!(l.runs[1].x, 10.0);
  assert_eq!(l.runs[2].x, 20.0);
}

#[test]
fn max_lines_truncates_and_ellipsis_trims_last_line() {
  let ell = RunMetrics { advance: 6.0, ink_width: 6.0, ascent: 8.0, descent: 2.0 };
  let runs = [word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0)];
  // Two units per line at 22; capped at one line, "w w" + ellipsis needs 28.
  let l = layout(&runs, &full(22.0), Align::Left, 1, Some(ell));
  assert!(l.truncated);
  assert_eq!(l.runs.len(), 1);
  assert_eq!(l.ellipsis, Some((10.0, 0.0)));
  assert_eq!(l.lines[0].segments[0].ink, 16.0);
  // Right-aligned: the trimmed line plus ellipsis moves as one.
  let l = layout(&runs, &full(22.0), Align::Right, 1, Some(ell));
  assert_eq!(l.runs[0].x, 6.0);
  assert_eq!(l.ellipsis, Some((16.0, 0.0)));
  // Without an ellipsis the line is simply cut.
  let l = layout(&runs, &full(22.0), Align::Left, 1, None);
  assert!(l.truncated);
  assert_eq!(l.runs.len(), 2);
  assert_eq!(l.ellipsis, None);
  // Everything fits: not truncated, no ellipsis.
  let l = layout(&runs, &full(100.0), Align::Left, 1, Some(ell));
  assert!(!l.truncated);
  assert_eq!(l.ellipsis, None);
  // A hard break at the cap with more text after it truncates too.
  let runs = [hard(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(100.0), Align::Left, 1, Some(ell));
  assert!(l.truncated);
  assert_eq!(l.ellipsis, Some((10.0, 0.0)));
}

#[test]
fn oversized_units_are_reported() {
  let runs = [word(5.0, 4.0), word(50.0, 50.0), glued(3.0, 3.0), word(5.0, 4.0)];
  let l = layout(&runs, &full(20.0), Align::Left, 0, None);
  assert_eq!(l.overflowing, vec![1]);
  let l = layout(&runs, &full(60.0), Align::Left, 0, None);
  assert!(l.overflowing.is_empty());
}

#[test]
fn per_line_extent_shifts_and_narrows_lines() {
  // First line indented by 5 (width 25); the rest use the full 34. Ink 10,
  // gap 2: two units fit the indented line (22 <= 25), three the full one.
  let runs = [word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0)];
  let asked = std::cell::RefCell::new(Vec::new());
  let extent = |c: LineCursor| {
    asked.borrow_mut().push((c.index, c.y, c.height));
    if c.index == 0 {
      vec![LineExtent { x: 5.0, width: 25.0 }]
    } else {
      vec![LineExtent::full(34.0)]
    }
  };
  let l = layout(&runs, &extent, Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.lines[0].segments[0].x, 5.0);
  assert_eq!(l.runs[0].x, 5.0);
  assert_eq!(l.runs[1].x, 17.0);
  assert_eq!(l.runs[2].x, 0.0);
  assert_eq!(l.runs[4].x, 24.0);
  assert_eq!(l.width, 34.0);
  // Asked once per line, at the line's top, with the opening run's height.
  assert_eq!(*asked.borrow(), vec![(0, 0.0, 10.0), (1, 10.0, 10.0)]);
  // Alignment works inside the line's extent: right-aligned, the indented
  // line's last ink ends at 30 and the full line's at 34.
  let l = layout(&runs, &extent, Align::Right, 0, None);
  assert_eq!(l.runs[1].x + 10.0, 30.0);
  assert_eq!(l.runs[4].x + 10.0, 34.0);
}

#[test]
fn segments_split_a_line_around_an_exclusion() {
  // Line 0 is cut in two around a box at 24..40: segments 0..24 and 40..64.
  // Line 1 has no room at all (skipped, y advances by the cursor height) and
  // line 2 is the full 64. Ink 10, gap 2: two units per 24-wide segment.
  let runs: Vec<Run> = (0..7).map(|_| word(12.0, 10.0)).collect();
  let extent = |c: LineCursor| match c.index {
    0 => vec![LineExtent { x: 0.0, width: 24.0 }, LineExtent { x: 40.0, width: 24.0 }],
    1 if c.y < 20.0 => Vec::new(),
    _ => vec![LineExtent::full(64.0)],
  };
  let l = layout(&runs, &extent, Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.lines[0].segments.len(), 2);
  assert_eq!(l.runs[1].x, 12.0);
  assert_eq!(l.runs[2].x, 40.0);
  assert_eq!(l.runs[3].x, 52.0);
  // Both segments share the line's y; the segments record their runs.
  assert_eq!(l.runs[3].y, 0.0);
  assert_eq!(l.lines[0].segments[1].first, 2);
  assert_eq!(l.lines[0].segments[1].end, 4);
  // The skipped line: line 1 opens at y 20 after one 10-high skip.
  assert_eq!(l.lines[1].y, 20.0);
  assert_eq!(l.runs[4].x, 0.0);
  assert_eq!(l.runs[6].x, 24.0);
  assert_eq!(l.height, 30.0);
  assert_eq!(l.width, 62.0);
  // Justify works per segment: the first segment (overflowed) spreads its
  // slack, so does the second when the line wraps after it.
  let l = layout(&runs, &extent, Align::Justify, 0, None);
  assert_eq!(l.runs[1].x, 14.0);
  assert_eq!(l.runs[3].x, 54.0);
  // A unit too wide for the first segment skips to the second even when the
  // first is empty; wider than every segment, it overflows the last one.
  let wide_second = |_: LineCursor| vec![LineExtent { x: 0.0, width: 24.0 }, LineExtent { x: 40.0, width: 30.0 }];
  let runs = [word(30.0, 30.0), word(70.0, 70.0)];
  let l = layout(&runs, &wide_second, Align::Left, 0, None);
  assert_eq!(l.runs[0].x, 40.0);
  assert_eq!(l.lines[0].segments[0].end, 0);
  assert_eq!(l.runs[1].x, 40.0);
  assert_eq!(l.runs[1].y, 10.0);
  assert_eq!(l.overflowing, vec![1]);
}

fn floated(width: f32, height: f32, side: Side) -> Run {
  Run {
    metrics: RunMetrics { advance: width, ink_width: width, ascent: height, descent: 0.0 },
    float: Some(side),
    ..word(0.0, 0.0)
  }
}

#[test]
fn floats_leave_the_flow_and_cut_the_lines_they_overlap() {
  // A 20x25 left float first, then words of ink 10 (gap 2) in a 64 column:
  // the float sits at (0,0); lines 0-2 (10 high each) start at 20 and hold
  // three units (20 + 34 <= 64), line 3 has the full width again.
  let mut runs = vec![floated(20.0, 25.0, Side::Left)];
  runs.extend((0..11).map(|_| word(12.0, 10.0)));
  let l = layout(&runs, &full(64.0), Align::Left, 0, None);
  assert_eq!(l.floats, vec![PlacedRun { run: 0, x: 0.0, y: 0.0 }]);
  assert_eq!(l.lines.len(), 4);
  assert_eq!(l.runs[0].x, 20.0);
  assert_eq!(l.runs[2].x, 44.0);
  assert_eq!(l.runs[3].y, 10.0);
  assert_eq!(l.runs[6].x, 20.0);
  assert_eq!(l.runs[6].y, 20.0);
  assert_eq!(l.lines[3].segments[0].x, 0.0);
  assert_eq!(l.runs[9].x, 0.0);
  assert_eq!(l.runs[9].y, 30.0);
  assert_eq!(l.height, 40.0);
  // The float and a line's runs are not the same list.
  assert_eq!(l.runs.len(), 11);

  // A right float met mid-line waits for the next line top; the text grows
  // to its bottom when it hangs below the last line.
  let runs = [word(12.0, 10.0), floated(20.0, 30.0, Side::Right), word(12.0, 10.0), word(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(30.0), Align::Left, 0, None);
  assert_eq!(l.floats, vec![PlacedRun { run: 1, x: 10.0, y: 10.0 }]);
  assert_eq!(l.runs[1].x, 12.0);
  assert_eq!(l.runs[2].x, 0.0);
  assert_eq!(l.runs[2].y, 10.0);
  // 10 wide left of the float: one unit per line.
  assert_eq!(l.runs[3].y, 20.0);
  assert_eq!(l.height, 40.0);

  // Two left floats on one line top sit beside each other; a line with no
  // room between them and a right float is skipped past the shorter one.
  let runs = [
    floated(20.0, 20.0, Side::Left),
    floated(20.0, 10.0, Side::Left),
    floated(30.0, 10.0, Side::Right),
    word(12.0, 10.0),
  ];
  let l = layout(&runs, &full(70.0), Align::Left, 0, None);
  assert_eq!(l.floats[1].x, 20.0);
  assert_eq!(l.floats[2].x, 40.0);
  // y 0..10 leaves 40..40: nothing; y 10..20 leaves 20..70.
  assert_eq!(l.runs[0].x, 20.0);
  assert_eq!(l.runs[0].y, 10.0);
}

#[test]
fn clear_starts_below_earlier_floats() {
  // A 20x30 left float, one word beside it, then a cleared word: it starts a
  // new line at the float's bottom, full width. A cleared float goes below
  // the earlier one instead of beside it.
  let cleared = Run { clear: Some(Clear::Left), ..word(12.0, 10.0) };
  let runs = [floated(20.0, 30.0, Side::Left), word(12.0, 10.0), cleared, word(12.0, 10.0)];
  let l = layout(&runs, &full(64.0), Align::Left, 0, None);
  assert_eq!(l.runs[0].x, 20.0);
  assert_eq!(l.runs[1].x, 0.0);
  assert_eq!(l.runs[1].y, 30.0);
  assert_eq!(l.runs[2].x, 12.0);
  // Clearing the other side still starts a new line, just not lower.
  let other = Run { clear: Some(Clear::Right), ..word(12.0, 10.0) };
  let runs = [floated(20.0, 30.0, Side::Left), word(12.0, 10.0), other];
  let l = layout(&runs, &full(64.0), Align::Left, 0, None);
  assert_eq!(l.runs[1].y, 10.0);
  assert_eq!(l.runs[1].x, 20.0);
  let stacked = Run { clear: Some(Clear::Both), ..floated(20.0, 10.0, Side::Left) };
  let runs = [floated(20.0, 30.0, Side::Left), stacked, word(12.0, 10.0)];
  let l = layout(&runs, &full(64.0), Align::Left, 0, None);
  assert_eq!(l.floats[1], PlacedRun { run: 1, x: 0.0, y: 30.0 });
  assert_eq!(l.runs[0].x, 20.0);
  assert_eq!(l.runs[0].y, 30.0);
}

#[test]
fn balance_evens_lines_and_pretty_rescues_a_lone_last_word() {
  // Seven units of ink 10 (gap 2) at 70: greedy puts 6 on the first line
  // and leaves one word alone. Balance keeps two lines but evens them to 4
  // and 3; pretty only pulls one down (5 and 2). Alignment still uses the
  // full width: right-aligned balanced lines end at 70.
  let runs: Vec<Run> = (0..7).map(|_| word(12.0, 10.0)).collect();
  let greedy = layout_wrap(&runs, &full(70.0), Align::Left, 0, None, Wrap::Wrap, Some(BALANCE_MAX_LINES));
  assert_eq!(greedy.lines.len(), 2);
  assert_eq!(greedy.lines[0].end, 6);
  let balanced = layout_wrap(&runs, &full(70.0), Align::Left, 0, None, Wrap::Balance, Some(BALANCE_MAX_LINES));
  assert_eq!(balanced.lines.len(), 2);
  assert_eq!(balanced.lines[0].end, 4);
  assert_eq!(balanced.runs[4].y, 10.0);
  let pretty = layout_wrap(&runs, &full(70.0), Align::Left, 0, None, Wrap::Pretty, Some(BALANCE_MAX_LINES));
  assert_eq!(pretty.lines.len(), 2);
  assert_eq!(pretty.lines[0].end, 5);
  let right = layout_wrap(&runs, &full(70.0), Align::Right, 0, None, Wrap::Balance, Some(BALANCE_MAX_LINES));
  assert_eq!(right.runs[3].x + 10.0, 70.0);
  assert_eq!(right.runs[6].x + 10.0, 70.0);
  // Nothing to do: one line, or a last line that is not a lone word.
  let short: Vec<Run> = (0..3).map(|_| word(12.0, 10.0)).collect();
  assert_eq!(
    layout_wrap(&short, &full(70.0), Align::Left, 0, None, Wrap::Balance, Some(BALANCE_MAX_LINES)).lines.len(),
    1
  );
  let eight: Vec<Run> = (0..8).map(|_| word(12.0, 10.0)).collect();
  let p = layout_wrap(&eight, &full(70.0), Align::Left, 0, None, Wrap::Pretty, Some(BALANCE_MAX_LINES));
  assert_eq!(p.lines[0].end, 6);
  // Truncated text is left greedy.
  let t = layout_wrap(&runs, &full(70.0), Align::Left, 1, None, Wrap::Balance, Some(BALANCE_MAX_LINES));
  assert!(t.truncated);
  assert_eq!(t.lines[0].end, 6);
}

#[test]
fn zero_width_line_terminates_with_the_unit_overflowing() {
  // A text laid out against a 0-wide box (its box was measured empty, then
  // it got content): no float can open room further down, so the line takes
  // the unit as overflowing instead of descending forever.
  let runs = [word(12.0, 10.0), word(12.0, 10.0)];
  let l = layout(&runs, &full(0.0), Align::Left, 0, None);
  assert_eq!(l.lines.len(), 2);
  assert_eq!(l.overflowing, vec![0, 1]);
  assert_eq!(l.height, 20.0);
  let balanced = layout_wrap(&runs, &full(0.0), Align::Left, 0, None, Wrap::Balance, Some(BALANCE_MAX_LINES));
  assert_eq!(balanced.lines.len(), 2);
}

// Words a padded, content-sized parent wraps inside themselves on a client
// (okf/backlog/shrink-wrapped-text-breaks-own-word.md), plus their
// neighbours that did not, so the sweep covers both bit patterns.
const SHRINK_WRAP_WORDS: [&str; 12] =
  ["Capsule", "Nets", "Sphere", "Cone", "Torus", "Cube", "Cylinder", "Plane", "serve", "sqlite", "subprocess", "p2p"];
// Font sizes the sweep lays out at, logical px: small print to a heading.
const SHRINK_WRAP_SIZES: [f32; 5] = [11.0, 12.0, 13.0, 14.0, 24.0];
// Weights the sweep lays out at: the shipped Noto Sans' instances.
const SHRINK_WRAP_WEIGHTS: [crate::rendertree::text::FontWeight; 3] = [
  crate::rendertree::text::FontWeight::Regular,
  crate::rendertree::text::FontWeight::Medium,
  crate::rendertree::text::FontWeight::Bold,
];
// The pill's horizontal padding, logical px.
const SHRINK_WRAP_PADDING: f32 = 12.0;

// A Context with no raster thread behind it: laying out text never sends a
// command, so a dangling channel is enough.
fn headless() -> crate::Context {
  let stats = std::sync::Arc::new(crate::raster::RasterStats::new());
  let (tx, _rx) = std::sync::mpsc::channel();
  crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None)
}

// The laid-out box of `word` at `size`/`weight` as the text of a padded
// view in a row (`padded`: the content-sized pill) or as the direct child
// of the 400 px wide root (one line, the reference).
fn shrink_wrapped_box(
  platform: &crate::rendertree::PlatformContext,
  alloy: &crate::Context,
  word: &str,
  size: f32,
  weight: crate::rendertree::text::FontWeight,
  padded: bool,
) -> crate::renderer::Size {
  use crate::rendertree::{RenderTree, Text, View};
  use taffy::prelude::*;
  let mut text = Text::default();
  text.set_plain_text(word.to_string());
  text.set_font_size(Some(size));
  text.set_font_weight(Some(weight));
  let mut tree = RenderTree::new();
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, View::default().with_layout());
  tree.create_node(3, text.with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(2, 3, None).expect("insert");
  tree.root = Some(1);
  let root = tree.node_mut(1).style_mut().expect("root");
  root.flex_direction = FlexDirection::Row;
  root.size = taffy::Size { width: length(400.0), height: length(300.0) };
  if padded {
    let pill = tree.node_mut(2).style_mut().expect("pill");
    pill.padding.left = length(SHRINK_WRAP_PADDING);
    pill.padding.right = length(SHRINK_WRAP_PADDING);
  } else {
    tree.node_mut(2).style_mut().expect("column").flex_grow = 1.0;
  }
  platform.set_window_size(400.0, 300.0);
  crate::rendertree::composite::layout_phase(&mut tree, platform, alloy);
  tree.node(3).layout_data().size()
}

// A text laid out at its own max-content width never wraps: the box a
// content-sized parent hands back through taffy can come out a float ulp
// under the width the text measured, and the fit must survive that.
#[test]
fn shrink_wrapped_text_fits_its_own_measure() {
  let platform = super::text_platform();
  let alloy = headless();
  let mut broken = Vec::new();
  for word in SHRINK_WRAP_WORDS {
    for size in SHRINK_WRAP_SIZES {
      for weight in SHRINK_WRAP_WEIGHTS {
        let one_line = shrink_wrapped_box(&platform, &alloy, word, size, weight, false);
        let pill = shrink_wrapped_box(&platform, &alloy, word, size, weight, true);
        if pill.height != one_line.height {
          broken.push(format!(
            "{word} {size}px {weight:?}: {}x{} vs one line {}",
            pill.width, pill.height, one_line.height
          ));
        }
      }
    }
  }
  assert!(broken.is_empty(), "wrapped inside the word:\n{}", broken.join("\n"));
}

// The resumable breaker (LineBreaker, Checkpoint): a break taken back to a
// paragraph's checkpoint and fed a different tail lays out exactly as the
// new runs broken from nothing.

// The test's pseudo-random runs: a 64-bit LCG (Knuth's MMIX constants).
const LCG_MUL: u64 = 6_364_136_223_846_793_005;
const LCG_ADD: u64 = 1_442_695_040_888_963_407;
// The bits of an LCG step kept: the high ones, the well mixed.
const LCG_SHIFT: u32 = 33;
// Runs in a random list, and paragraphs of its tail swapped per check.
const RANDOM_RUNS: usize = 60;
// Seeds of the random lists.
const RANDOM_SEEDS: [u64; 4] = [1, 7, 42, 1234];
// The widths every random list breaks at: narrower than a word to wider
// than a paragraph.
const RESUME_WIDTHS: [f32; 5] = [5.0, 25.0, 60.0, 150.0, 1000.0];
// The line caps (0: none).
const RESUME_MAX_LINES: [u32; 4] = [0, 1, 3, 7];
// The first line's indent of the indent extent.
const RESUME_INDENT: f32 = 15.0;

struct Lcg(u64);

impl Lcg {
  fn next(&mut self) -> u32 {
    self.0 = self.0.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD);
    (self.0 >> LCG_SHIFT) as u32
  }

  fn pick<T: Copy>(&mut self, of: &[T]) -> T {
    of[self.next() as usize % of.len()]
  }
}

// A random run list: words of mixed widths and heights, units glued from
// several pieces, hard breaks, left and right floats and clears.
fn random_runs(rng: &mut Lcg, count: usize) -> Vec<Run> {
  let mut runs: Vec<Run> = Vec::new();
  while runs.len() < count {
    let metrics = |rng: &mut Lcg| {
      let ink = rng.pick(&[3.0, 8.0, 14.0, 22.0, 40.0]);
      let gap = rng.pick(&[0.0, 2.0, 4.0]);
      RunMetrics {
        advance: ink + gap,
        ink_width: ink,
        ascent: rng.pick(&[8.0, 12.0, 20.0]),
        descent: rng.pick(&[2.0, 4.0]),
      }
    };
    match rng.next() % 16 {
      0 | 1 => {
        let side = if rng.next().is_multiple_of(2) { Side::Left } else { Side::Right };
        let hard_break = rng.next().is_multiple_of(4);
        runs.push(Run { metrics: metrics(rng), hard_break, glue: false, float: Some(side), clear: None });
      }
      _ => {
        let clear = (rng.next().is_multiple_of(12)).then(|| rng.pick(&[Clear::Left, Clear::Right, Clear::Both]));
        let pieces = 1 + rng.next() as usize % 3 / 2;
        let hard_break = rng.next().is_multiple_of(6);
        for p in 0..pieces {
          let last = p + 1 == pieces;
          let clear = if p == 0 { clear } else { None };
          runs.push(Run { metrics: metrics(rng), hard_break: hard_break && last, glue: p > 0, float: None, clear });
        }
      }
    }
  }
  runs
}

// The first run of every paragraph: 0 and every run after a hard break.
fn paragraph_starts(runs: &[Run]) -> Vec<usize> {
  let mut starts = vec![0];
  starts.extend((1..runs.len()).filter(|&i| runs[i - 1].hard_break));
  starts
}

// `runs` fed a paragraph at a time, a checkpoint asked for at each start:
// the layout and the checkpoints, one per paragraph reached.
fn break_by_paragraph(
  runs: &[Run],
  extent: &dyn Fn(LineCursor) -> Vec<LineExtent>,
  align: Align,
  max_lines: u32,
  ellipsis: Option<RunMetrics>,
) -> (Layout, Vec<Option<Checkpoint>>) {
  let input = BreakInput { runs, extent, align, max_lines, cap: None };
  let starts = paragraph_starts(runs);
  let mut breaker = LineBreaker::new();
  let mut checkpoints = Vec::new();
  for (k, _) in starts.iter().enumerate() {
    let end = starts.get(k + 1).copied().unwrap_or(runs.len());
    checkpoints.push(breaker.checkpoint(max_lines));
    breaker.feed(&input, end, k + 1 < starts.len());
    if breaker.stopped() {
      break;
    }
  }
  (breaker.finish(&input, ellipsis), checkpoints)
}

#[test]
fn a_resumed_break_equals_a_full_break() {
  let indent = |width: f32| {
    move |c: LineCursor| {
      let x = if c.index == 0 { RESUME_INDENT } else { 0.0 };
      vec![LineExtent { x, width: (width - x).max(0.0) }]
    }
  };
  let ellipsis = RunMetrics { advance: 9.0, ink_width: 9.0, ascent: 8.0, descent: 2.0 };
  let mut checked = 0;
  for seed in RANDOM_SEEDS {
    let mut rng = Lcg(seed);
    let old = random_runs(&mut rng, RANDOM_RUNS);
    let starts = paragraph_starts(&old);
    // One new tail per paragraph of the old list.
    let tails: Vec<Vec<Run>> = starts.iter().map(|_| random_runs(&mut rng, RANDOM_RUNS / 2)).collect();
    for align in [Align::Left, Align::Center, Align::Right, Align::Justify] {
      for width in RESUME_WIDTHS {
        let plain = full(width);
        let indented = indent(width);
        let extents: [&dyn Fn(LineCursor) -> Vec<LineExtent>; 2] = [&plain, &indented];
        for extent in extents {
          for max_lines in RESUME_MAX_LINES {
            for ell in [None, Some(ellipsis)] {
              let (old_layout, checkpoints) = break_by_paragraph(&old, extent, align, max_lines, ell);
              assert_eq!(old_layout, layout(&old, extent, align, max_lines, ell), "by paragraph equals at once");
              for (k, &start) in starts.iter().enumerate() {
                let mut new = old[..start].to_vec();
                new.extend_from_slice(&tails[k]);
                let fresh = layout(&new, extent, align, max_lines, ell);
                let Some(checkpoint) = checkpoints.iter().take(k + 1).rev().find_map(|c| *c) else { continue };
                let input = BreakInput { runs: &new, extent, align, max_lines, cap: None };
                let mut resumed = LineBreaker::resume(old_layout.clone(), &checkpoint);
                resumed.feed(&input, new.len(), false);
                let resumed = resumed.finish(&input, ell);
                assert_eq!(
                  resumed,
                  fresh,
                  "seed {seed} {align:?} width {width} max_lines {max_lines} ellipsis {} paragraph {k}",
                  ell.is_some()
                );
                checked += 1;
              }
            }
          }
        }
      }
    }
  }
  assert!(checked > 0);
}

// A float waiting for the next line top makes the next paragraph start no
// checkpoint: the lines after it place it.
#[test]
fn no_checkpoint_while_a_float_waits() {
  let float = Run { float: Some(Side::Left), hard_break: true, ..word(20.0, 20.0) };
  let runs = [hard(12.0, 10.0), float, word(12.0, 10.0)];
  let (_, checkpoints) = break_by_paragraph(&runs, &full(100.0), Align::Left, 0, None);
  assert!(checkpoints[0].is_some());
  assert!(checkpoints[1].is_some(), "the float's paragraph starts on an empty line");
  assert!(checkpoints[2].is_none(), "the float waits for a line top");
}

// No checkpoint at or past the line cap; a text of exactly the cap's lines
// that ends in a hard break, then more text, truncates as a full break does.
#[test]
fn checkpoints_stop_at_the_line_cap() {
  let runs = [hard(12.0, 10.0), hard(12.0, 10.0), hard(12.0, 10.0)];
  let (_, checkpoints) = break_by_paragraph(&runs, &full(100.0), Align::Left, 2, None);
  assert_eq!(checkpoints.len(), 2, "the cap stops the break in the second paragraph");
  assert!(checkpoints.iter().all(|c| c.is_some_and(|c| c.lines < 2)));

  let ellipsis = Some(RunMetrics { advance: 9.0, ink_width: 9.0, ascent: 8.0, descent: 2.0 });
  let exact = [hard(12.0, 10.0), hard(12.0, 10.0)];
  let (old, checkpoints) = break_by_paragraph(&exact, &full(100.0), Align::Left, 2, ellipsis);
  assert!(!old.truncated);
  assert_eq!(old.lines.len(), 2);
  let more = [hard(12.0, 10.0), hard(12.0, 10.0), word(12.0, 10.0)];
  let fresh = layout(&more, &full(100.0), Align::Left, 2, ellipsis);
  assert!(fresh.truncated);
  let last = checkpoints.iter().rev().find_map(|c| *c).expect("a checkpoint");
  let extent = full(100.0);
  let input = BreakInput { runs: &more, extent: &extent, align: Align::Left, max_lines: 2, cap: None };
  let mut resumed = LineBreaker::resume(old, &last);
  resumed.feed(&input, more.len(), false);
  assert_eq!(resumed.finish(&input, ellipsis), fresh);
}

// Paragraphs of seven units of ink 10 at 70: each breaks 6 + 1 greedily and
// balances to 4 + 3.
fn seven_word_paragraphs(paragraphs: usize, lone: bool) -> Vec<Run> {
  let mut runs = Vec::new();
  for _ in 0..paragraphs {
    runs.extend((0..6).map(|_| word(12.0, 10.0)));
    runs.push(hard(12.0, 10.0));
  }
  if lone {
    runs.push(word(12.0, 10.0));
  }
  runs
}

// `textWrap="balance"` is bounded: at the limit a text balances, one line
// past it keeps the greedy break, a higher limit balances it again, and no
// limit balances at any length. break_lines reads the same.
#[test]
fn balance_stops_past_its_line_limit() {
  let balanced = |l: &Layout| l.lines[0].end == 4;
  let wrap = |runs: &[Run], limit| layout_wrap(runs, &full(70.0), Align::Left, 0, None, Wrap::Balance, limit);
  let six = seven_word_paragraphs(3, false);
  assert_eq!(layout(&six, &full(70.0), Align::Left, 0, None).lines.len(), 6);
  assert!(balanced(&wrap(&six, Some(BALANCE_MAX_LINES))), "at the limit");
  let seven = seven_word_paragraphs(3, true);
  assert_eq!(layout(&seven, &full(70.0), Align::Left, 0, None).lines.len(), 7);
  let greedy = layout(&seven, &full(70.0), Align::Left, 0, None);
  assert_eq!(wrap(&seven, Some(BALANCE_MAX_LINES)), greedy, "one line past the limit");
  assert!(crate::rendertree::text::layout::balanced(&greedy, Some(7)));
  assert!(!crate::rendertree::text::layout::balanced(&greedy, Some(BALANCE_MAX_LINES)));
  assert!(balanced(&wrap(&seven, Some(8))), "a higher limit");
  assert!(balanced(&wrap(&seven, None)), "no limit");
  let lines = |limit| break_lines(&seven, 70.0, Wrap::Balance, limit);
  assert_eq!(lines(Some(BALANCE_MAX_LINES)), break_lines(&seven, 70.0, Wrap::Wrap, None));
  assert_eq!(lines(Some(BALANCE_MAX_LINES)).len(), 7, "longer than the limit says it");
  assert_eq!(lines(None)[0].end, 4);
}

// The breaker counts the lines it closes: a full break every line, a
// resumed one the lines after its checkpoint.
#[test]
fn lines_broken_counts_the_lines_closed() {
  let runs = seven_word_paragraphs(4, false);
  crate::rendertree::counters::take();
  let (full_layout, checkpoints) = break_by_paragraph(&runs, &full(70.0), Align::Left, 0, None);
  assert_eq!(crate::rendertree::counters::take().lines_broken as usize, full_layout.lines.len());
  let last = checkpoints.last().copied().flatten().expect("the last paragraph's checkpoint");
  let extent = full(70.0);
  let input = BreakInput { runs: &runs, extent: &extent, align: Align::Left, max_lines: 0, cap: None };
  let mut resumed = LineBreaker::resume(full_layout.clone(), &last);
  resumed.feed(&input, runs.len(), false);
  assert_eq!(resumed.finish(&input, None), full_layout);
  assert_eq!(crate::rendertree::counters::take().lines_broken, 2, "the last paragraph's two lines");
}
