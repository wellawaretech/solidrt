// The vendored native libraries, each behind its feature.
//
// Android links no compiler-rt builtins archive: rustc links with
// -nodefaultlibs, so a builtin the vendored C and C++ below call and Rust's
// compiler-builtins does not provide would come out as an undefined symbol
// that only surfaces as a dlopen failure on device. None does today (`llvm-nm
// -D --undefined-only` on libmain.so, arm64-v8a and armeabi-v7a, resolves
// against the NDK's libc/libm/libdl and the staged libraries); check the same
// way after adding or bumping vendored code.
//
// Everywhere, with the `audio` feature: build the vendored libopus
// (forge/vendor/opus, a submodule pinned to a release tag) through its own
// CMake project and link it statically; the cmake crate picks up the
// cross toolchain cargo-ndk exports on Android, as it does for SDL. Then
// libogg (forge/vendor/ogg, its own CMake project, which also generates
// the config_types.h its headers need) and libopusfile (forge/vendor/
// opusfile, four C files plus the http.c whose HTTP half is opt-in and
// stays off, compiled straight through cc against the two) for the .opus
// clip decoder (forge/src/audio/opusfile).
//
// Everywhere but Android, with the `video` feature: build the vendored libvpx
// (forge/vendor/libvpx, a submodule pinned to a release tag) and link it
// statically. libvpx has its own configure + make (no cmake); the build runs
// out of tree in OUT_DIR so the checkout stays clean, and configure runs
// once per build directory (make is incremental after that; `cargo clean -p
// forge` after a submodule bump that changes the configure options, or
// after a change to them here). The VP9 and VP8 decoders, and with
// `video-encode` both encoders too: the VP9 encoder costs 1.28 MB of linked
// binary (1732 KiB with it, 448 KiB without, measured x86_64 2026-09-12)
// and no amount of not calling it helps, because the RTCD tables name every
// dsp function and pull the encoder objects in regardless, so a build
// without the feature configures it out. The two configurations build in
// directories of their own, so flipping the feature never meets a stale
// config.mk. VP8 (decoder and, under `video-encode`, encoder: `record`'s
// second codec, tested on desktop) adds 473 KiB to the release client
// (solidrt-go 92794 KiB before, 93268 KiB after; the encoder archive
// libvpx.a 2623 KiB before, 3440 KiB after; measured x86_64 2026-12-04).
// The examples, tools and docs are not built. Android needs none of this:
// its VP8 and VP9 codecs are the platform's, MediaCodec behind
// ore::video_codec. Where libvpx is built, the `vpx` cfg is set
// (emit_vpx_cfg), and forge's libvpx code keys on it.
//
// On MSVC, libvpx's make only generates a Visual Studio solution (configure
// --target=x86_64-win64-vs<N>, N matching the installed Visual Studio) and
// msbuild compiles it. configure and make still need a POSIX environment
// (MSYS2: sh, make, diffutils) and nasm on PATH, which the vcxproj's asm
// step calls too. The make is taken from beside the sh, not from PATH: the
// makefiles run #!/bin/bash generator scripts, and a native Windows make
// launches such a script's interpreter by bare name through CreateProcess,
// which searches System32 before PATH and finds the WSL launcher there
// under that name (every GitHub Windows image has it). The
// CRT follows the Rust target: crt-static builds libvpx /MT (vpxmt.lib),
// else /MD (vpxmd.lib). A mix is not a link error: the UCRT import libs
// let /MD objects into a /MT binary with a warning cargo does not show, so
// check an archive with `dumpbin -directives` (LIBCMT only) rather than by
// linking. Both libraries build Release whatever the cargo profile: Rust
// links the release CRT only, and the Debug configs would pick the debug
// CRT.

//
// Everywhere, with the `ktx2` feature: compile the vendored Basis Universal
// (forge/vendor/basis_universal, a submodule pinned to a release tag)
// straight through cc - its transcoder, its encoder and the C API over
// both (forge/src/ktx2/ffi.rs binds that API). Upstream's CMake project
// builds a command line tool and a C++ library; the C API sources are only
// in its wasm and python targets, so the file list here is upstream's
// ENCODER_LIB_SRC_LIST plus the two API files. The switches are upstream's
// defaults for a portable build (no SSE kernels, no OpenCL, no astcenc)
// plus the transcoder's legacy output formats turned off; the modern ones
// (HDR, XUASTC, ASTC) cannot be turned off in this release (their switches
// no longer compile), which is most of what the transcoder weighs:
// okf/backlog/runtime-optimization.md. Zstd supercompression is on: UASTC
// files ship compressed, and the KTX2 files other tools write are commonly
// UASTC with zstd. The zstd is the single-file library upstream vendors in
// the same submodule (zstd/zstd.c), compiled as C in a build of its own
// because the Basis build is C++; the whole library, not zstddeclib.c,
// because the encoder compresses.

