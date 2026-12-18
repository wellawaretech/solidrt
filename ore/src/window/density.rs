//! The window's display density: logical points per millimetre, a fact
//! or None. No nominal value and no model table: where the OS does not
//! know the display's physical size, or reports one that cannot be true,
//! the answer is None, and the app handles that itself.
//!
//! Each platform answers the display's physical pixel density (or its
//! physical size against its pixels); one shared check turns garbage into
//! None (`points_per_mm`), and the window's display scale turns physical
//! pixels into logical points.
//!
//! - Android: `DisplayMetrics.xdpi/ydpi` of the activity's display. None
//!   where both equal the density bucket (`densityDpi`): some devices
//!   report the bucket instead of the panel.
//! - Windows: `GetDpiForMonitor` with `MDT_RAW_DPI` on the window's
//!   monitor (SDL makes the process per-monitor DPI aware).
//! - macOS: `CGDisplayScreenSize` against the display's bounds in points.
//!   None where CoreGraphics reports its own 72 dpi estimate (no EDID).
//! - Linux on Wayland: the EDID of the one enabled DRM connector
//!   (`/sys/class/drm/*/edid`), only when SDL sees one display too and
//!   that display's mode is the EDID's preferred one. SDL does not expose
//!   an output's connector name, so with more than one display nothing
//!   ties an EDID to the window's display: None.
//! - Linux on X11, iOS and everything else: None. On iOS
//!   `UIScreen.nativeScale` is pixels per point, not a physical size.
//!
//! SDL gives nothing physical: SDL 3 removed SDL 2's `SDL_GetDisplayDPI`
//! on purpose.

use super::Window;

// The plausible range of a display's physical pixel density, in pixels
// per millimetre. Below the minimum (about 13 dpi, a wall-sized
// projection) and above the maximum (about 1000 dpi, past the densest
// phone panel) the size the OS reports is garbage: a zero, an aspect
// ratio in the size fields, a size in centimetres on a dense panel (on a
// panel below about 100 dpi a size in centimetres stays in range; the EDID
// parse catches that one against the EDID's own size in centimetres).
const MIN_PX_PER_MM: f32 = 0.5;
const MAX_PX_PER_MM: f32 = 40.0;
// The greatest ratio between the x and the y density. Pixels are square
// on every display this runs on (within a few percent of rounding in the
// reported size), so a larger ratio is a size field that is garbage.
const MAX_DENSITY_ANISOTROPY: f32 = 1.25;
#[cfg(any(target_os = "android", target_os = "windows", test))]
const MM_PER_INCH: f32 = 25.4;

/// Logical points per millimetre from the display's physical pixel
/// density along x and y (pixels per mm) and the window's display scale
/// (physical pixels per logical point): the mean of x and y, or None when
/// either density is outside the plausible range or the two disagree.
pub(crate) fn points_per_mm(px_per_mm: (f32, f32), display_scale: f32) -> Option<f32> {
  let (x, y) = px_per_mm;
  let plausible = |d: f32| d.is_finite() && (MIN_PX_PER_MM..=MAX_PX_PER_MM).contains(&d);
  if !plausible(x) || !plausible(y) || !(display_scale.is_finite() && display_scale > 0.0) {
    return None;
  }
  if x.max(y) / x.min(y) > MAX_DENSITY_ANISOTROPY {
    return None;
  }
  Some((x + y) / 2.0 / display_scale)
}

/// The physical pixel density along x and y from a size in pixels and a
/// size in millimetres. The millimetres are turned to the pixels'
/// orientation first: a display rotated to portrait reports its pixels
/// rotated and its physical size as built. None for a zero size.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub(crate) fn px_per_mm(px: (f32, f32), mm: (f32, f32)) -> Option<(f32, f32)> {
  let mm = if (px.0 > px.1) != (mm.0 > mm.1) { (mm.1, mm.0) } else { mm };
  if mm.0 <= 0.0 || mm.1 <= 0.0 {
    return None;
  }
  Some((px.0 / mm.0, px.1 / mm.1))
}

