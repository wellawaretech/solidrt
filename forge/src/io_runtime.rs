//! The forge I/O runtime: a current_thread tokio runtime on its own thread,
//! started on first use and alive for the process. Work that must go on
//! while the host's thread is busy runs here: the flux binaries run
//! current_thread on the JS thread, so a task spawned there waits for
//! JavaScript. Because the runtime is never dropped, a cancelled name lookup
//! (getaddrinfo on tokio's blocking pool) cannot hang a close.
//!
//! One thread serves every task here: a task that computes for long holds up
//! the others.

use std::sync::OnceLock;

/// The runtime's handle; the first call starts it.
pub(crate) fn handle() -> &'static tokio::runtime::Handle {
  static HANDLE: OnceLock<tokio::runtime::Handle> = OnceLock::new();
  HANDLE.get_or_init(|| {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
      .name("forge-io".into())
      .spawn(move || {
        let runtime =
          tokio::runtime::Builder::new_current_thread().enable_all().build().expect("build the forge I/O runtime");
        let _ = tx.send(runtime.handle().clone());
        runtime.block_on(std::future::pending::<()>());
      })
      .expect("spawn the forge I/O thread");
    rx.recv().expect("the forge I/O runtime reports its handle")
  })
}
