//! Thread placement: the priority tier and the cores the OS gives the
//! calling thread, and the name the platform sees it under. ore names what
//! the OS gives, not who asks: a thread that owns a present deadline raises
//! itself to `Tier::Deadline`, a frame-building thread to
//! `Tier::Interactive`, a worker whose bursts are lag the user sees (a sort
//! worker) takes `place_burst_worker`, and a long-lived thread that per-thread
//! reads look for by name calls `keep_name`. A `ThreadRef` places a thread on
//! the fast cores from any thread of the process, and `release` keeps a
//! thread from inheriting such a placement; every other call acts on the
//! calling thread only. All are best-effort: what the OS refuses is logged at
//! debug and the thread runs as it was.

use std::sync::OnceLock;

/// Keep the calling thread's name for the rest of its life, where the
/// platform would rename it. On Android a thread's first attach to the
/// JavaVM names it: ART renames the native thread after the attach's
/// arguments, so an attach without a name (SDL's, the first time one of
/// its JNI-backed calls runs on the thread, or a library's on the jni
/// crate's defaults) turns a named thread into `Thread-N` in `top -H`,
/// simpleperf and `/proc/<pid>/task/*/comm`. This attaches the thread under
/// its own name for the rest of its life, so every later attach finds it
/// attached and renames nothing; it is detached when it ends.
///
/// A long-lived thread the engine names calls it once, before anything on
/// the thread can reach the JavaVM (SDL included), which in practice means
/// at the thread's start: an attach that comes before it has named the
/// thread already. A thread that does not
/// call it keeps its name only if ore's own attach (a facility call on it)
/// is its first.
///
/// It does nothing when no JavaVM is published (none yet, or the publish
/// failed: `android::init_context` in `Platform::init` on the activity
/// path, `android::publish_raw` at the windowless entry), when the thread
/// is attached already, or when the thread has no name; such a thread is
/// named by its first attach, whoever makes it. A refused attach is logged
/// at debug, and the thread runs on. A no-op on every other platform, where
/// nothing renames a thread.
pub fn keep_name() {
  #[cfg(target_os = "android")]
  crate::android::keep_thread_name();
}

/// The prefix of a kernel thread name (the bytes `PR_GET_NAME` answers,
/// its NUL cut off) that an attach to the JavaVM passes as the thread's
/// name. It ends at the first invalid UTF-8 byte and before the first
/// character above U+FFFF, whichever comes first, so its bytes are the same
/// in UTF-8 and in the modified UTF-8 the attach is encoded in (the jni
/// crate's `JNIString`): modified UTF-8 writes a character above U+FFFF as
/// a surrogate pair of six bytes where UTF-8 has four, and U+0000 as two
/// bytes where UTF-8 has one, and a name read through a C string holds no
/// U+0000. The name therefore never grows at the attach, and ART's own cut
/// at 15 bytes cannot land inside a surrogate pair; a lossy conversion
/// would instead add a three-byte replacement character. The kernel's own
/// cut at 15 bytes can land inside a multi-byte character, and the prefix
/// drops that partial character. None when the prefix is empty: an empty
/// name, or one that starts with an invalid byte or a character above
/// U+FFFF.
#[cfg(any(target_os = "android", test))]
pub(crate) fn kernel_name_prefix(bytes: &[u8]) -> Option<&str> {
  let name = match std::str::from_utf8(bytes) {
    Ok(name) => name,
    // The bytes before `valid_up_to` are valid UTF-8 by its contract, so
    // the fallback is never taken.
    Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default(),
  };
  // A character that UTF-16 writes as a surrogate pair is one that
  // modified UTF-8 writes as two three-byte surrogates.
  let name = name.find(|c: char| c.len_utf16() > 1).map_or(name, |end| &name[..end]);
  (!name.is_empty()).then_some(name)
}

/// The priority tiers a thread can raise itself to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
  /// A thread that owns a present deadline (a raster thread).
  Deadline,
  /// A thread whose work feeds the deadline (a frame-building thread), one
  /// step below `Deadline`.
  Interactive,
}

/// The nice value of a `Tier::Deadline` thread on Android and Linux: what
/// Android's HWUI render thread runs at.
#[cfg(any(target_os = "android", target_os = "linux"))]
const DEADLINE_NICE: i32 = -8;

/// The nice value of a `Tier::Interactive` thread on Android and Linux:
/// what Android's HWUI UI tier runs at, one step below `DEADLINE_NICE`.
#[cfg(any(target_os = "android", target_os = "linux"))]
const INTERACTIVE_NICE: i32 = -4;

