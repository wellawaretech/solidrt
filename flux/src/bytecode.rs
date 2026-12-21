// The one bytecode format flux writes: what `fluxc` (`compile_source`)
// compiles an app's modules to, what build.rs compiles the per-engine JS
// sources to (plugins/js_source.rs), and what `engine_fingerprint` probes.
// The build script includes this file (`#[path]`), so the sources it
// compiles on the host and the bytecode an app ships are written the same
// way, by the same engine version (the rquickjs pin).
//
// The format: little-endian, the only byte order of every target (QuickJS-ng
// writes the rest without regard to the pointer width: a BigInt limb is 32
// bits on every target), with the debug info (the file name and the line
// table stack frames cite) and the source text (what
// `Function.prototype.toString` returns) kept.
//
// Only rquickjs is named here: the build script compiles this file too.

use rquickjs::module::Declared;
use rquickjs::{Ctx, Module, WriteOptions, WriteOptionsEndianness};

/// The module name of the fingerprint's probe: an atom in its bytes, so fixed.
const ENGINE_PROBE_MODULE: &str = "engine";

/// The bytes of `module` in flux's bytecode format.
pub fn write(module: &Module<'_, Declared>) -> rquickjs::Result<Vec<u8>> {
  module.write(WriteOptions { endianness: WriteOptionsEndianness::Little, ..Default::default() })
}

/// Compile `source` as the module `name` (stack frames cite the name) and
/// write it in flux's bytecode format. Its imports are resolved by the
/// context's loader; a module without imports needs none.
pub fn compile(ctx: &Ctx<'_>, name: &str, source: &str) -> rquickjs::Result<Vec<u8>> {
  write(&Module::declare(ctx.clone(), name, source)?)
}

/// What decides whether bytecode loads in this engine: the bytes it writes
/// for a fixed empty module, as hex (`engine_fingerprint`).
pub fn fingerprint(ctx: &Ctx<'_>) -> rquickjs::Result<String> {
  let bytes = compile(ctx, ENGINE_PROBE_MODULE, "")?;
  Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