use std::path::PathBuf;
use std::process::Command;

/// The Basis Universal sources compiled into forge, relative to the
/// submodule root: upstream's encoder library list (CMakeLists.txt,
/// ENCODER_LIB_SRC_LIST) and the C API over encoder and transcoder.
const BASIS_SOURCES: &[&str] = &[
  "transcoder/basisu_transcoder.cpp",
  "encoder/basisu_wasm_transcoder_api.cpp",
  "encoder/basisu_wasm_api.cpp",
  "encoder/basisu_backend.cpp",
  "encoder/basisu_basis_file.cpp",
  "encoder/basisu_comp.cpp",
  "encoder/basisu_enc.cpp",
  "encoder/basisu_etc.cpp",
  "encoder/basisu_frontend.cpp",
  "encoder/basisu_gpu_texture.cpp",
  "encoder/basisu_pvrtc1_4.cpp",
  "encoder/basisu_resampler.cpp",
  "encoder/basisu_resample_filters.cpp",
  "encoder/basisu_ssim.cpp",
  "encoder/basisu_uastc_enc.cpp",
  "encoder/basisu_bc7e_scalar.cpp",
  "encoder/basisu_dds_export.cpp",
  "encoder/basisu_bc7enc.cpp",
  "encoder/jpgd.cpp",
  "encoder/basisu_kernels_sse.cpp",
  "encoder/basisu_bc15_spmd.cpp",
  "encoder/basisu_bc15_spmd_sse.cpp",
  "encoder/basisu_opencl.cpp",
  "encoder/pvpngreader.cpp",
  "encoder/basisu_uastc_hdr_4x4_enc.cpp",
  "encoder/basisu_astc_hdr_6x6_enc.cpp",
  "encoder/basisu_astc_hdr_common.cpp",
  "encoder/basisu_astc_ldr_common.cpp",
  "encoder/basisu_astc_ldr_encode.cpp",
  "encoder/basisu_astc_ldr_fencode.cpp",
  "encoder/basisu_xbc7_encode.cpp",
  "encoder/basisu_tinyexr.cpp",
  "encoder/3rdparty/android_astc_decomp.cpp",
];

/// The zstd Basis Universal supercompresses with: upstream's single-file
/// copy of the library, relative to the submodule root.
const BASIS_ZSTD_SOURCE: &str = "zstd/zstd.c";

/// Compile switches for the Basis Universal build (name, value): the
/// portable configuration, and the transcoder output formats no target of
/// ours samples (ETC2 EAC A8, BC7 and UASTC stay on).
const BASIS_DEFINES: &[(&str, &str)] = &[
  ("BASISU_SUPPORT_SSE", "0"),
  ("BASISU_SUPPORT_OPENCL", "0"),
  ("BASISU_SUPPORT_ASTCENC", "0"),
  ("BASISD_SUPPORT_KTX2_ZSTD", "1"),
  ("BASISD_SUPPORT_PVRTC1", "0"),
  ("BASISD_SUPPORT_PVRTC2", "0"),
  ("BASISD_SUPPORT_ATC", "0"),
  ("BASISD_SUPPORT_FXT1", "0"),
  ("BASISD_SUPPORT_DXT1", "0"),
  ("BASISD_SUPPORT_DXT5A", "0"),
  ("BASISD_SUPPORT_ETC2_EAC_RG11", "0"),
];

fn main() {
  let target_os = std::env::var("CARGO_CFG_TARGET_OS").expect("CARGO_CFG_TARGET_OS not set");
  println!("cargo:rerun-if-changed=build.rs");
  let video = std::env::var_os("CARGO_FEATURE_VIDEO").is_some();
  let video_encode = std::env::var_os("CARGO_FEATURE_VIDEO_ENCODE").is_some();
  let audio = std::env::var_os("CARGO_FEATURE_AUDIO").is_some();
  emit_vpx_cfg(&target_os, video, video_encode);
  if audio {
    let opus = build_libopus();
    let ogg = build_libogg();
    build_libopusfile(&opus, &ogg, &target_os);
    // After opusfile, which calls into both: GNU ld resolves static
    // archives left to right (lld and ld64 do not care, so only an
    // aarch64 Linux link shows the order).
    println!("cargo:rustc-link-lib=static=opus");
    println!("cargo:rustc-link-lib=static=ogg");
  }
  if std::env::var_os("CARGO_FEATURE_KTX2").is_some() {
    build_basis();
  }
  emit_wasm_native_cfg(&target_os);
}

