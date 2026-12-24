//! The share sheet: the platform's own panel that hands files and a text
//! to another app the user picks (a messenger, mail, a cloud drive).
//! Android only, for now: an `ACTION_SEND` through the chooser, started by
//! the activity (`SolidRTActivity.share`, reached over JNI through
//! `ore::android::with_activity`; no SDL). Without an activity (a
//! windowless process) a share answers `ShareError::Unavailable` and
//! records the share sheet unavailable; a sheet that shows records it
//! available again. Desktop sheets (macOS's picker, Windows' share UI) are
//! additive later.
//!
//! A share settles when the sheet closes: shared once the user picked a
//! target (the chooser's chosen-target broadcast, at the pick) or used one
//! of the sheet's own actions (Copy), cancelled when the sheet closed with
//! neither, or when the activity finished with the sheet open (it gets no
//! result then). Nothing reports whether the target finished the send. Files go
//! by reference: a file in app storage as a `content://` URI the activity's
//! FileProvider serves, a document a file dialog picked as the URI it is,
//! each with a read grant; the target reads the bytes when it likes, so a
//! shared file has to stay in place after the share settles. Only the text
//! travels inside the intent.
//!
//! `Session` is the session an embedder keeps per engine, the shape of
//! `link::Session`: every share is logged, and a session set to record
//! only shows no sheet and answers at once, as a test host's engine does.
//!
//! A share is two steps: `reserve` claims the sheet (one at a time in the
//! process, and only where there is one) before the caller prepares the
//! files, and `share` shows it with that claim. So a share that is refused
//! (`Busy`, `Unavailable`) is refused before anything is written for it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::availability::{self, Availability, Facility};

/// How many shares the log keeps, the newest last: what a test or an
/// agent reads back, without an app that shares in a loop growing it.
pub(crate) const REQUESTED_LOG_CAP: usize = 64;

/// One file to share: where it is (a path, or a `content://` URI a file
/// dialog picked), the name to show for it, and its MIME type ("" when
/// unknown: the platform then infers one from the name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedFile {
  pub location: String,
  pub name: String,
  pub mime: String,
}

/// What the app hands the sheet; at least one field is set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareRequest {
  /// The subject a target may use (a mail's subject line).
  pub title: Option<String>,
  pub text: Option<String>,
  /// Sent after the text, as one more line of it.
  pub url: Option<String>,
  pub files: Vec<SharedFile>,
}

/// Why a share did not go out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareError {
  /// The user closed the sheet without picking a target.
  Cancelled,
  /// A sheet is already open: one at a time.
  Busy,
  /// This platform has no share sheet.
  Unavailable,
  /// A file the platform cannot hand out: a path outside app storage.
  NotShareable(String),
  /// The platform could not show the sheet.
  Failed(String),
}

impl std::fmt::Display for ShareError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ShareError::Cancelled => f.write_str("the share was cancelled"),
      ShareError::Busy => f.write_str("a share sheet is already open"),
      ShareError::Unavailable => f.write_str("no share sheet on this platform"),
      ShareError::NotShareable(location) => {
        write!(f, "{location} cannot be shared: only files in app storage and picked documents can")
      }
      ShareError::Failed(message) => f.write_str(message),
    }
  }
}

/// What a share is answered through, once, from the thread it settled
/// on: the answer, and the share's claim on the sheet, handed back so the
/// caller frees the sheet only once it has finished with the share (a
/// cancelled share's files removed). `None` for a share that had no claim.
pub type ShareResponder = Box<dyn FnOnce(Result<(), ShareError>, Option<Slot>) + Send>;

// The share whose sheet is claimed, by id: one sheet at a time in the
// process, whichever session asks.
static SHEET: Mutex<Option<i64>> = Mutex::new(None);
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

/// A claim on the share sheet (`Session::reserve`), held from before a
/// share's files are prepared until its sheet closes. Dropping it unused
/// frees the sheet. A record-only session's claims nothing.
pub struct Slot {
  id: Option<i64>,
}

