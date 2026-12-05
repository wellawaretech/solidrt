// macOS and iOS: link clang's compiler-rt builtins archive into every
// artifact that links ore. The statically built SDL holds @available checks
// (the macOS 26 mouse position fallback in SDL_cocoawindow.m, the UIKit
// version checks) that compile to ___isPlatformVersionAtLeast calls. That
// symbol lives in the darwin builtins archive (libclang_rt.osx.a,
// libclang_rt.ios.a, libclang_rt.iossim.a), which rustc's -nodefaultlibs
// link never pulls in; a plain release build gets it from Rust's
// compiler-builtins, but fat LTO (release-opt) internalizes that copy away
// since no Rust code references it. Ore is the crate that brings SDL in, so
// the link lives here and reaches every binary over it (the client, the
// runtime, headless flux) without a per-binary flag.

fn main() {
  println!("cargo:rerun-if-changed=build.rs");
  let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
  let target_abi = std::env::var("CARGO_CFG_TARGET_ABI").unwrap_or_default();
  match (target_os.as_str(), target_abi.as_str()) {
    ("macos", _) => link_darwin_builtins("osx"),
    ("ios", "sim") => link_darwin_builtins("iossim"),
    ("ios", _) => link_darwin_builtins("ios"),
    _ => {}
  }
}

/// Ask the target C compiler (the one that built SDL) for its resource
/// directory and link the darwin builtins archive for `platform` in it.
fn link_darwin_builtins(platform: &str) {
  let archive = format!("libclang_rt.{platform}.a");
  let compiler = cc::Build::new().get_compiler();
  let output = compiler
    .to_command()
    .arg("-print-resource-dir")
    .output()
    .unwrap_or_else(|e| panic!("failed to run the target C compiler to locate {archive}: {e}"));
  if !output.status.success() {
    panic!("-print-resource-dir failed: {}", String::from_utf8_lossy(&output.stderr));
  }

  let resource_dir = String::from_utf8(output.stdout).expect("non-UTF-8 compiler output");
  let dir = std::path::Path::new(resource_dir.trim()).join("lib").join("darwin");
  if !dir.join(&archive).is_file() {
    panic!("{archive} not found in {}", dir.display());
  }

  println!("cargo:rustc-link-search=native={}", dir.display());
  // The iOS archives are not bundled into ore's rlib: rustc's archive reader
  // refuses libclang_rt.iossim.a ("Unsupported archive identifier"), so the
  // final link takes them from the search path instead.
  let modifier = if platform == "osx" { "" } else { ":-bundle" };
  println!("cargo:rustc-link-lib=static{modifier}=clang_rt.{platform}");
}