/// The `vpx` cfg: libvpx is built and linked here, with the `video` feature
/// on every target but Android, whose codecs are the platform's
/// (`ore::video_codec`). The one place that decides where libvpx links;
/// forge's libvpx code and its tests key on the cfg.
fn emit_vpx_cfg(target_os: &str, video: bool, video_encode: bool) {
  println!("cargo:rustc-check-cfg=cfg(vpx)");
  if target_os != "android" && video {
    build_libvpx(target_os, video_encode);
    println!("cargo:rustc-cfg=vpx");
  }
}

/// The `wasm_native` cfg: the `wasm-native` feature on a target that has
/// wasmtime, which is the manifest's target table for the dependency (64-bit
/// x86 and arm, not iOS) spelled a second time; the two must agree. The
/// feature alone cannot be the cfg, since on the other targets it is on but
/// resolves to nothing, and forge::wasm must then build its wasmi lane.
fn emit_wasm_native_cfg(target_os: &str) {
  println!("cargo:rustc-check-cfg=cfg(wasm_native)");
  let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH not set");
  let has_backend = matches!(target_arch.as_str(), "x86_64" | "aarch64") && target_os != "ios";
  if has_backend && std::env::var_os("CARGO_FEATURE_WASM_NATIVE").is_some() {
    println!("cargo:rustc-cfg=wasm_native");
  }
}

fn build_basis() {
  let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
  let src = manifest_dir.join("vendor").join("basis_universal");
  // The two directories compiled from, not the whole checkout (its demos
  // and test files are most of it and none of our business).
  println!("cargo:rerun-if-changed={}", src.join("encoder").display());
  println!("cargo:rerun-if-changed={}", src.join("transcoder").display());
  println!("cargo:rerun-if-changed={}", src.join("zstd").display());
  if !src.join("transcoder").join("basisu_transcoder.cpp").exists() {
    panic!(
      "forge/vendor/basis_universal is empty; fetch the submodule first:\n  git submodule update --init forge/vendor/basis_universal"
    );
  }
  let mut build = cc::Build::new();
  build
    .cpp(true)
    .std("c++17")
    .warnings(false)
    // Upstream requires it (its CMakeLists.txt says so on line one); MSVC
    // never assumes strict aliasing.
    .flag_if_supported("-fno-strict-aliasing")
    .flag_if_supported("-fvisibility=hidden")
    // The C API asserts on a bad handle or file before returning false; a
    // malformed file must fail the call, not abort the runtime.
    .define("NDEBUG", None);
  for (name, value) in BASIS_DEFINES {
    build.define(name, *value);
  }
  // Android links the NDK's shared C++ runtime (cc's default there), the one
  // runtime every C++ library in the process shares; lattice/Makefile.android
  // stages libc++_shared.so into an APK whose libs link it.
  for file in BASIS_SOURCES {
    build.file(src.join(file));
  }
  build.compile("basisu");
  // After basisu on the link line: it is what refers to the ZSTD_* symbols.
  cc::Build::new()
    .warnings(false)
    .flag_if_supported("-fvisibility=hidden")
    .define("NDEBUG", None)
    .file(src.join(BASIS_ZSTD_SOURCE))
    .compile("basisu_zstd");
}

/// The vendored library source `name` under forge/vendor, checked to be a
/// fetched submodule by the presence of `marker` in it.
fn vendored(name: &str, marker: &str) -> PathBuf {
  let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
  let src = manifest_dir.join("vendor").join(name);
  println!("cargo:rerun-if-changed={}", src.display());
  if !src.join(marker).exists() {
    panic!(
      "forge/vendor/{name} is empty; fetch the {name} submodule first:\n  git submodule update --init forge/vendor/{name}"
    );
  }
  src
}

