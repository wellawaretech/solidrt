// The build script: the version string, and the per-engine JS sources
// (src/plugins/js_source.rs) compiled to bytecode on the host, so an engine
// loads them instead of parsing them at start. Each `<name>.js` in a source
// directory becomes `$OUT_DIR/js_source/<name>.qjsbc`, the module
// `flux:<name>` in flux's bytecode format (src/bytecode.rs, the same file the
// crate writes an app's bytecode with), which `include_source!("<name>")` embeds.
// `$OUT_DIR/js_source/engine_fingerprint` is the fingerprint of the engine
// that compiled them, for the test that it is the runtime's.
//
// The bytecode does not depend on the target: build.rs runs on the host for
// every target, as `fluxc` does for `sol pack`. A change to rquickjs rebuilds
// this script and so reruns it.

use std::path::{Path, PathBuf};

use rquickjs::{CatchResultExt, Context, Runtime};

#[path = "src/bytecode.rs"]
mod bytecode;

/// The directories whose `*.js` files are per-engine sources, relative to
/// the crate root. A source elsewhere is not compiled. Each is watched, so a
/// test fixture has a directory of its own (src/tests/js): a change to a
/// test's `.rs` would rerun the script and rebuild the library.
const SOURCE_DIRS: [&str; 4] = ["src/standards_plugins", "src/forge_plugins", "src/test_plugins", "src/tests/js"];

/// The extension of a compiled source in `$OUT_DIR/js_source`.
const BYTECODE_EXTENSION: &str = "qjsbc";

fn main() {
  version();
  sources();
}

/// `FLUX_VERSION`: the git tag, or the crate version outside a checkout.
fn version() {
  let version = std::process::Command::new("git")
    .args(["describe", "--tags", "--match", "v*", "--always"])
    .output()
    .ok()
    .filter(|o| o.status.success())
    .and_then(|o| String::from_utf8(o.stdout).ok())
    .map(|s| s.trim().trim_start_matches('v').to_string())
    .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());

  println!("cargo:rustc-env=FLUX_VERSION={version}");
  println!("cargo:rerun-if-changed=../.git/HEAD");
  println!("cargo:rerun-if-changed=../.git/refs/tags");
  println!("cargo:rerun-if-changed=../.git/packed-refs");
}

/// Compile every source to `$OUT_DIR/js_source`, with the fingerprint.
fn sources() {
  let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("js_source");
  std::fs::create_dir_all(&out).expect("create $OUT_DIR/js_source");
  let rt = Runtime::new().expect("create the QuickJS runtime");
  let context = Context::full(&rt).expect("create the QuickJS context");
  let mut names = Vec::new();
  for dir in SOURCE_DIRS {
    // A new file in the directory reruns the script.
    println!("cargo:rerun-if-changed={dir}");
    for path in js_files(Path::new(dir)) {
      println!("cargo:rerun-if-changed={}", path.display());
      let name = path.file_stem().and_then(|stem| stem.to_str()).expect("a source's file name is UTF-8").to_string();
      if names.contains(&name) {
        panic!("two per-engine sources are named {name}: the module name flux:{name} must be unique");
      }
      let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
      let bytes = context.with(|ctx| {
        bytecode::compile(&ctx, &format!("flux:{name}"), &source)
          .catch(&ctx)
          .unwrap_or_else(|e| panic!("compile {}: {e}", path.display()))
      });
      write_if_changed(&out.join(format!("{name}.{BYTECODE_EXTENSION}")), &bytes);
      names.push(name);
    }
  }
  let fingerprint = context
    .with(|ctx| bytecode::fingerprint(&ctx).catch(&ctx).unwrap_or_else(|e| panic!("write the fingerprint probe: {e}")));
  write_if_changed(&out.join("engine_fingerprint"), fingerprint.as_bytes());
  remove_stale(&out, &names);
}

/// Remove every compiled source in `out` that is not one of `names` (a
/// source deleted or renamed since the last run), so an `include_source!`
/// of it fails to compile instead of embedding old bytes.
fn remove_stale(out: &Path, names: &[String]) {
  let entries = std::fs::read_dir(out).unwrap_or_else(|e| panic!("read {}: {e}", out.display()));
  for entry in entries {
    let path = entry.unwrap_or_else(|e| panic!("list {}: {e}", out.display())).path();
    let compiled = path.extension().is_some_and(|ext| ext == BYTECODE_EXTENSION);
    let known = path.file_stem().and_then(|stem| stem.to_str()).is_some_and(|stem| names.iter().any(|n| n == stem));
    if compiled && !known {
      std::fs::remove_file(&path).unwrap_or_else(|e| panic!("remove {}: {e}", path.display()));
    }
  }
}

/// The `*.js` files of `dir`, sorted, so the output does not depend on the
/// order the file system lists them in.
fn js_files(dir: &Path) -> Vec<PathBuf> {
  let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
  let mut files: Vec<PathBuf> = entries
    .map(|entry| entry.unwrap_or_else(|e| panic!("list {}: {e}", dir.display())).path())
    .filter(|path| path.extension().is_some_and(|ext| ext == "js"))
    .collect();
  files.sort();
  files
}

/// Write `bytes` to `path` unless it holds them already, so an unchanged
/// source does not touch the file the crate embeds.
fn write_if_changed(path: &Path, bytes: &[u8]) {
  if std::fs::read(path).is_ok_and(|old| old == bytes) {
    return;
  }
  std::fs::write(path, bytes).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}
