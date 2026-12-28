use crate::threads::{kernel_name_prefix, CoreMap, ThreadRef};

/// The bytes of a thread name the kernel keeps: `TASK_COMM_LEN` less its
/// NUL.
const KERNEL_NAME_MAX: usize = 15;

// A Rust thread name as the kernel holds it: cut at KERNEL_NAME_MAX bytes,
// wherever that lands.
fn kernel_cut(name: &str) -> &[u8] {
  &name.as_bytes()[..name.len().min(KERNEL_NAME_MAX)]
}

#[test]
fn two_running_threads_are_never_equal() {
  let own = ThreadRef::current();
  assert_eq!(own, ThreadRef::current());
  let other = std::thread::spawn(ThreadRef::current).join().expect("the thread names itself");
  assert_ne!(own, other);
}

#[test]
fn an_ascii_name_is_kept_whole() {
  assert_eq!(kernel_name_prefix(kernel_cut("sol-ui")), Some("sol-ui"));
}

#[test]
fn a_name_of_the_kernel_limit_is_kept_whole() {
  let name = "isolate:abcdefg";
  assert_eq!(name.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(kernel_cut(name)), Some(name));
}

#[test]
fn a_cut_inside_a_two_byte_character_drops_that_character() {
  // 14 ASCII bytes, then the two bytes of U+00E9: the cut keeps the first.
  let cut = kernel_cut("isolate:abcdef\u{e9}");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:abcdef"));
}

#[test]
fn a_cut_inside_a_three_byte_character_drops_that_character() {
  // 13 ASCII bytes, then the three bytes of U+20AC: the cut keeps two.
  let cut = kernel_cut("isolate:abcde\u{20ac}");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:abcde"));
}

#[test]
fn an_empty_name_is_no_name() {
  assert_eq!(kernel_name_prefix(b""), None);
}

#[test]
fn a_name_invalid_from_its_first_byte_is_no_name() {
  // A lone continuation byte, then one that is never UTF-8.
  assert_eq!(kernel_name_prefix(b"\x80sol"), None);
  assert_eq!(kernel_name_prefix(b"\xffsol"), None);
}

#[test]
fn a_whole_four_byte_character_ends_the_name_before_it() {
  // 9 ASCII bytes, then the four bytes of U+1F600, then two more ASCII
  // bytes, all inside the kernel's limit: modified UTF-8 would write the
  // character as six bytes, so the prefix ends before it.
  let cut = kernel_cut("isolate:a\u{1f600}bc");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:a"));
}

#[test]
fn a_cut_inside_a_four_byte_character_drops_that_character() {
  // 13 ASCII bytes, then the four bytes of U+1F600: the cut keeps two.
  let cut = kernel_cut("isolate:abcde\u{1f600}");
  assert_eq!(cut.len(), KERNEL_NAME_MAX);
  assert_eq!(kernel_name_prefix(cut), Some("isolate:abcde"));
}

#[test]
fn a_name_of_only_a_four_byte_character_is_no_name() {
  assert_eq!(kernel_name_prefix("\u{1f600}".as_bytes()), None);
}

#[test]
fn a_name_valid_again_after_an_invalid_byte_ends_at_that_byte() {
  assert_eq!(kernel_name_prefix(b"ab\xffcd"), Some("ab"));
}

#[test]
fn the_fast_cores_are_those_above_the_smallest_capacity() {
  let three_clusters = [(0, 158), (1, 158), (2, 572), (3, 1024)];
  assert_eq!(CoreMap::new(&three_clusters).fast(), [2, 3]);
  let big_first = [(0, 1024), (1, 572)];
  assert_eq!(CoreMap::new(&big_first).fast(), [0]);
}

#[test]
fn a_uniform_or_unknown_cpu_has_no_fast_cores() {
  assert!(CoreMap::new(&[(0, 1024), (1, 1024)]).fast().is_empty());
  assert!(CoreMap::new(&[]).fast().is_empty());
}