/// The pixel density along x and y from dots per inch.
#[cfg(any(target_os = "android", target_os = "windows", test))]
pub(crate) fn px_per_mm_from_dpi(dpi: (f32, f32)) -> (f32, f32) {
  (dpi.0 / MM_PER_INCH, dpi.1 / MM_PER_INCH)
}

// The EDID parse, for the Linux density (and its tests).
#[cfg(any(target_os = "linux", test))]
mod edid {
  // EDID 1.x: the fixed header of the 128-byte base block, the base block's
  // own image size (whole centimetres, horizontal then vertical), the offset
  // of its first descriptor (the preferred timing when it is a timing), and
  // that descriptor's fields: the active pixels (low 8 bits each, the high
  // 4 bits in the upper nibble of a later byte) and the image size in mm
  // (low 8 bits each, then one byte with the high 4 bits of each).
  const EDID_HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
  const EDID_BLOCK_LEN: usize = 128;
  const EDID_H_SIZE_CM: usize = 21;
  const EDID_V_SIZE_CM: usize = 22;
  const EDID_FIRST_DESCRIPTOR: usize = 54;
  const DTD_H_ACTIVE_LOW: usize = 2;
  const DTD_H_ACTIVE_HIGH: usize = 4;
  const DTD_V_ACTIVE_LOW: usize = 5;
  const DTD_V_ACTIVE_HIGH: usize = 7;
  const DTD_H_SIZE_LOW: usize = 12;
  const DTD_V_SIZE_LOW: usize = 13;
  const DTD_SIZE_HIGH: usize = 14;
  const MM_PER_CM: f32 = 10.0;
  // How far the preferred timing's size in mm may lie from the base block's
  // size in whole centimetres. A true size is within 5 mm of its rounding;
  // the slack covers a size truncated instead. A timing whose size is in
  // centimetres (a known EDID fault, which the range check misses below
  // about 100 dpi) lies a factor of ten away.
  const MAX_CM_DISAGREEMENT_MM: f32 = 10.0;

  /// A panel as its EDID describes it: the preferred timing's image size in
  /// millimetres and its active pixels.
  #[derive(Clone, Copy, Debug, PartialEq)]
  pub(crate) struct EdidPanel {
    pub size_mm: (f32, f32),
    pub pixels: (u32, u32),
  }

  /// The panel from an EDID's preferred detailed timing (the base block's
  /// first descriptor), or None: no EDID header, a bad checksum, a first
  /// descriptor that is not a timing, a zero size, or a size that disagrees
  /// with the base block's own size in centimetres where that is given
  /// (both bytes nonzero; otherwise they hold an aspect ratio or nothing).
  pub(crate) fn edid_panel(edid: &[u8]) -> Option<EdidPanel> {
    let block = edid.get(..EDID_BLOCK_LEN)?;
    if block[..EDID_HEADER.len()] != EDID_HEADER {
      return None;
    }
    if block.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0 {
      return None;
    }
    let dtd = &block[EDID_FIRST_DESCRIPTOR..];
    // A zero pixel clock marks a display descriptor (a name, a serial), not
    // a timing.
    if dtd[0] == 0 && dtd[1] == 0 {
      return None;
    }
    let twelve_bit = |low: usize, high: u32| dtd[low] as u32 | high << 8;
    let pixels = (
      twelve_bit(DTD_H_ACTIVE_LOW, dtd[DTD_H_ACTIVE_HIGH] as u32 >> 4),
      twelve_bit(DTD_V_ACTIVE_LOW, dtd[DTD_V_ACTIVE_HIGH] as u32 >> 4),
    );
    let high = dtd[DTD_SIZE_HIGH] as u32;
    let h = twelve_bit(DTD_H_SIZE_LOW, high >> 4) as f32;
    let v = twelve_bit(DTD_V_SIZE_LOW, high & 0x0F) as f32;
    if h == 0.0 || v == 0.0 || pixels.0 == 0 || pixels.1 == 0 {
      return None;
    }
    let (h_cm, v_cm) = (block[EDID_H_SIZE_CM] as f32, block[EDID_V_SIZE_CM] as f32);
    if h_cm > 0.0 && v_cm > 0.0 {
      let disagrees = |mm: f32, cm: f32| (mm - cm * MM_PER_CM).abs() > MAX_CM_DISAGREEMENT_MM;
      if disagrees(h, h_cm) || disagrees(v, v_cm) {
        return None;
      }
    }
    Some(EdidPanel { size_mm: (h, v), pixels })
  }
}
#[cfg(any(target_os = "linux", test))]
pub(crate) use edid::{edid_panel, EdidPanel};

