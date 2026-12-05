//! EGL's error codes by name, for a failure message of ore's own EGL calls
//! (metal_surface.rs). The name is load-bearing: a caller tells a lost
//! context by `EGL_CONTEXT_LOST` in the text, as it does in SDL's EGL
//! messages, and `failure` words the message the way SDL words its own.

// The error codes of the EGL 1.5 specification (EGL/egl.h).
const EGL_SUCCESS: i32 = 0x3000;
const EGL_NOT_INITIALIZED: i32 = 0x3001;
const EGL_BAD_ACCESS: i32 = 0x3002;
const EGL_BAD_ALLOC: i32 = 0x3003;
const EGL_BAD_ATTRIBUTE: i32 = 0x3004;
const EGL_BAD_CONFIG: i32 = 0x3005;
const EGL_BAD_CONTEXT: i32 = 0x3006;
const EGL_BAD_CURRENT_SURFACE: i32 = 0x3007;
const EGL_BAD_DISPLAY: i32 = 0x3008;
const EGL_BAD_MATCH: i32 = 0x3009;
const EGL_BAD_NATIVE_PIXMAP: i32 = 0x300A;
const EGL_BAD_NATIVE_WINDOW: i32 = 0x300B;
const EGL_BAD_PARAMETER: i32 = 0x300C;
const EGL_BAD_SURFACE: i32 = 0x300D;
const EGL_CONTEXT_LOST: i32 = 0x300E;

/// The specification's name of the EGL error `code`; a code it does not
/// define reads `EGL_UNKNOWN`.
pub(crate) fn egl_error_name(code: i32) -> &'static str {
  match code {
    EGL_SUCCESS => "EGL_SUCCESS",
    EGL_NOT_INITIALIZED => "EGL_NOT_INITIALIZED",
    EGL_BAD_ACCESS => "EGL_BAD_ACCESS",
    EGL_BAD_ALLOC => "EGL_BAD_ALLOC",
    EGL_BAD_ATTRIBUTE => "EGL_BAD_ATTRIBUTE",
    EGL_BAD_CONFIG => "EGL_BAD_CONFIG",
    EGL_BAD_CONTEXT => "EGL_BAD_CONTEXT",
    EGL_BAD_CURRENT_SURFACE => "EGL_BAD_CURRENT_SURFACE",
    EGL_BAD_DISPLAY => "EGL_BAD_DISPLAY",
    EGL_BAD_MATCH => "EGL_BAD_MATCH",
    EGL_BAD_NATIVE_PIXMAP => "EGL_BAD_NATIVE_PIXMAP",
    EGL_BAD_NATIVE_WINDOW => "EGL_BAD_NATIVE_WINDOW",
    EGL_BAD_PARAMETER => "EGL_BAD_PARAMETER",
    EGL_BAD_SURFACE => "EGL_BAD_SURFACE",
    EGL_CONTEXT_LOST => "EGL_CONTEXT_LOST",
    _ => "EGL_UNKNOWN",
  }
}

/// The message for the EGL entry point `call` failing with the error
/// `code`, in the wording of SDL's EGL messages.
pub(crate) fn failure(call: &str, code: i32) -> String {
  format!("call to {call} failed, reporting an error of {} ({code:#06x})", egl_error_name(code))
}
