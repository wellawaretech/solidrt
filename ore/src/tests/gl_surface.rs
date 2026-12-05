use crate::gl_surface::egl_error::{egl_error_name, failure};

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