impl Window {
  /// Logical points per millimetre on the window's display (the mean of x
  /// and y), or None where the OS does not know the display's physical
  /// size or reports an implausible one (the module doc has the sources).
  /// Main thread only, like every window call.
  pub fn points_per_mm(&self) -> Option<f32> {
    let px_per_mm = self.physical_px_per_mm()?;
    points_per_mm(px_per_mm, self.display_scale())
  }

  #[cfg(target_os = "android")]
  fn physical_px_per_mm(&self) -> Option<(f32, f32)> {
    use jni::objects::JObject;
    let queried = crate::android::with_activity("display density", |env, activity| {
      let resources = env
        .call_method(activity, jni::jni_str!("getResources"), jni::jni_sig!("()Landroid/content/res/Resources;"), &[])?
        .l()?;
      let metrics = env
        .call_method(
          &resources,
          jni::jni_str!("getDisplayMetrics"),
          jni::jni_sig!("()Landroid/util/DisplayMetrics;"),
          &[],
        )?
        .l()?;
      let field_f = |env: &mut jni::Env<'_>, m: &JObject<'_>, name| env.get_field(m, name, jni::jni_sig!("F"))?.f();
      let xdpi = field_f(env, &metrics, jni::jni_str!("xdpi"))?;
      let ydpi = field_f(env, &metrics, jni::jni_str!("ydpi"))?;
      let bucket = env.get_field(&metrics, jni::jni_str!("densityDpi"), jni::jni_sig!("I"))?.i()?;
      Ok((xdpi, ydpi, bucket))
    });
    match queried {
      // The density bucket reported for the panel: not a measurement.
      Ok((xdpi, ydpi, bucket)) if xdpi == ydpi && xdpi == bucket as f32 => None,
      Ok((xdpi, ydpi, _)) => Some(px_per_mm_from_dpi((xdpi, ydpi))),
      Err(crate::android::ActivityError::NoActivity) => None,
      Err(crate::android::ActivityError::Failed(e)) => {
        log::warn!("[ore] {e}; the display density is unknown");
        None
      }
    }
  }