/// Build libopus into its install dir (lib/ and include/opus/) and add its
/// lib dir to the link search path; main links it, after opusfile.
fn build_libopus() -> PathBuf {
  let src = vendored("opus", "CMakeLists.txt");
  // The library only: no programs, tests, docs or install modules, and a
  // fixed lib dir so the link search path is the same on every distro.
  let mut config = cmake::Config::new(&src);
  config
    .define("OPUS_BUILD_SHARED_LIBRARY", "OFF")
    .define("OPUS_BUILD_PROGRAMS", "OFF")
    .define("OPUS_BUILD_TESTING", "OFF")
    .define("OPUS_INSTALL_PKG_CONFIG_MODULE", "OFF")
    .define("OPUS_INSTALL_CMAKE_CONFIG_MODULE", "OFF")
    .define("CMAKE_INSTALL_LIBDIR", "lib");
  // opus sets CMAKE_MSVC_RUNTIME_LIBRARY itself (overriding the toolchain
  // file): the DLL CRT unless OPUS_STATIC_RUNTIME, and the debug CRT in the
  // Debug config. Rust links the release CRT only, so on MSVC follow
  // crt-static and always build Release.
  if msvc() {
    config.define("OPUS_STATIC_RUNTIME", if crt_static() { "ON" } else { "OFF" }).profile("Release");
  }
  let dst = config.build();
  println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
  dst
}

/// Build libogg into its install dir (lib/ and include/ogg/, the generated
/// config_types.h among the headers) and add its lib dir to the link search
/// path; main links it, after opusfile.
fn build_libogg() -> PathBuf {
  let src = vendored("ogg", "CMakeLists.txt");
  // The library only: no docs, no pkg-config or CMake package files, and a
  // fixed lib dir so the link search path is the same on every distro.
  let mut config = cmake::Config::new(&src);
  config
    .define("BUILD_SHARED_LIBS", "OFF")
    .define("INSTALL_DOCS", "OFF")
    .define("INSTALL_PKG_CONFIG_MODULE", "OFF")
    .define("INSTALL_CMAKE_PACKAGE_MODULE", "OFF")
    .define("CMAKE_INSTALL_LIBDIR", "lib");
  // Release whatever the cargo profile, as for opus: Rust links the release
  // CRT only and a Debug config would pick the debug one.
  if msvc() {
    config.profile("Release");
  }
  let dst = config.build();
  println!("cargo:rustc-link-search=native={}", dst.join("lib").display());
  dst
}

/// The libopusfile sources compiled into forge, relative to the submodule
/// root: the decoder and its Ogg stream layer. http.c is compiled too: its
/// HTTP support is opt-in (OP_ENABLE_HTTP, never defined here) and without
/// it the file holds the stubs opusfile.c's URL openers call.
const OPUSFILE_SOURCES: &[&str] = &["src/opusfile.c", "src/info.c", "src/internal.c", "src/stream.c", "src/http.c"];

/// Compile libopusfile through cc against the libopus and libogg installs.
fn build_libopusfile(opus: &std::path::Path, ogg: &std::path::Path, target_os: &str) {
  let src = vendored("opusfile", "include/opusfile.h");
  let mut build = cc::Build::new();
  build
    .warnings(false)
    .flag_if_supported("-fvisibility=hidden")
    .include(src.join("include"))
    .include(ogg.join("include"))
    .include(opus.join("include").join("opus"));
  // opusfile asks for 64-bit file offsets, under which 32-bit Bionic only
  // declares fseeko/ftello from API 24 (as the *64 renames); the oldest
  // target is 21. The stdio path they serve (op_fopen) is never used here
  // (the reader goes through callbacks), so 32-bit offsets cost nothing.
  let pointer_width = std::env::var("CARGO_CFG_TARGET_POINTER_WIDTH").unwrap_or_default();
  if target_os == "android" && pointer_width == "32" {
    build.define("_FILE_OFFSET_BITS", "32");
  }
  for file in OPUSFILE_SOURCES {
    build.file(src.join(file));
  }
  build.compile("opusfile");
}

