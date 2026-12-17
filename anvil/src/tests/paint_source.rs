// The paint shader's first-directive scan: anvil's copy of alloy's (anvil
// depends on nothing of ours), pinned to the same case table as
// alloy/src/tests/program.rs, and `paint_fragment_source` refusing exactly
// the sources whose first directive is #version, as `check_paint_source`
// (the rule alone, which alloy runs at an async create's call) does.

use crate::renderer::{check_paint_source, first_directive_is_version, paint_fragment_source};

const VERSION_FIRST: &str = "#version 300 es\nvoid main() {}";
const BLANK_LINES_AND_INDENT: &str = "\n\n  #version 300 es\nvoid main() {}";
const AFTER_LINE_COMMENT: &str = "// a comment\n#version 300 es\nvoid main() {}";
const AFTER_BLOCK_COMMENT: &str = "/* block\n comment */ #version 300 es\nvoid main() {}";
const SPACES_AFTER_HASH: &str = "#  version 300 es\nvoid main() {}";
const INSIDE_A_COMMENT: &str = "// #version 300 es\nvoid main() {}";
const NOT_FIRST: &str = "precision highp float;\n#version 300 es\nvoid main() {}";
const AFTER_ANOTHER_DIRECTIVE: &str = "#define X 1\n#version 300 es\nvoid main() {}";
const NONE: &str = "void main() {}";
const EMPTY: &str = "";
const UNTERMINATED_COMMENT: &str = "/* unterminated";

/// (source, whether its first directive is #version): the table both
/// crates pin.
const CASES: &[(&str, bool)] = &[
  (VERSION_FIRST, true),
  (BLANK_LINES_AND_INDENT, true),
  (AFTER_LINE_COMMENT, true),
  (AFTER_BLOCK_COMMENT, true),
  (SPACES_AFTER_HASH, true),
  (INSIDE_A_COMMENT, false),
  (NOT_FIRST, false),
  (AFTER_ANOTHER_DIRECTIVE, false),
  (NONE, false),
  (EMPTY, false),
  (UNTERMINATED_COMMENT, false),
];

#[test]
fn the_first_directive_decides() {
  for (src, expected) in CASES {
    assert_eq!(first_directive_is_version(src), *expected, "{src:?}");
  }
}

#[test]
fn a_paint_source_is_refused_exactly_when_it_brings_its_own_version() {
  for (src, has_version) in CASES {
    let assembled = paint_fragment_source(src);
    assert_eq!(assembled.is_err(), *has_version, "{src:?}");
    if *has_version {
      assert!(assembled.is_err_and(|e| e.contains("#version")), "{src:?}");
    }
  }
}

#[test]
fn the_source_check_is_the_assembly_rule() {
  for (src, _) in CASES {
    assert_eq!(check_paint_source(src), paint_fragment_source(src).map(|_| ()), "{src:?}");
  }
}