// The affinity calls against the kernel. The map is the test's own (the
// first core this process may use counts as fast), so they hold on a machine
// whose cores are all alike. Each runs on a thread of its own: the placement
// ends with it.
#[cfg(target_os = "linux")]
mod placement {
  use std::sync::mpsc::channel;

  use crate::threads::{affinity, CoreMap, Cores, ThreadRef};

  const SLOW: u32 = 1;
  const FAST: u32 = 2;

  // The cores the test may use, and a map in which the first is the fast one.
  fn machine() -> Option<(Vec<usize>, CoreMap)> {
    let allowed = affinity(ThreadRef::current());
    let capacities: Vec<_> = allowed.iter().enumerate().map(|(i, &c)| (c, if i == 0 { FAST } else { SLOW })).collect();
    (allowed.len() > 1).then(|| (allowed, CoreMap::new(&capacities)))
  }

  #[test]
  fn a_thread_is_placed_and_released_from_another_one() {
    let Some((allowed, map)) = machine() else { return };
    let (tell, told) = channel();
    let (end, ended) = channel::<()>();
    let thread = std::thread::spawn(move || {
      tell.send(ThreadRef::current()).expect("the test waits for the thread");
      ended.recv().ok();
    });
    let other = told.recv().expect("the thread names itself");
    assert!(map.place(other, Cores::Fast));
    assert_eq!(affinity(other), allowed[..1]);
    assert_eq!(affinity(ThreadRef::current()), allowed);
    assert!(map.place(other, Cores::All));
    assert_eq!(affinity(other), allowed);
    end.send(()).expect("the thread waits for its end");
    thread.join().expect("the placed thread ends");
  }

  #[test]
  fn a_thread_started_inside_released_does_not_inherit() {
    let Some((allowed, map)) = machine() else { return };
    let started = std::thread::spawn(move || {
      map.place(ThreadRef::current(), Cores::Fast);
      let own = || affinity(ThreadRef::current());
      let inherits = std::thread::spawn(own).join().expect("the plain thread ends");
      let free = map.released(|| std::thread::spawn(own)).join().expect("the released thread ends");
      (inherits, free, own())
    });
    let (inherits, free, after) = started.join().expect("the pinned thread ends");
    assert_eq!(inherits, allowed[..1]);
    assert_eq!(free, allowed);
    assert_eq!(after, allowed[..1], "the spawner keeps its placement");
  }

  #[test]
  fn a_child_process_started_inside_released_does_not_inherit() {
    let Some((allowed, map)) = machine() else { return };
    // The child's own view of its cores, one line of the kernel's.
    let cores_of_child = || {
      let mut child = std::process::Command::new("grep");
      let output = child.args(["Cpus_allowed_list", "/proc/self/status"]).output().expect("grep runs");
      String::from_utf8(output.stdout).expect("the kernel writes ASCII")
    };
    let unplaced = cores_of_child();
    let (inherits, free) = std::thread::spawn(move || {
      map.place(ThreadRef::current(), Cores::Fast);
      (cores_of_child(), map.released(cores_of_child))
    })
    .join()
    .expect("the pinned thread ends");
    assert_eq!(inherits.split_whitespace().last(), Some(allowed[0].to_string().as_str()));
    assert_eq!(free, unplaced);
  }

  #[test]
  fn a_uniform_cpu_is_never_touched() {
    let Some((allowed, _)) = machine() else { return };
    let capacities: Vec<_> = allowed.iter().map(|&core| (core, FAST)).collect();
    let map = CoreMap::new(&capacities);
    std::thread::spawn(move || {
      let own = ThreadRef::current();
      crate::threads::set_affinity(own, &allowed[..1]);
      assert!(!map.place(own, Cores::All));
      assert_eq!(affinity(own), allowed[..1], "the affinity somebody else chose stays");
    })
    .join()
    .expect("the thread ends");
  }
}