fn build_libvpx(target_os: &str, encoder: bool) {
  let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
  let src = manifest_dir.join("vendor").join("libvpx");
  // A submodule bump re-runs this script; make then rebuilds what changed.
  println!("cargo:rerun-if-changed={}", src.display());
  if !src.join("configure").exists() {
    panic!(
      "forge/vendor/libvpx is empty; fetch the libvpx submodule first:\n  git submodule update --init forge/vendor/libvpx"
    );
  }

  let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH not set");
  let msvc = msvc();
  let crt_static = crt_static();
  let target = if msvc { libvpx_msvc_target(&target_arch) } else { libvpx_target(&target_arch, target_os) };
  if matches!(target_arch.as_str(), "x86" | "x86_64") && find_on_path(&["nasm", "yasm"]).is_none() {
    panic!("libvpx needs an assembler for its x86 SIMD code and neither nasm nor yasm is on PATH; install nasm");
  }

  let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR not set"));
  let build_dir = out_dir.join(if encoder { "libvpx-enc" } else { "libvpx" });
  std::fs::create_dir_all(&build_dir).expect("create the libvpx build directory");

  let sh = find_on_path(&["sh"]).unwrap_or_else(|| panic!("libvpx: no sh on PATH; its configure needs a POSIX shell"));
  if !build_dir.join("config.mk").exists() {
    // configure finds its source dir by cutting $0 at the last '/', which a
    // Windows path spelled with backslashes does not have.
    let script = src.join("configure").to_string_lossy().replace('\\', "/");
    let mut configure = Command::new(&sh);
    configure
      .arg(script)
      .arg(format!("--target={target}"))
      .args([
        "--enable-vp9",
        "--enable-vp8",
        "--enable-vp9-decoder",
        "--enable-vp8-decoder",
        "--enable-static",
        "--disable-shared",
        "--enable-pic",
        "--disable-examples",
        "--disable-tools",
        "--disable-docs",
        "--disable-unit-tests",
        "--disable-install-bins",
        "--disable-install-docs",
        "--disable-postproc",
        "--disable-vp9-postproc",
        "--disable-webm-io",
        "--disable-libyuv",
      ])
      .arg(if encoder { "--enable-vp9-encoder" } else { "--disable-vp9-encoder" })
      .arg(if encoder { "--enable-vp8-encoder" } else { "--disable-vp8-encoder" })
      .current_dir(&build_dir);
    if msvc {
      // configure bypasses the compiler for vs targets; msbuild finds cl.
      if crt_static {
        configure.arg("--enable-static-msvcrt");
      }
    } else {
      configure.env("CC", cc::Build::new().get_compiler().path());
      if ios_simulator() {
        ios_simulator_flags(&mut configure);
      }
    }
    run("configure libvpx", &mut configure);
  }

  let jobs = std::env::var("NUM_JOBS").unwrap_or_else(|_| "1".to_string());
  if msvc {
    build_libvpx_msbuild(&build_dir, &sh, &target_arch, crt_static, &jobs);
    return;
  }
  run("make libvpx", Command::new("make").arg(format!("-j{jobs}")).current_dir(&build_dir));

  println!("cargo:rustc-link-search=native={}", build_dir.display());
  println!("cargo:rustc-link-lib=static=vpx");
}

/// The MSVC half of the libvpx build: make generates the solution and the
/// rtcd/config headers, msbuild compiles the `vpx` project (not the rate
/// control library next to it) in its Release config (see the header on
/// the CRT) into <platform>/Release/vpx{mt,md}.lib.
fn build_libvpx_msbuild(
  build_dir: &std::path::Path,
  sh: &std::path::Path,
  target_arch: &str,
  crt_static: bool,
  jobs: &str,
) {
  // The POSIX make next to the sh (see the header on why not PATH's make).
  let make = sh.with_file_name(format!("make{}", std::env::consts::EXE_SUFFIX));
  if !make.is_file() {
    panic!(
      "libvpx: no make next to {}; install it into that environment (MSYS2: pacman -S make diffutils)",
      sh.display()
    );
  }
  run(
    "generate the libvpx solution",
    Command::new(&make).arg("NO_LAUNCH_DEVENV=1").arg(format!("-j{jobs}")).current_dir(build_dir),
  );

  let target = std::env::var("TARGET").expect("TARGET not set");
  let mut msbuild = cc::windows_registry::find(&target, "msbuild.exe")
    .unwrap_or_else(|| panic!("libvpx: msbuild.exe not found; install Visual Studio Build Tools"));
  let platform = match target_arch {
    "x86_64" => "x64",
    "aarch64" => "ARM64",
    _ => panic!("libvpx: no msbuild platform for {target_arch}"),
  };
  // The Release projects compile /GL, whose objects are LTCG IL with no COFF
  // symbols: rustc bundles the archive into the rlib and every vpx_* symbol
  // comes out unresolved. A global property overrides the project's.
  msbuild
    .args(["vpx.sln", "-t:vpx", "-nologo", "-v:minimal", "-p:Configuration=Release"])
    .arg("-p:WholeProgramOptimization=false")
    .arg(format!("-p:Platform={platform}"))
    .arg(format!("-m:{jobs}"))
    .current_dir(build_dir);
  run("msbuild libvpx", &mut msbuild);

  let lib = if crt_static { "vpxmt" } else { "vpxmd" };
  println!("cargo:rustc-link-search=native={}", build_dir.join(platform).join("Release").display());
  println!("cargo:rustc-link-lib=static={lib}");
}