impl Slot {
  /// Claim the sheet: `Busy` while another share holds it.
  #[cfg_attr(not(target_os = "android"), allow(dead_code))]
  pub(crate) fn claim() -> Result<Slot, ShareError> {
    let mut sheet = SHEET.lock().unwrap_or_else(PoisonError::into_inner);
    if sheet.is_some() {
      return Err(ShareError::Busy);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    *sheet = Some(id);
    Ok(Slot { id: Some(id) })
  }

  fn recorded() -> Slot {
    Slot { id: None }
  }

  /// The share's id, for the platform's answer; `None` for a record-only
  /// session's.
  #[cfg_attr(not(target_os = "android"), allow(dead_code))]
  pub(crate) fn id(&self) -> Option<i64> {
    self.id
  }
}

impl Drop for Slot {
  fn drop(&mut self) {
    let Some(id) = self.id else { return };
    let mut sheet = SHEET.lock().unwrap_or_else(PoisonError::into_inner);
    if *sheet == Some(id) {
      *sheet = None;
    }
  }
}

/// Whether this platform can show a share sheet (`crate::availability`):
/// Available on Android, Unavailable elsewhere, never Unknown.
pub fn availability() -> Availability {
  availability::of(Facility::Share)
}

/// The first answer, run once by `crate::availability`.
pub(crate) fn probe() -> Availability {
  if cfg!(target_os = "android") {
    Availability::Available
  } else {
    Availability::Unavailable
  }
}

/// The share session of one engine (see the module doc).
pub struct Session {
  record_only: AtomicBool,
  requested: Mutex<VecDeque<ShareRequest>>,
}

impl Session {
  pub fn new() -> Arc<Session> {
    Arc::new(Session { record_only: AtomicBool::new(false), requested: Mutex::new(VecDeque::new()) })
  }

  /// Never show a sheet in this session: every share is logged and
  /// resolves (a test host's engine, a render).
  pub fn set_record_only(&self) {
    self.record_only.store(true, Ordering::Relaxed);
  }

  pub fn is_record_only(&self) -> bool {
    self.record_only.load(Ordering::Relaxed)
  }

  /// The shares the app asked for in this session, oldest first, the last
  /// `REQUESTED_LOG_CAP` of them, whatever the sheet answered. A share
  /// whose files could not be written first (over the staging cap, a
  /// changed file, no cache folder) never reached the sheet and is not
  /// logged.
  pub fn requested(&self) -> Vec<ShareRequest> {
    self.requested.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
  }

  /// Claim the sheet for a share, before its files are prepared: a
  /// record-only session's claim at once; `Unavailable` where the platform
  /// has no sheet, an Android process without an activity (windowless)
  /// included; `Busy` while another share holds it.
  pub fn reserve(&self) -> Result<Slot, ShareError> {
    if self.is_record_only() {
      return Ok(Slot::recorded());
    }
    #[cfg(target_os = "android")]
    return android::check_activity().and_then(|()| Slot::claim());
    #[cfg(not(target_os = "android"))]
    Err(ShareError::Unavailable)
  }

  /// Show the sheet for `request` with the claim `slot` (`reserve`) and
  /// answer through `respond` once it closes, the claim handed back with
  /// the answer, logging the request first, a refused one too: a refused
  /// claim answers its error, a record-only session answers at once.
  pub fn share(&self, slot: Result<Slot, ShareError>, request: ShareRequest, respond: ShareResponder) {
    {
      let mut requested = self.requested.lock().unwrap_or_else(PoisonError::into_inner);
      if requested.len() == REQUESTED_LOG_CAP {
        requested.pop_front();
      }
      requested.push_back(request.clone());
    }
    let slot = match slot {
      Ok(slot) => slot,
      Err(error) => return respond(Err(error), None),
    };
    if self.is_record_only() {
      return respond(Ok(()), Some(slot));
    }
    #[cfg(target_os = "android")]
    android::show(slot, request, respond);
    #[cfg(not(target_os = "android"))]
    respond(Err(ShareError::Unavailable), Some(slot));
  }
}

// Receives a share sheet's outcome from SolidRTActivity (on the Android UI
// thread): whether share `id` went out (a target picked, or one of the
// sheet's own actions) or the sheet closed without one. The env/class
// pointers are unused.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeShareResult(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  id: i64,
  shared: u8,
) {
  android::result(id, shared != 0);
}

#[cfg(target_os = "android")]
mod android {
  use super::{ShareError, ShareRequest, ShareResponder, Slot};
  use crate::android::ActivityError;
  use crate::availability::{self, Availability, Facility};
  use std::sync::{Mutex, PoisonError};

  // The share the activity has open, with its claim on the sheet and the
  // responder its result settles; the claim goes with the answer.
  static PENDING: Mutex<Option<(i64, Slot, ShareResponder)>> = Mutex::new(None);

  // What `SolidRTActivity.share` returns besides the index of a file it
  // cannot hand out.
  const STARTED: i32 = -1;
  const NOT_STARTED: i32 = -2;