/// Raise the calling thread to the platform's frame/display priority so
/// background processes cannot preempt it mid-frame; `Tier::Deadline` for
/// the thread that owns the present deadline (a raster thread),
/// `Tier::Interactive` for the frame-building tier (a UI thread). This is
/// what OS render threads themselves run at (Android HWUI -4/-8, macOS
/// user-interactive QoS, Windows above-normal). Measured on the 2017
/// MediaTek TV: system services (cast_shell V8 GC) preempted
/// default-priority frame threads ~once a second, each a visible dropped
/// frame; the boost cut drops ~10x
/// (okf/backlog/android-surface-swap-latency.md). Best-effort everywhere:
/// Android sanctions it, desktop Linux typically denies negative nice to
/// unprivileged processes (EPERM, logged at debug and harmless), macOS and
/// Windows always accept their calls.
pub fn raise(tier: Tier) {
  #[cfg(any(target_os = "android", target_os = "linux"))]
  thread_nice(match tier {
    Tier::Deadline => DEADLINE_NICE,
    Tier::Interactive => INTERACTIVE_NICE,
  });
  #[cfg(any(target_os = "macos", target_os = "ios"))]
  {
    let class = match tier {
      Tier::Deadline => libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
      Tier::Interactive => libc::qos_class_t::QOS_CLASS_USER_INITIATED,
    };
    // SAFETY: sets the QoS class of the calling thread only; the class is
    // a valid constant and 0 is the default relative priority.
    if unsafe { libc::pthread_set_qos_class_self_np(class, 0) } != 0 {
      log::debug!("[ore] pthread_set_qos_class_self_np failed");
    }
  }
  #[cfg(target_os = "windows")]
  {
    use windows_sys::Win32::System::Threading::{
      GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
    };
    let priority = match tier {
      Tier::Deadline => THREAD_PRIORITY_HIGHEST,
      Tier::Interactive => THREAD_PRIORITY_ABOVE_NORMAL,
    };
    // SAFETY: GetCurrentThread returns the calling thread's pseudo-handle,
    // always valid and never closed; the priority is a valid constant.
    if unsafe { SetThreadPriority(GetCurrentThread(), priority) } == 0 {
      log::debug!("[ore] SetThreadPriority({priority}) failed");
    }
  }
  #[cfg(not(any(
    target_os = "android",
    target_os = "linux",
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
  )))]
  let _ = tier;
}

/// The nice value of a burst worker on Android and Linux: between the
/// `Tier::Interactive` -4 and the default 0, so the frame tier keeps its
/// precedence over the worker and the worker has its own over the
/// process's background threads. A thread inherits its spawner's nice, so
/// for a worker a frame-building thread starts this is a step down, not a
/// boost. SDL's own `SDL_THREAD_PRIORITY_HIGH` is -10 there, above the
/// `Tier::Deadline` thread, which is why the worker does not use it.
const BURST_WORKER_NICE: i32 = -2;

/// The utilization floor a burst worker asks the scheduler for, on the
/// kernel's 0..1024 capacity scale; 1024 is the largest core at its top
/// clock. A worker that runs tens of milliseconds a few times a second has
/// a low average utilization, and an energy-aware scheduler answers that
/// average with a little core at a low clock; the floor replaces the
/// average with what the burst needs.
const BURST_WORKER_UTIL_MIN: u32 = 1024;

/// The placement `place_burst_worker` gave a thread, kept so the thread
/// can re-assert it: the nice value and the utilization floor stick, but a
/// hard affinity does not survive a cpuset move (Android rewrites a
/// thread's allowed cores when the app changes between its top-app,
/// foreground and background groups, and the Pixel 7 returns from the
/// background with the pin gone), so a pinned worker calls `reassert`
/// before each job. While the app sits in a group without the pinned cores
/// the re-pin fails and the thread runs where the group allows; the next
/// job in the top-app group restores it.
pub struct Placement {
  /// The thread to pin again; None when it was not pinned.
  pinned: Option<ThreadRef>,
}

impl Placement {
  /// Re-apply the pin, when there is one.
  pub fn reassert(&self) {
    if let Some(thread) = self.pinned {
      thread.place(Cores::Fast);
    }
  }
}

