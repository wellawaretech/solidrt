// The header rule (gl::program): the first-directive scan behind
// `apply_header`, its four outcomes (and `check_header`, the same rule
// the async twins check on the UI thread), and the runtime vertex stage's
// hidden orientation uniform. No GL: the scan and the assembly are pure
// string functions. anvil pins its own copy of the scan to the same case table
// (anvil/src/tests/paint_source.rs).

use crate::gl::{
  apply_header, check_header, declared_uniform_names, first_directive_is_version, FLIP_Y_UNIFORM, HAS_VERSION_MESSAGE,
  NEEDS_VERSION_MESSAGE, VERTEX_SRC,
};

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

const PREAMBLE: &str = "#version 300 es\nout vec4 fragColor;\n";

#[test]
fn the_first_directive_decides() {
  for (src, expected) in CASES {
    assert_eq!(first_directive_is_version(src), *expected, "{src:?}");
  }
}

#[test]
fn the_header_rule_has_four_outcomes() {
  assert_eq!(apply_header(NONE, PREAMBLE, true), Ok(format!("{PREAMBLE}{NONE}")));
  assert_eq!(apply_header(VERSION_FIRST, PREAMBLE, true), Err(HAS_VERSION_MESSAGE.to_string()));
  assert_eq!(apply_header(VERSION_FIRST, PREAMBLE, false), Ok(VERSION_FIRST.to_string()));
  assert_eq!(apply_header(NONE, PREAMBLE, false), Err(NEEDS_VERSION_MESSAGE.to_string()));
  // The scan, not a prefix test: a leading comment still counts as complete.
  assert_eq!(apply_header(AFTER_LINE_COMMENT, PREAMBLE, true), Err(HAS_VERSION_MESSAGE.to_string()));
  assert_eq!(apply_header(INSIDE_A_COMMENT, PREAMBLE, false), Err(NEEDS_VERSION_MESSAGE.to_string()));
}

#[test]
fn the_header_check_is_the_rule_without_the_assembly() {
  for (src, _) in CASES {
    for header in [true, false] {
      let assembled = apply_header(src, PREAMBLE, header).map(|_| ());
      assert_eq!(check_header(src, header).map_err(str::to_string), assembled, "{src:?} header {header}");
    }
  }
}

#[test]
fn the_runtime_vertex_stage_declares_the_orientation_uniform() {
  // Declared, so only the hidden filter keeps it out of the uniform table.
  assert!(VERTEX_SRC.contains(&format!("uniform float {FLIP_Y_UNIFORM};")), "{VERTEX_SRC}");
  assert!(declared_uniform_names(VERTEX_SRC).iter().any(|n| n == FLIP_Y_UNIFORM));
}
