//! The allocator's return threshold: large buffers go back to the system
//! the moment they are freed (`return_large_allocations`).

/// The size from which glibc serves an allocation as a mapping of its own,
/// which goes back to the system the moment it is freed: glibc's own
/// default, 128 KiB.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const GLIBC_MMAP_THRESHOLD: libc::c_int = 128 * 1024;

/// Make the process give large buffers back to the system when they are
/// freed. Call once, at startup.
///
/// glibc does that for an allocation above its mmap threshold, but it
/// raises the threshold by itself each time such a block is freed (up to
/// 32 MiB), after which buffers the size of a texture or a decoded image
/// come from the arena heaps, which shrink only from their top: a burst
/// of them at load leaves the process as large as its peak for good.
/// Setting the threshold, even to its default, switches the adjustment
/// off. Measured on a 69 texture model: 110 MB kept without, 15 MB with,
/// and no cost to the frame that this machine could resolve.
///
/// glibc only. The other platforms' allocators do not have the
/// adjustment, and this does nothing there.
pub fn return_large_allocations() {
  #[cfg(all(target_os = "linux", target_env = "gnu"))]
  // SAFETY: mallopt sets a parameter of the allocator; it takes no pointer
  // and may be called at any time. A refusal (0) leaves the default
  // behavior, which is what there was before.
  unsafe {
    libc::mallopt(libc::M_MMAP_THRESHOLD, GLIBC_MMAP_THRESHOLD);
  }
}