/// Give the calling thread the placement of a burst worker: a thread whose
/// duration is lag the user sees but never a frame's deadline (a sort
/// worker: the splat order lags the camera by one sort). Below the frame
/// tiers (`raise`) and above the default, on a performance core: on Linux
/// a nice value plus a utilization floor through `sched_setattr`, and
/// where the floor is refused a hard affinity to the cores above the
/// smallest capacity. Android refuses the floor by policy (its kernel
/// makes any clamp change depend on CAP_SYS_NICE, which no app has), so
/// there the pin is the placement; measured on the Pixel 7 it is what
/// moves the sort, nice alone moves nothing. macOS places by QoS and a
/// thread at the default QoS already runs on the performance cores;
/// Windows has no placement hint; both are no-ops. Best-effort everywhere,
/// like `raise`: desktop Linux denies the nice, and the floor only costs
/// clock on a uniform CPU.
pub fn place_burst_worker() -> Placement {
  // The spawner's placement is not the worker's: where the floor is taken
  // the scheduler chooses among all cores.
  release();
  thread_nice(BURST_WORKER_NICE);
  if thread_util_min(BURST_WORKER_UTIL_MIN) {
    return Placement { pinned: None };
  }
  let thread = ThreadRef::current();
  if thread.place(Cores::Fast) {
    log::debug!("[ore] burst worker pinned to the fast cores");
    Placement { pinned: Some(thread) }
  } else {
    Placement { pinned: None }
  }
}

/// Set the calling thread's nice value (Android and Linux; a no-op
/// elsewhere). Whether the kernel accepted it: desktop Linux typically
/// denies a negative value to an unprivileged process (EPERM, logged at
/// debug and harmless).
fn thread_nice(nice: i32) -> bool {
  #[cfg(any(target_os = "android", target_os = "linux"))]
  {
    // SAFETY: gettid has no preconditions and names the calling thread.
    let tid = unsafe { libc::gettid() };
    // SAFETY: setpriority on PRIO_PROCESS with a thread id changes that
    // one thread's nice value; it reads and writes no memory of ours.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, nice) } != 0 {
      log::debug!("[ore] setpriority({nice}) not permitted for thread {tid}");
      return false;
    }
    true
  }
  #[cfg(not(any(target_os = "android", target_os = "linux")))]
  {
    let _ = nice;
    false
  }
}

/// Ask the scheduler for a utilization floor for the calling thread
/// (Linux 5.3 and later with utilization clamping): `util` on the 0..1024
/// capacity scale, the policy and the nice value left as they are. Whether
/// the kernel took it: a kernel without the clamp refuses (ENOSYS,
/// EOPNOTSUPP or EINVAL) and Android refuses an unprivileged caller
/// (EPERM), both logged at debug.
fn thread_util_min(util: u32) -> bool {
  #[cfg(any(target_os = "android", target_os = "linux"))]
  {
    // `struct sched_attr` with the clamp fields (SCHED_ATTR_SIZE_VER1); the
    // libc crate declares the older, shorter version and no wrapper.
    #[repr(C)]
    struct SchedAttr {
      size: u32,
      sched_policy: u32,
      sched_flags: u64,
      sched_nice: i32,
      sched_priority: u32,
      sched_runtime: u64,
      sched_deadline: u64,
      sched_period: u64,
      sched_util_min: u32,
      sched_util_max: u32,
    }
    const SCHED_ATTR_SIZE_VER1: u32 = 56;
    const SCHED_FLAG_KEEP_POLICY: u64 = 0x08;
    const SCHED_FLAG_KEEP_PARAMS: u64 = 0x10;
    const SCHED_FLAG_UTIL_CLAMP_MIN: u64 = 0x20;
    let attr = SchedAttr {
      size: SCHED_ATTR_SIZE_VER1,
      sched_policy: 0,
      sched_flags: SCHED_FLAG_KEEP_POLICY | SCHED_FLAG_KEEP_PARAMS | SCHED_FLAG_UTIL_CLAMP_MIN,
      sched_nice: 0,
      sched_priority: 0,
      sched_runtime: 0,
      sched_deadline: 0,
      sched_period: 0,
      sched_util_min: util,
      sched_util_max: 0,
    };
    let calling_thread: libc::pid_t = 0;
    let flags: libc::c_uint = 0;
    // SAFETY: the kernel reads `attr.size` bytes from a live, fully
    // initialized struct laid out as SCHED_ATTR_SIZE_VER1, and changes only
    // the calling thread (pid 0).
    if unsafe { libc::syscall(libc::SYS_sched_setattr, calling_thread, &attr as *const SchedAttr, flags) } != 0 {
      log::debug!("[ore] sched_setattr(util_min={util}) refused: {}", std::io::Error::last_os_error());
      return false;
    }
    true
  }
  #[cfg(not(any(target_os = "android", target_os = "linux")))]
  {
    let _ = util;
    false
  }
}

