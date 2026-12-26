//! What the GL test binaries share (each is a `[[test]]` of its own with
//! `harness = false`, and includes this as `mod common;`).
//!
//! A test's pictures are written only when the run asks for them, so a
//! plain run leaves nothing behind on any platform:
//! `cargo test -p alloy --test <name> -- --save <dir>` writes each picture
//! as a PNG into `<dir>`.

// Each binary uses its own part of this.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// End the process with a failure at the first panic, on whatever thread:
/// what every GL test calls first in its `main`. A check runs in the
/// closure `App::run` puts on the UI thread, and a headless `App` only
/// winds down when that thread panics (its host reports the run), so
/// without this a failed check ends as a passed test.
pub fn fail_on_panic() {
  let default_hook = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    default_hook(info);
    std::process::exit(1);
  }));
}

/// The directory after `--save` among the binary's arguments, read once;
/// None for a plain run.
pub fn save_dir() -> Option<&'static Path> {
  static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
  DIR
    .get_or_init(|| {
      let mut args = std::env::args().skip_while(|a| a != "--save");
      args.next()?;
      Some(args.next().expect("--save takes a directory").into())
    })
    .as_deref()
}

/// Write `pixels` (RGBA8 rows, `width` x `height`) as `<dir>/<name>.png`
/// when the run asked for its pictures (`save_dir`); nothing otherwise.
pub fn save_png(name: &str, pixels: &[u8], width: u32, height: u32) {
  let Some(dir) = save_dir() else { return };
  let path = dir.join(format!("{name}.png"));
  image::save_buffer(&path, pixels, width, height, image::ColorType::Rgba8).expect("save png");
  println!("saved {}", path.display());
}
