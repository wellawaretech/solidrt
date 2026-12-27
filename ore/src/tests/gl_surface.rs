use std::path::{Path, PathBuf};

use super::TempDir;
use crate::gl_surface::egl_error::{egl_error_name, failure};
use crate::gl_surface::libraries::{candidates, library_of};
use crate::gl_surface::{egl_library_candidates, preload_library, GlLibrary};

// EGL_CONTEXT_LOST and EGL_BAD_SURFACE (EGL/egl.h), and a value past the
// specification's last error code.
const CONTEXT_LOST: i32 = 0x300E;
const BAD_SURFACE: i32 = 0x300D;
const UNDEFINED_CODE: i32 = 0x3FFF;

#[test]
fn an_egl_error_code_reads_as_its_name() {
  assert_eq!(egl_error_name(CONTEXT_LOST), "EGL_CONTEXT_LOST");
  assert_eq!(egl_error_name(BAD_SURFACE), "EGL_BAD_SURFACE");
  assert_eq!(egl_error_name(UNDEFINED_CODE), "EGL_UNKNOWN");
}

/// A caller tells a lost context by the error's name in the text.
#[test]
fn a_failure_message_names_the_call_and_the_error() {
  let message = failure("eglSwapBuffers", CONTEXT_LOST);
  assert_eq!(message, "call to eglSwapBuffers failed, reporting an error of EGL_CONTEXT_LOST (0x300e)");
  assert!(!failure("eglSwapBuffers", BAD_SURFACE).contains("CONTEXT_LOST"));
}

/// ANGLE's EGL from the `Frameworks/` folder beside this test binary, on
/// the Metal backend: the display, the window config and an ES 3 context
/// with reset notification, bound without a surface, and a GL entry point
/// resolved and called through EGL. No window: the surface on a Metal
/// layer needs a running UIKit app.
#[cfg(target_os = "ios")]
#[test]
fn angle_metal_gives_an_es3_context_with_reset_notification() {
  use crate::gl_surface::metal_surface::{egl, reset_notification_granted, Session};

  // glGetString's GL_VERSION (GLES3/gl3.h), and what an ES 3 context
  // answers it with.
  const GL_VERSION: u32 = 0x1F02;
  const ES3_VERSION_PREFIX: &str = "OpenGL ES 3";

  let egl = egl().expect("ANGLE's libEGL loads from Frameworks/");
  let session = Session::open().expect("the Metal display, config and context");
  assert!(reset_notification_granted(), "ANGLE's Metal backend grants reset notification");
  egl.make_current(session.display, None, None, Some(session.context)).expect("the context binds without a surface");
  let get_string = egl.get_proc_address("glGetString").expect("EGL resolves GL entry points");
  // SAFETY: glGetString's one signature, on the context current here.
  let get_string: unsafe extern "C" fn(u32) -> *const std::ffi::c_char = unsafe { std::mem::transmute(get_string) };
  // SAFETY: GL_VERSION is a valid name; the answer is a static C string.
  let version = unsafe { std::ffi::CStr::from_ptr(get_string(GL_VERSION)) }.to_string_lossy().into_owned();
  println!("GL_VERSION {version}");
  assert!(version.starts_with(ES3_VERSION_PREFIX), "an ES 3 context, not {version:?}");
  egl.make_current(session.display, None, None, None).expect("the context unbinds");
  session.close();
}

/// A library that sits next to the executable comes before the loader's
/// own search, and one that does not is left to the loader alone.
#[test]
fn a_library_beside_the_executable_comes_first() {
  let dir = TempDir::new("gl-library-candidates");
  std::fs::write(dir.join("libpresent.so"), b"").expect("write the library");
  let found = candidates(&["libpresent.so", "libabsent.so"], Some(&dir));
  assert_eq!(found, [dir.join("libpresent.so"), PathBuf::from("libpresent.so"), PathBuf::from("libabsent.so")]);
}

#[test]
fn without_an_executable_folder_the_loader_searches() {
  assert_eq!(candidates(&["libone.so"], None), [PathBuf::from("libone.so")]);
}

/// A name with a folder in it (a framework in an app bundle) has one
/// place, listed whether or not the file is there.
#[test]
fn a_bundled_library_has_one_place() {
  let dir = TempDir::new("gl-library-bundle");
  let name = "Frameworks/libone.framework/libone";
  assert_eq!(candidates(&[name], Some(&dir)), [dir.join(name)]);
  assert!(candidates(&[name], None).is_empty());
}

/// The platform's EGL library is named, and a file of that name is the EGL
/// library by its name alone.
#[test]
fn the_platforms_egl_library_is_known_by_its_name() {
  let named = egl_library_candidates();
  let last = named.last().expect("an EGL library is named on every platform");
  assert_eq!(library_of(&Path::new("/some/cache").join(last.file_name().expect("a file name"))), Some(GlLibrary::Egl));
  assert_eq!(library_of(Path::new("/some/cache/other.bin")), None);
}

/// Where a host carries its GL libraries, a file that is no library is
/// put in place and then refused, with the file named.
#[cfg(any(target_os = "windows", target_os = "macos"))]
#[test]
fn a_carried_file_that_is_no_library_is_refused() {
  let dir = TempDir::new("gl-library-refused");
  let path = dir.join("not-a-library.bin");
  let error = preload_library(&path, b"not a library").expect_err("the loader refuses it");
  assert!(error.contains("not-a-library.bin"), "{error}");
  assert_eq!(std::fs::read(&path).expect("read"), b"not a library");
}

/// Where the GL libraries are the system's, no host carries one: nothing
/// is written and nothing is loaded.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
#[test]
fn nothing_is_preloaded_where_the_libraries_are_the_systems() {
  let dir = TempDir::new("gl-library-of-the-system");
  let path = dir.join("libnone.so");
  preload_library(&path, b"not a library").expect("nothing to do");
  assert!(!path.exists());
}
