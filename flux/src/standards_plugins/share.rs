//! `navigator.share`: the web's share call, a thin marshalling layer over
//! `ore::share`'s `Session`, the session this engine keeps. The web's
//! shape (`{ title, text, url, files }`) with simplified semantics: no
//! user-gesture rule, no `canShare` (`Flux.availability("share")` says it),
//! and `navigator.share` defined on every build, so the surface does not
//! come and go with the platform: where there is no sheet, the call rejects
//! with a `NotSupportedError`. `files` holds `File`s, as the standard: a
//! File over a whole file (`FluxFile.blob()`) goes by its location, any
//! other is first written to a file of its own in the app's cache folder
//! (`forge::share`), as a sheet hands out locations. The sheet is claimed
//! (`Session::reserve`) before anything is written, so a refused share
//! (no sheet on this platform, another one open) writes nothing, and the
//! files of a share the sheet did not take are removed when it settles.
//! The call resolves
//! once the sheet accepted the share and rejects with the web's names: an
//! `AbortError` when the user closed it without picking a target, an
//! `InvalidStateError` while another sheet is open, a `TypeError` for
//! data it cannot share. It holds the engine as work in flight until the
//! sheet closes, so `settle` waits on it.

use std::future::Future;
use std::sync::Arc;

use forge::share::{StageError, Staged, SHARE_STAGING_MAX_BYTES};
use ore::availability::{Availability, Facility};
use ore::share::{Session, ShareError, ShareRequest, SharedFile, Slot};
use rquickjs::promise::Promised;
use rquickjs::{Array, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};
use tokio::sync::oneshot;

use crate::plugins::js_error::throw_dom_exception;
use crate::plugins::marshal::string_opt;

const API: &str = "navigator.share";

#[derive(Clone, JsLifetime)]
struct ShareState(#[qjs(skip_trace)] Arc<Session>);

/// Store the share session in userdata. Runs at engine init, before the
/// navigator is installed.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx.store_userdata(ShareState(Session::new())).expect("store share state");
}

/// This engine's share session, for the embedder's test verb and control
/// surface (the shares the app asked for).
pub fn session(ctx: &Ctx<'_>) -> Option<Arc<Session>> {
  ctx.userdata::<ShareState>().map(|s| s.0.clone())
}

/// Define `navigator.share`, on every build. Runs after the navigator is
/// installed.
pub(crate) fn init_share(ctx: &Ctx<'_>) {
  let navigator: Object = ctx.globals().get("navigator").expect("navigator global");
  navigator
    .set("share", Function::new(ctx.clone(), share).expect("create navigator.share"))
    .expect("set navigator.share");
}

/// Never show a sheet in this engine: every share is logged and resolves
/// (a test host's engine, a render). Every call then resolves, so the
/// engine reports the facility available in this session whether or not
/// the platform has a sheet.
pub fn set_record_only(ctx: &Ctx<'_>) {
  let Some(session) = session(ctx) else {
    return;
  };
  if session.is_record_only() {
    return;
  }
  session.set_record_only();
  crate::availability::set_override(ctx, Facility::Share, Availability::Available);
}

/// `navigator.share(data)`: the data read into a request and handed to the
/// session.
fn share<'js>(ctx: Ctx<'js>, data: Value<'js>) -> rquickjs::Result<Promised<impl Future<Output = Shared>>> {
  let Some(data) = data.as_object() else {
    return Err(Exception::throw_type(&ctx, &format!("{API}: pass {{ title, text, url, files }}")));
  };
  let title = string_opt(&ctx, data, "title", API)?;
  let text = string_opt(&ctx, data, "text", API)?;
  let url = string_opt(&ctx, data, "url", API)?;
  let files = files(&ctx, data)?;
  if title.is_none() && text.is_none() && url.is_none() && files.is_empty() {
    return Err(Exception::throw_type(&ctx, &format!("{API}: nothing to share: set title, text, url or files")));
  }
  let Some(session) = session(&ctx) else {
    return Err(Exception::throw_message(&ctx, &format!("{API}: no share session in this engine")));
  };
  let cache_dir = ctx.userdata::<crate::engine::EngineConfig>().and_then(|config| config.cache_dir.clone());
  let slot = session.reserve();
  let hold = crate::pending::PendingOps::of(&ctx).in_flight("share");
  Ok(Promised(async move {
    let result = share_files(&session, slot, Unlocated { title, text, url, files }, cache_dir).await;
    drop(hold);
    Shared(result)
  }))
}

/// A share as the app gave it, its files not located yet.
pub(crate) struct Unlocated {
  pub(crate) title: Option<String>,
  pub(crate) text: Option<String>,
  pub(crate) url: Option<String>,
  pub(crate) files: Vec<ShareFile>,
}

/// Locate the files with the sheet claimed, show the sheet, and remove
/// the files written for a share the sheet did not take. A refused claim
/// writes nothing: the share is logged with an empty path for each File
/// that would have been written, and answers the refusal.
pub(crate) async fn share_files(
  session: &Session,
  slot: Result<Slot, ShareError>,
  share: Unlocated,
  cache_dir: Option<std::path::PathBuf>,
) -> Result<(), Failure> {
  let (files, folder) = match &slot {
    Ok(_) => locate(share.files, cache_dir).await?,
    Err(_) => (share.files.into_iter().map(ShareFile::unwritten).collect(), None),
  };
  let request = ShareRequest { title: share.title, text: share.text, url: share.url, files };
  let (answer, claim) = show(session, slot, request).await;
  if let (Err(_), Some(folder)) = (&answer, folder) {
    forge::share::discard(&folder).await;
  }
  // The sheet is free for the next share only now: one that stages in
  // between would count this share's discarded folder as the last one
  // kept, and prune the share before it.
  drop(claim);
  answer.map_err(Failure::Share)
}

