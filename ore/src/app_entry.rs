//! The platform's app entry: where a program's main function runs once the
//! OS has started the app. On most platforms a process starts in its own
//! `main` and nothing stands before it, so `run` calls the function at
//! once. iOS starts an app inside `UIApplicationMain`, which never returns
//! and owns the main thread's run loop: there `run` hands the process to
//! SDL (`SDL_RunApp`), which starts UIKit and calls the function on the
//! main thread once the app has launched. The function then runs its loop
//! as on every other platform; SDL's event pump turns the run loop inside
//! it. Android has an entry of its own: SDL's activity calls the program's
//! `SDL_main`, and `run` is not involved.
//!
//! Call it once, first thing in `main`, on the main thread.

/// Run `main` as the app's main function (see the module doc) and return
/// its exit code. On iOS the call returns only if UIKit's own does.
pub fn run(main: impl FnOnce() -> i32 + 'static) -> i32 {
  #[cfg(not(target_os = "ios"))]
  {
    main()
  }
  #[cfg(target_os = "ios")]
  {
    ios::run(Box::new(main))
  }
}

#[cfg(target_os = "ios")]
mod ios {
  use std::cell::RefCell;
  use std::ffi::{c_char, c_int, CString};

  type Main = Box<dyn FnOnce() -> i32>;

  /// The exit code of a main function that panicked: what a Rust process
  /// ends with on an uncaught panic.
  const PANIC_EXIT_CODE: c_int = 101;

  thread_local! {
    // The main function, parked between `run` and SDL's call of
    // `trampoline`; both happen on the main thread.
    static MAIN: RefCell<Option<Main>> = const { RefCell::new(None) };
  }

  pub(super) fn run(main: Main) -> i32 {
    MAIN.with(|slot| *slot.borrow_mut() = Some(main));
    // The process's arguments as a C argv, which UIApplicationMain takes.
    // An argument with an inner NUL cannot be one, and is left out.
    let args: Vec<CString> = std::env::args().filter_map(|arg| CString::new(arg).ok()).collect();
    let mut argv: Vec<*mut c_char> = args.iter().map(|arg| arg.as_ptr() as *mut c_char).collect();
    argv.push(std::ptr::null_mut());
    let argc = c_int::try_from(args.len()).unwrap_or(0);
    // SAFETY: `argv` holds `argc` valid C strings and a terminating null,
    // and both vectors outlive the call (it returns when the app ends, if
    // at all); SDL only reads them. `trampoline` matches SDL_main_func.
    unsafe { sdl3::sys::main::SDL_RunApp(argc, argv.as_mut_ptr(), Some(trampoline), std::ptr::null_mut()) }
  }

  // What SDL calls on the main thread once the app has launched. Must not
  // unwind: it runs under SDL's and UIKit's frames.
  unsafe extern "C" fn trampoline(_argc: c_int, _argv: *mut *mut c_char) -> c_int {
    let Some(main) = MAIN.with(|slot| slot.borrow_mut().take()) else {
      return 0;
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(main)).unwrap_or(PANIC_EXIT_CODE)
  }
}
