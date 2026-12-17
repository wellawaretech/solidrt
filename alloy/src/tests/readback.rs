// The async readback's driver rule (gl::readback): pixel-pack buffers are
// used everywhere but on the Android emulator's VMware/Gallium translator
// (gpu-driver-faults.md, chromium 93), matched by GL_VENDOR and
// GL_RENDERER as upstream matches it. The reads themselves run on the real
// GL path in tests/gpu_async_jobs.rs.

use crate::gl::pack_readback_works;

#[test]
fn pack_buffers_are_refused_only_on_the_emulator_translator() {
  assert!(!pack_readback_works("VMware, Inc.", "Gallium 0.4 on SVGA3D; build: RELEASE;"));
  assert!(pack_readback_works("VMware, Inc.", "llvmpipe (LLVM 19.1.7, 256 bits)"));
  assert!(pack_readback_works("Mesa", "llvmpipe (LLVM 19.1.7, 256 bits)"));
  assert!(pack_readback_works("Qualcomm", "Adreno (TM) 610"));
  assert!(pack_readback_works(
    "Google Inc. (NVIDIA)",
    "ANGLE (NVIDIA, NVIDIA GeForce GTX 1650 Direct3D11 vs_5_0 ps_5_0, D3D11)"
  ));
}