  /// Whether there is an activity to show a sheet from: `Unavailable` in a
  /// windowless process, recorded as the share facility's fact, as `show`
  /// records it.
  pub(super) fn check_activity() -> Result<(), ShareError> {
    match crate::android::with_activity("share", |_, _| Ok(())) {
      Ok(()) => Ok(()),
      Err(ActivityError::NoActivity) => {
        availability::set(Facility::Share, Availability::Unavailable);
        Err(ShareError::Unavailable)
      }
      Err(ActivityError::Failed(e)) => Err(ShareError::Failed(e)),
    }
  }

  pub(super) fn show(slot: Slot, request: ShareRequest, respond: ShareResponder) {
    // A claimed slot has an id; only a record-only session's has none, and
    // that never shows a sheet.
    let Some(id) = slot.id() else {
      return respond(Err(ShareError::Failed("share: no claim on the sheet".to_string())), Some(slot));
    };
    *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, slot, respond));
    // A relative path is the app's storage, relative to the process's
    // working directory; Java resolves a relative `File` against "/", so
    // the path goes out absolute.
    let locations: Vec<String> = request
      .files
      .iter()
      .map(|f| {
        if f.location.starts_with("content://") {
          f.location.clone()
        } else {
          std::path::absolute(&f.location)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| f.location.clone())
        }
      })
      .collect();
    let names: Vec<String> = request.files.iter().map(|f| f.name.clone()).collect();
    let mimes: Vec<String> = request.files.iter().map(|f| f.mime.clone()).collect();
    let started = crate::android::with_activity("share", |env, activity| {
      let empty = env.new_string("")?;
      let jlocations = jni::objects::JObjectArray::<jni::objects::JString>::new(env, locations.len(), &empty)?;
      for (i, location) in locations.iter().enumerate() {
        let s = env.new_string(location)?;
        jlocations.set_element(env, i, &s)?;
      }
      let jnames = jni::objects::JObjectArray::<jni::objects::JString>::new(env, names.len(), &empty)?;
      for (i, name) in names.iter().enumerate() {
        let s = env.new_string(name)?;
        jnames.set_element(env, i, &s)?;
      }
      let jmimes = jni::objects::JObjectArray::<jni::objects::JString>::new(env, mimes.len(), &empty)?;
      for (i, mime) in mimes.iter().enumerate() {
        let s = env.new_string(mime)?;
        jmimes.set_element(env, i, &s)?;
      }
      let title = env.new_string(request.title.as_deref().unwrap_or(""))?;
      let text = env.new_string(request.text.as_deref().unwrap_or(""))?;
      let url = env.new_string(request.url.as_deref().unwrap_or(""))?;
      let class = env.get_object_class(activity)?;
      env
        .call_static_method(
          &class,
          jni::jni_str!("share"),
          jni::jni_sig!(
            "(J[Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"
          ),
          &[
            jni::objects::JValue::Long(id),
            jni::objects::JValue::Object(&jlocations),
            jni::objects::JValue::Object(&jnames),
            jni::objects::JValue::Object(&jmimes),
            jni::objects::JValue::Object(&title),
            jni::objects::JValue::Object(&text),
            jni::objects::JValue::Object(&url),
          ],
        )?
        .i()
    });
    // A call corrects the fact (crate::availability): no activity is no
    // sheet, a sheet shown is one.
    match &started {
      Err(ActivityError::NoActivity) => availability::set(Facility::Share, Availability::Unavailable),
      Ok(STARTED) => availability::set(Facility::Share, Availability::Available),
      _ => {}
    }
    let failed = match started {
      Ok(STARTED) => None,
      Ok(NOT_STARTED) => Some(ShareError::Failed("share: the sheet could not be shown".to_string())),
      Ok(index) => Some(ShareError::NotShareable(
        usize::try_from(index).ok().and_then(|i| locations.get(i)).cloned().unwrap_or_default(),
      )),
      Err(ActivityError::NoActivity) => Some(ShareError::Unavailable),
      Err(ActivityError::Failed(e)) => Some(ShareError::Failed(e)),
    };
    if let Some(error) = failed {
      if let Some((slot, respond)) = take(id) {
        respond(Err(error), Some(slot));
      }
    }
  }

  /// The claim and the responder of share `id`, for the answer to hand
  /// the claim back with.
  fn take(id: i64) -> Option<(Slot, ShareResponder)> {
    let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    match pending.take() {
      Some((pending_id, slot, respond)) if pending_id == id => Some((slot, respond)),
      other => {
        *pending = other;
        None
      }
    }
  }

  pub(super) fn result(id: i64, shared: bool) {
    let Some((slot, respond)) = take(id) else {
      log::warn!("[ore] share result for unknown request {id}");
      return;
    };
    respond(if shared { Ok(()) } else { Err(ShareError::Cancelled) }, Some(slot));
  }
}
