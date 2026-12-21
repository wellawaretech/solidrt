//! What the GL test binaries share (each is a `[[test]]` of its own with
//! `harness = false`, and includes this as `mod common;`).
//!
//! A test's pictures are written only when the run asks for them, so a
//! plain run leaves nothing behind on any platform:
//! `cargo test -p alloy --test <name> -- --save <dir>` writes each picture
//! as a PNG into `<dir>`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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