/// The libvpx configure target for an MSVC Rust target: the vs<N> variant
/// of the installed Visual Studio, whose toolset the generated projects
/// name. libvpx v1.17 has vs14 through vs18.
fn libvpx_msvc_target(arch: &str) -> String {
  use cc::windows_registry::VsVers;
  let vs = match cc::windows_registry::find_vs_version() {
    Ok(VsVers::Vs14) => 14,
    Ok(VsVers::Vs15) => 15,
    Ok(VsVers::Vs16) => 16,
    Ok(VsVers::Vs17) => 17,
    Ok(VsVers::Vs18) => 18,
    Ok(other) => panic!("libvpx: Visual Studio {other:?} is newer than the vs targets this script knows; add it"),
    Err(error) => panic!("libvpx: no Visual Studio found: {error}"),
  };
  let arch = match arch {
    "x86_64" => "x86_64-win64",
    "aarch64" => "arm64-win64",
    _ => panic!("libvpx: no Windows target for {arch}"),
  };
  format!("{arch}-vs{vs}")
}

/// The libvpx configure target for the Rust target. The darwin suffix is the
/// Darwin kernel major (20 = macOS 11, the oldest macOS Rust itself
/// supports); libvpx only uses it for the deployment-target flag. The
/// un-numbered darwin target is the iOS device one (NEON, the iphoneos SDK
/// through xcrun). libvpx has no arm64 simulator target and its darwin one
/// forces the device SDK, so the simulator builds generic C with the target
/// compiler's flags (see ios_simulator_flags).
fn libvpx_target(arch: &str, os: &str) -> String {
  let target = match (arch, os) {
    ("x86_64", "linux") => "x86_64-linux-gcc",
    ("x86", "linux") => "x86-linux-gcc",
    ("aarch64", "linux") => "arm64-linux-gcc",
    ("arm", "linux") => "armv7-linux-gcc",
    ("x86_64", "macos") => "x86_64-darwin20-gcc",
    ("aarch64", "macos") => "arm64-darwin20-gcc",
    ("aarch64", "ios") if !ios_simulator() => "arm64-darwin-gcc",
    (_, "windows") => panic!("libvpx: only the MSVC Windows targets are wired; build without the video feature"),
    _ => "generic-gnu",
  };
  target.to_string()
}

/// Whether the Rust target is an iOS simulator one.
fn ios_simulator() -> bool {
  std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "ios")
    && std::env::var("CARGO_CFG_TARGET_ABI").is_ok_and(|abi| abi == "sim")
}

/// Point libvpx's generic configure at the iOS simulator: the target
/// compiler's flags (`-target arm64-apple-ios-sim`, the simulator sysroot)
/// for compiling and for its link probes, and that compiler as the linker,
/// since the generic default (`gcc`) links for the host. configure appends
/// its own flags to CFLAGS and LDFLAGS from the environment.
fn ios_simulator_flags(configure: &mut Command) {
  let compiler = cc::Build::new().get_compiler();
  let flags = compiler.cflags_env();
  configure.env("CFLAGS", &flags).env("LDFLAGS", &flags).env("LD", compiler.path());
}

/// Whether the Rust target is a Windows MSVC one.
fn msvc() -> bool {
  std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc")
}

/// Whether the Rust target links the C runtime statically (/MT on MSVC).
fn crt_static() -> bool {
  std::env::var("CARGO_CFG_TARGET_FEATURE")
    .map(|features| features.split(',').any(|feature| feature == "crt-static"))
    .unwrap_or(false)
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
  let path = std::env::var_os("PATH")?;
  let suffix = std::env::consts::EXE_SUFFIX;
  std::env::split_paths(&path)
    .find_map(|dir| names.iter().map(|n| dir.join(format!("{n}{suffix}"))).find(|p| p.is_file()))
}

fn run(what: &str, command: &mut Command) {
  let output = command.output().unwrap_or_else(|e| panic!("{what}: failed to start: {e}"));
  if !output.status.success() {
    panic!(
      "{what} failed ({}):\n{}\n{}",
      output.status,
      String::from_utf8_lossy(&output.stdout),
      String::from_utf8_lossy(&output.stderr)
    );
  }
}