/// Which cores a thread may run on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cores {
  /// The cores above the smallest capacity (`CoreMap::fast`).
  Fast,
  /// Every core this process may use: the scheduler places it.
  All,
}

/// A thread of this process, to place it from any other one. Two threads
/// that run at the same time are never equal. On Android and Linux it is the
/// kernel's thread id, which a new thread can get once this one ended: drop
/// it when the thread ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadRef {
  #[cfg(any(target_os = "android", target_os = "linux"))]
  tid: libc::pid_t,
  // Nothing is placed here: only which thread it is.
  #[cfg(not(any(target_os = "android", target_os = "linux")))]
  id: std::thread::ThreadId,
}

impl ThreadRef {
  /// The calling thread.
  pub fn current() -> Self {
    ThreadRef {
      // SAFETY: gettid has no preconditions and names the calling thread.
      #[cfg(any(target_os = "android", target_os = "linux"))]
      tid: unsafe { libc::gettid() },
      #[cfg(not(any(target_os = "android", target_os = "linux")))]
      id: std::thread::current().id(),
    }
  }

  /// Let the thread run on `cores` only. Whether it is placed there now: a
  /// CPU of one kind of core has no fast ones, and its threads are never
  /// touched; the kernel refuses a set with no core that the thread's cpuset
  /// allows. Android and Linux on a CPU whose cores report a capacity; false
  /// elsewhere (macOS and iOS place by the QoS `raise` sets, Windows by its
  /// own scheduler). A cpuset move takes the placement away (see
  /// `Placement`), and a thread inherits its spawner's (see `release`).
  pub fn place(self, cores: Cores) -> bool {
    core_map().place(self, cores)
  }
}

/// Give the calling thread every core, when a thread on the fast cores
/// started it: a thread inherits its spawner's affinity, and a worker that
/// did would compete with the frame threads for the cores they were given,
/// and stay there when they leave. (`released` is for a start that is not
/// ours, a child process or a library's thread.) A thread a frame-building thread can
/// start calls it first, unless it takes a placement of its own;
/// `spawn_worker` does.
pub fn release() {
  core_map().place(ThreadRef::current(), Cores::All);
}

/// Start the worker thread `name` that runs `work`, on every core whatever
/// its spawner's placement (`release`). How this workspace starts a thread
/// that is not a frame thread and has no need of its own (a stack size, a
/// placement).
pub fn spawn_worker<T: Send + 'static>(
  name: impl Into<String>,
  work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<T>> {
  std::thread::Builder::new().name(name.into()).spawn(move || {
    release();
    work()
  })
}

/// Run `start` with the calling thread on every core, then put its affinity
/// back. For a child process and for a call in which a library starts a
/// thread (SDL's audio and camera devices): both inherit the affinity of the
/// calling thread and have no first statement of ours to `release` in.
pub fn released<T>(start: impl FnOnce() -> T) -> T {
  core_map().released(start)
}

/// The cores of this machine by what they can do. `fast` is empty on a
/// uniform CPU and where the kernel does not say.
pub(crate) struct CoreMap {
  all: Vec<usize>,
  fast: Vec<usize>,
}

impl CoreMap {
  /// The map of a CPU with these cores and capacities. The fast cores are
  /// those above the smallest capacity: the mid and the big ones of a CPU
  /// with three clusters.
  pub(crate) fn new(capacities: &[(usize, u32)]) -> Self {
    let least = capacities.iter().map(|&(_, capacity)| capacity).min().unwrap_or(0);
    CoreMap {
      all: capacities.iter().map(|&(core, _)| core).collect(),
      fast: capacities.iter().filter(|&&(_, capacity)| capacity > least).map(|&(core, _)| core).collect(),
    }
  }

  #[cfg(test)]
  pub(crate) fn fast(&self) -> &[usize] {
    &self.fast
  }

  pub(crate) fn place(&self, thread: ThreadRef, cores: Cores) -> bool {
    if self.fast.is_empty() {
      return false;
    }
    set_affinity(
      thread,
      match cores {
        Cores::Fast => &self.fast,
        Cores::All => &self.all,
      },
    )
  }