/// Hand `request` to the session with the claim `slot`; its answer once
/// the sheet closed, with the claim handed back.
async fn show(
  session: &Session,
  slot: Result<Slot, ShareError>,
  request: ShareRequest,
) -> (Result<(), ShareError>, Option<Slot>) {
  let (tx, rx) = oneshot::channel();
  session.share(
    slot,
    request,
    Box::new(move |result, claim| {
      tx.send((result, claim)).ok();
    }),
  );
  rx.await.unwrap_or_else(|_| (Err(ShareError::Failed("the platform did not answer".to_string())), None))
}

/// One shared `File`: its bytes, its name and the MIME type a sheet is
/// given (`forge::share::sheet_type`, "" when it has none).
pub(crate) struct ShareFile {
  pub(crate) blob: forge::blob::Blob,
  pub(crate) name: String,
  pub(crate) mime: String,
}

impl ShareFile {
  /// The file as a refused share logs it: its own location for a File over
  /// a whole file, an empty one for a File that was not written.
  fn unwritten(self) -> SharedFile {
    let location = self.blob.whole_file().unwrap_or_default().to_string();
    SharedFile { location, name: self.name, mime: self.mime }
  }
}

/// The `files` field: `File`s, read for their bytes, name and type.
fn files<'js>(ctx: &Ctx<'js>, data: &Object<'js>) -> rquickjs::Result<Vec<ShareFile>> {
  let Some(files) = data.get::<_, Option<Array<'js>>>("files")? else {
    return Ok(Vec::new());
  };
  let not_a_file = || {
    Exception::throw_type(ctx, &format!("{API}: files must be File objects; share a flux:fs file as `await f.blob()`"))
  };
  let mut out = Vec::new();
  for file in files.iter::<Value<'js>>() {
    let (blob, kind, name) = crate::standards_plugins::blob::file_of(ctx, &file?)?.ok_or_else(not_a_file)?;
    out.push(ShareFile { blob, name, mime: forge::share::sheet_type(&kind) });
  }
  Ok(out)
}

/// Where each file is: a File over a whole file at its own location, the
/// others written first to staged files in `cache_dir` (`forge::share`),
/// within `SHARE_STAGING_MAX_BYTES` together; with the folder written,
/// when one was.
async fn locate(
  files: Vec<ShareFile>,
  cache_dir: Option<std::path::PathBuf>,
) -> Result<(Vec<SharedFile>, Option<std::path::PathBuf>), Failure> {
  let mut located: Vec<Option<String>> = Vec::with_capacity(files.len());
  let mut to_stage = Vec::new();
  for file in &files {
    let location = file.blob.whole_file().map(str::to_string);
    if location.is_none() {
      to_stage.push(Staged { blob: file.blob.clone(), name: file.name.clone() });
    }
    located.push(location);
  }
  let (staged, folder) = match (to_stage.is_empty(), cache_dir) {
    (true, _) => (Vec::new(), None),
    (false, Some(dir)) => {
      let staging = forge::share::stage(&dir, to_stage, SHARE_STAGING_MAX_BYTES).await.map_err(Failure::Stage)?;
      (staging.locations, Some(staging.folder))
    }
    (false, None) => return Err(Failure::NoCacheFolder),
  };
  let mut staged = staged.into_iter();
  let mut out = Vec::with_capacity(files.len());
  for (file, location) in files.into_iter().zip(located) {
    let location = match location.or_else(|| staged.next()) {
      Some(location) => location,
      None => return Err(Failure::Staging),
    };
    out.push(SharedFile { location, name: file.name, mime: file.mime });
  }
  Ok((out, folder))
}

/// Why a share did not go out: the sheet's answer, or a file that could
/// not be written for it.
pub(crate) enum Failure {
  Share(ShareError),
  Stage(StageError),
  /// A File to write and no cache folder in this engine to write it to.
  NoCacheFolder,
  /// Staging wrote fewer files than it was given: a broken invariant of
  /// `forge::share::stage`, reported, never a panic.
  Staging,
}

/// A settled call: undefined, or a rejection with the web's name for why
/// the share did not go out.
struct Shared(Result<(), Failure>);

impl<'js> IntoJs<'js> for Shared {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let failure = match self.0 {
      Ok(()) => return Ok(Value::new_undefined(ctx.clone())),
      Err(failure) => failure,
    };
    Err(match failure {
      Failure::Share(error) => {
        let message = format!("{API}: {error}");
        match error {
          ShareError::Cancelled => throw_dom_exception(ctx, "AbortError", &message),
          ShareError::Busy => throw_dom_exception(ctx, "InvalidStateError", &message),
          ShareError::Unavailable => throw_dom_exception(ctx, "NotSupportedError", &message),
          ShareError::NotShareable(_) => Exception::throw_type(ctx, &message),
          ShareError::Failed(_) => Exception::throw_message(ctx, &message),
        }
      }
      Failure::Stage(error) => {
        let message = format!("{API}: {error}");
        match error {
          StageError::TooLarge { .. } => Exception::throw_type(ctx, &message),
          StageError::Blob(_) => throw_dom_exception(ctx, crate::standards_plugins::blob::NOT_READABLE, &message),
          StageError::Io(_) => Exception::throw_message(ctx, &message),
        }
      }
      Failure::NoCacheFolder => {
        Exception::throw_message(ctx, &format!("{API}: no cache folder in this engine to write a File to"))
      }
      Failure::Staging => {
        Exception::throw_internal(ctx, &format!("{API}: the written files do not match the Files to write"))
      }
    })
  }
}
