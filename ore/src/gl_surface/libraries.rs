//! Where the GL libraries come from: their file names on each platform and
//! the places a library is looked for (`egl_library_candidates`,
//! `gles_library_candidates`), the path SDL loads one from
//! (`set_library_path`), and the preload of a library a host carries
//! itself (`preload_library`).
//!
//! The names: ANGLE's libraries on Windows and macOS, ANGLE's framework in
//! the app bundle on iOS, the system's libraries elsewhere. They are named
//! here and nowhere else: the window's opening reads them for its pin and
//! its missing-library hint (`window/open.rs`).

use std::path::{Path, PathBuf};

#[cfg(target_os = "windows")]
pub(crate) const EGL_NAMES: &[&str] = &["libEGL.dll"];
#[cfg(target_os = "windows")]
pub(crate) const GLES_NAMES: &[&str] = &["libGLESv2.dll"];
#[cfg(target_os = "macos")]
pub(crate) const EGL_NAMES: &[&str] = &["libEGL.dylib"];
#[cfg(target_os = "macos")]
pub(crate) const GLES_NAMES: &[&str] = &["libGLESv2.dylib"];
// iOS: ANGLE's framework in the app bundle, beside the executable. No GLES
// library: libEGL loads its libGLESv2 itself, from the framework beside
// it, and ANGLE resolves every entry point through eglGetProcAddress.
#[cfg(target_os = "ios")]
pub(crate) const EGL_NAMES: &[&str] = &["Frameworks/libEGL.framework/libEGL"];
#[cfg(target_os = "ios")]
pub(crate) const GLES_NAMES: &[&str] = &[];
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "ios")))]
pub(crate) const EGL_NAMES: &[&str] = &["libEGL.so.1", "libEGL.so"];
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "ios")))]
pub(crate) const GLES_NAMES: &[&str] = &["libGLESv2.so.2", "libGLESv2.so"];

/// The places the EGL library is looked for, in order: the library SDL's
/// EGL path loads (the system's libEGL, or the packaged ANGLE next to the
/// executable), so a query through it sees the calling thread's binding.
/// See `candidates` for the order.
pub fn egl_library_candidates() -> Vec<PathBuf> {
  candidates(EGL_NAMES, executable_dir().as_deref())
}

/// The places the OpenGL ES library is looked for, in order; empty where
/// the EGL library resolves every GL entry point itself (iOS).
pub fn gles_library_candidates() -> Vec<PathBuf> {
  candidates(GLES_NAMES, executable_dir().as_deref())
}

fn executable_dir() -> Option<PathBuf> {
  std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf))
}

/// The candidate paths for a library's `names`: next to the executable
/// first (where the packaged ANGLE lives), then the bare name, which is
/// the loader's own search. A name with a directory in it (a framework in
/// an app bundle) has one place only, beside the executable, and is listed
/// there whether or not it exists, so a failure names the absolute path
/// that was tried.
pub(crate) fn candidates(names: &[&str], executable_dir: Option<&Path>) -> Vec<PathBuf> {
  let mut out = Vec::new();
  for name in names {
    let in_bundle = Path::new(name).parent().is_some_and(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = executable_dir {
      let local = dir.join(name);
      if in_bundle || local.exists() {
        out.push(local);
      }
    }
    if !in_bundle {
      out.push(PathBuf::from(name));
    }
  }
  out
}

/// A GL library SDL loads by path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlLibrary {
  /// The EGL library (SDL_HINT_EGL_LIBRARY).
  Egl,
  /// The OpenGL ES library (SDL_HINT_OPENGL_LIBRARY).
  Gles,
}

/// Name the full path SDL loads `library` from, so it loads exactly that
/// file instead of dlopen-ing a bare name. Call it before the window is
/// created: SDL reads the hint when it loads the GL library for the window.
pub fn set_library_path(library: GlLibrary, path: &Path) {
  let hint = match library {
    GlLibrary::Egl => "SDL_EGL_LIBRARY",
    GlLibrary::Gles => "SDL_OPENGL_LIBRARY",
  };
  sdl3::hint::set(hint, &path.to_string_lossy());
}

/// Which GL library a file is, by its name on this platform; None for a
/// file the window does not load.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn library_of(path: &Path) -> Option<GlLibrary> {
  let name = path.file_name()?.to_str()?;
  if EGL_NAMES.contains(&name) {
    Some(GlLibrary::Egl)
  } else if GLES_NAMES.contains(&name) {
    Some(GlLibrary::Gles)
  } else {
    None
  }
}

/// Put a GL library a host carries itself (a single-file packed executable
/// holds ANGLE) at `path` and load it, before the window opens: the OS
/// loader cannot load a library from memory. The file is written only when
/// its content differs from `bytes`, so a steady-state start is a read.
/// The library stays loaded for the life of the process; a GL library has
/// no unload point. Call it for the OpenGL ES library before the EGL one,
/// so the EGL library's import of it resolves against the loaded module.
///
/// On Windows SDL's later load by name resolves to the loaded module. dyld
/// does not match a bare name against an image loaded from another path,
/// so on macOS SDL is also pointed at the file (`set_library_path`), by
/// the file's name.
///
/// Does nothing on a platform whose GL libraries are the system's (Linux,
/// Android) or come from the app bundle (iOS): no host carries one there.
/// The error names the file and what failed.
pub fn preload_library(path: &Path, bytes: &[u8]) -> Result<(), String> {
  #[cfg(any(target_os = "windows", target_os = "macos"))]
  {
    let stale = std::fs::read(path).map(|current| current != bytes).unwrap_or(true);
    if stale {
      std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    // SAFETY: loading a GL library runs its initializers, which have no
    // precondition; SDL loads the same library the same way for the window.
    let library =
      unsafe { libloading::Library::new(path) }.map_err(|e| format!("cannot load {}: {e}", path.display()))?;
    std::mem::forget(library);
    #[cfg(target_os = "macos")]
    if let Some(library) = library_of(path) {
      set_library_path(library, path);
    }
  }
  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  let _ = (path, bytes);
  Ok(())
}