  pub(crate) fn released<T>(&self, start: impl FnOnce() -> T) -> T {
    let thread = ThreadRef::current();
    let before = if self.fast.is_empty() { Vec::new() } else { affinity(thread) };
    if before.is_empty() || !self.place(thread, Cores::All) {
      return start();
    }
    let started = start();
    set_affinity(thread, &before);
    started
  }
}

/// This machine's cores, from the kernel's per-cpu `cpu_capacity` (Android
/// and Linux): on the Pixel 7 the two mid and two big cores beside four
/// little ones. Read once. Empty without the files. On Linux only the cores
/// the process was started on count (its main thread's affinity, which
/// nothing here changes), so a `taskset` holds. Android has no such choice,
/// and its answer would be the scheduling group of the moment.
fn core_map() -> &'static CoreMap {
  static MAP: OnceLock<CoreMap> = OnceLock::new();
  MAP.get_or_init(|| {
    #[cfg_attr(not(any(target_os = "android", target_os = "linux")), allow(unused_mut))]
    let mut capacities: Vec<(usize, u32)> = Vec::new();
    #[cfg(any(target_os = "android", target_os = "linux"))]
    for core in 0..CPU_SET_CORES {
      let Ok(text) = std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{core}/cpu_capacity")) else { break };
      let Ok(capacity) = text.trim().parse::<u32>() else { break };
      capacities.push((core, capacity));
    }
    #[cfg(target_os = "linux")]
    {
      // SAFETY: getpid has no preconditions; the process id is the main
      // thread's thread id.
      let started_on = affinity(ThreadRef { tid: unsafe { libc::getpid() } });
      capacities.retain(|(core, _)| started_on.is_empty() || started_on.contains(core));
    }
    CoreMap::new(&capacities)
  })
}

/// How many cores a `cpu_set_t` can name.
#[cfg(any(target_os = "android", target_os = "linux"))]
const CPU_SET_CORES: usize = std::mem::size_of::<libc::cpu_set_t>() * 8;

/// Let `thread` run on `cores` only (Android and Linux; false elsewhere).
/// Whether the kernel took it: it refuses a set with no core the thread's
/// cpuset allows (EINVAL) and a thread that ended (ESRCH), both logged at
/// debug.
pub(crate) fn set_affinity(thread: ThreadRef, cores: &[usize]) -> bool {
  #[cfg(any(target_os = "android", target_os = "linux"))]
  {
    // SAFETY: cpu_set_t is a plain bit array; all zeroes is the empty set.
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    for &core in cores.iter().filter(|&&core| core < CPU_SET_CORES) {
      // SAFETY: CPU_SET writes one bit of the live `set`, inside its size.
      unsafe { libc::CPU_SET(core, &mut set) };
    }
    // SAFETY: the kernel reads size_of::<cpu_set_t>() bytes from the live
    // `set` and changes only the affinity of the thread `tid`.
    if unsafe { libc::sched_setaffinity(thread.tid, std::mem::size_of::<libc::cpu_set_t>(), &set) } != 0 {
      log::debug!("[ore] sched_setaffinity({cores:?}) refused: {}", std::io::Error::last_os_error());
      return false;
    }
    true
  }
  #[cfg(not(any(target_os = "android", target_os = "linux")))]
  {
    let _ = (thread, cores);
    false
  }
}

/// The cores `thread` may run on; empty when the kernel does not say, and
/// off Android and Linux.
pub(crate) fn affinity(thread: ThreadRef) -> Vec<usize> {
  #[cfg(any(target_os = "android", target_os = "linux"))]
  {
    // SAFETY: cpu_set_t is a plain bit array; all zeroes is the empty set.
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    // SAFETY: the kernel writes at most size_of::<cpu_set_t>() bytes into
    // the live `set`.
    if unsafe { libc::sched_getaffinity(thread.tid, std::mem::size_of::<libc::cpu_set_t>(), &mut set) } != 0 {
      log::debug!("[ore] sched_getaffinity failed: {}", std::io::Error::last_os_error());
      return Vec::new();
    }
    // SAFETY: CPU_ISSET reads one bit of the live `set`, inside its size.
    (0..CPU_SET_CORES).filter(|&core| unsafe { libc::CPU_ISSET(core, &set) }).collect()
  }
  #[cfg(not(any(target_os = "android", target_os = "linux")))]
  {
    let _ = thread;
    Vec::new()
  }
}