  #[cfg(target_os = "windows")]
  fn physical_px_per_mm(&self) -> Option<(f32, f32)> {
    use windows::Win32::Graphics::Gdi::HMONITOR;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_RAW_DPI};
    let display = self.held().get_display().ok()?.to_ll();
    // SAFETY: a display id SDL handed out, a properties id from SDL (0
    // reads as absent) and a property name SDL defines; the default is
    // null.
    let monitor = unsafe {
      sdl3::sys::properties::SDL_GetPointerProperty(
        sdl3::sys::video::SDL_GetDisplayProperties(display),
        sdl3::sys::video::SDL_PROP_DISPLAY_WINDOWS_HMONITOR_POINTER,
        std::ptr::null_mut(),
      )
    };
    if monitor.is_null() {
      return None;
    }
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: a monitor handle SDL holds for a connected display, and two
    // valid out-parameters.
    match unsafe { GetDpiForMonitor(HMONITOR(monitor), MDT_RAW_DPI, &mut x, &mut y) } {
      Ok(()) => Some(px_per_mm_from_dpi((x as f32, y as f32))),
      Err(e) => {
        log::warn!("[ore] GetDpiForMonitor failed: {e}; the display density is unknown");
        None
      }
    }
  }

  #[cfg(target_os = "macos")]
  fn physical_px_per_mm(&self) -> Option<(f32, f32)> {
    use objc2_core_foundation::CGPoint;
    use objc2_core_graphics::{CGDirectDisplayID, CGDisplayScreenSize, CGError, CGGetDisplaysWithPoint};
    // CoreGraphics' estimate for a display without an EDID: 72 dpi in
    // points (its documented 2.835 pixels per mm), and the tolerance a
    // division of the estimate back lands within.
    const CG_ESTIMATED_POINTS_PER_MM: f64 = 2.835;
    const CG_ESTIMATE_TOLERANCE: f64 = 0.001;
    // SDL's display bounds are in points, in the global space whose origin
    // is the main display's top-left corner: CoreGraphics' own.
    let bounds = self.held().get_display().and_then(|d| d.get_bounds()).ok()?;
    let center =
      CGPoint::new(bounds.x() as f64 + bounds.width() as f64 / 2.0, bounds.y() as f64 + bounds.height() as f64 / 2.0);
    let mut display: CGDirectDisplayID = 0;
    let mut count = 0u32;
    // SAFETY: room for one display id and a valid count out-parameter.
    let status = unsafe { CGGetDisplaysWithPoint(center, 1, &mut display, &mut count) };
    if status != CGError::Success || count == 0 {
      return None;
    }
    let mm = CGDisplayScreenSize(display);
    let points = (bounds.width() as f64, bounds.height() as f64);
    if mm.width <= 0.0 || (points.0 / mm.width - CG_ESTIMATED_POINTS_PER_MM).abs() < CG_ESTIMATE_TOLERANCE {
      return None;
    }
    // Points against millimetres, as physical pixels at the window's scale:
    // in a scaled mode the backing pixels are not the panel's, but points
    // per mm is what the app reads, and the scale divides back out.
    let scale = self.display_scale();
    px_per_mm((points.0 as f32 * scale, points.1 as f32 * scale), (mm.width as f32, mm.height as f32))
  }

  #[cfg(target_os = "linux")]
  fn physical_px_per_mm(&self) -> Option<(f32, f32)> {
    if self.video_driver() != "wayland" {
      return None;
    }
    if self.video.displays().map(|d| d.len()).unwrap_or(0) != 1 {
      return None;
    }
    let panel = single_connector_edid_panel()?;
    let mode = self.held().get_display().and_then(|d| d.get_mode()).ok()?;
    let px = (mode.w as f32 * mode.pixel_density, mode.h as f32 * mode.pixel_density);
    // The EDID's panel must be the display SDL shows the window on: one
    // display and one connector can still be two screens (a compositor
    // nested in a window, a remote one over waypipe). The display's mode
    // at the panel's preferred pixels, either way round (a display turned
    // to portrait), ties them; a panel run at another mode reads None.
    let mode_px = (px.0.round() as u32, px.1.round() as u32);
    if mode_px != panel.pixels && mode_px != (panel.pixels.1, panel.pixels.0) {
      return None;
    }
    px_per_mm(px, panel.size_mm)
  }

  #[cfg(not(any(target_os = "android", target_os = "windows", target_os = "macos", target_os = "linux")))]
  fn physical_px_per_mm(&self) -> Option<(f32, f32)> {
    None
  }
}

// The panel of the one enabled DRM connector that has an EDID, or None:
// no such connector, more than one, or an EDID without a usable timing.
#[cfg(target_os = "linux")]
fn single_connector_edid_panel() -> Option<EdidPanel> {
  const DRM_CLASS: &str = "/sys/class/drm";
  let mut found = None;
  for entry in std::fs::read_dir(DRM_CLASS).ok()?.flatten() {
    let path = entry.path();
    // A connector is "card<N>-<name>"; the bare "card<N>" is the device.
    if !entry.file_name().to_string_lossy().contains('-') {
      continue;
    }
    let enabled = std::fs::read_to_string(path.join("enabled")).unwrap_or_default();
    if enabled.trim() != "enabled" {
      continue;
    }
    let edid = std::fs::read(path.join("edid")).unwrap_or_default();
    if edid.is_empty() {
      continue;
    }
    if found.is_some() {
      return None;
    }
    found = Some(edid);
  }
  edid_panel(&found?)
}
