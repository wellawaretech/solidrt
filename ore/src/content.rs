//! Android's content providers: the documents a file dialog picks are
//! `content://` URIs that only the app's ContentResolver can open, so every
//! operation is a JNI call into a static helper of `SolidRTContext`
//! (`contentOpen`, `contentStat`, `contentDisplayName`, `contentChildren`,
//! `contentDelete`) with the application context, on whatever thread it is
//! made from (`crate::android::with_context` attaches it). The application
//! context, not the activity: a windowless process reads a document the
//! app stored a URI for as the activity does (while the grant holds). A
//! document opens as a descriptor the resolver hands out, which becomes a
//! plain `File`; a folder (a tree URI) lists its children through
//! DocumentsContract, each child as the tree-scoped document URI that
//! opens it. Every call may block on the provider (an IPC per call).
//!
//! Off Android there are no content providers: every call answers an
//! error.
//!
//! An error is the reason alone, as a `std::io::Error` is: the caller
//! names the call and the URI in front of it, once.

/// How a document is opened: for reading, for writing from scratch
/// (truncated), or for appending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentMode {
  Read,
  Write,
  Append,
}

/// What a document is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
  File,
  Directory,
}

/// A document's metadata; `mtime_ms` is none when the provider gives no
/// modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentStat {
  pub size: u64,
  pub kind: ContentKind,
  pub mtime_ms: Option<i64>,
}

/// One child of a folder: the URI that opens it, its display name and kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentChild {
  pub uri: String,
  pub name: String,
  pub kind: ContentKind,
}

// The kind strings of the wire formats below.
const KIND_DIRECTORY: &str = "directory";

fn kind_of(name: &str) -> ContentKind {
  if name == KIND_DIRECTORY {
    ContentKind::Directory
  } else {
    ContentKind::File
  }
}

/// A `contentStat` record, "size\tmtime\tkind" (kind "file" or
/// "directory", mtime 0 for none); None for anything else (the helper
/// answers "" for no such document).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn parse_stat(record: &str) -> Option<ContentStat> {
  let mut fields = record.split('\t');
  let (Some(size), Some(mtime), Some(kind)) = (fields.next(), fields.next(), fields.next()) else {
    return None;
  };
  Some(ContentStat {
    size: size.parse::<u64>().unwrap_or(0),
    kind: kind_of(kind),
    mtime_ms: mtime.parse::<i64>().ok().filter(|m| *m > 0),
  })
}

/// `contentChildren`'s flat triples (child URI, display name, kind) as
/// children; an incomplete last triple is dropped.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn parse_children(triples: &[String]) -> Vec<ContentChild> {
  triples
    .chunks_exact(3)
    .map(|t| ContentChild { uri: t[0].clone(), name: t[1].clone(), kind: kind_of(&t[2]) })
    .collect()
}

#[cfg(not(target_os = "android"))]
fn unavailable<T>() -> Result<T, String> {
  Err("content URIs are not available on this platform".to_string())
}

/// Open the document behind `uri` in `mode`.
#[cfg(not(target_os = "android"))]
pub fn open(_uri: &str, _mode: ContentMode) -> Result<std::fs::File, String> {
  unavailable()
}

/// The document's metadata, or none when the provider has no such
/// document. The provider's helper answers alike when it cannot stat one
/// (it logs why), so none is also "no document this app can see".
#[cfg(not(target_os = "android"))]
pub fn find(_uri: &str) -> Result<Option<ContentStat>, String> {
  unavailable()
}

/// The document's metadata: `find`, with no such document an error.
pub fn stat(uri: &str) -> Result<ContentStat, String> {
  find(uri)?.ok_or_else(|| "no such document".to_string())
}

/// The provider's display name for the document.
#[cfg(not(target_os = "android"))]
pub fn display_name(_uri: &str) -> Result<String, String> {
  unavailable()
}

/// The children of a folder.
#[cfg(not(target_os = "android"))]
pub fn children(_uri: &str) -> Result<Vec<ContentChild>, String> {
  unavailable()
}

/// Delete the document.
#[cfg(not(target_os = "android"))]
pub fn remove(_uri: &str) -> Result<(), String> {
  unavailable()
}

#[cfg(target_os = "android")]
pub use android::{children, display_name, find, open, remove};

#[cfg(target_os = "android")]
mod android {
  use std::os::fd::FromRawFd;

  use jni::objects::{JObject, JObjectArray, JString, JValue};

  use super::{parse_children, parse_stat, ContentChild, ContentMode, ContentStat};
  use crate::android::{java_strings, with_context};

  // ContentResolver open modes: read, write truncating ("wt": a bare "w"
  // does not truncate on every provider since Android 10, and a shorter
  // document would keep the old tail), append.
  fn mode_str(mode: ContentMode) -> &'static str {
    match mode {
      ContentMode::Read => "r",
      ContentMode::Write => "wt",
      ContentMode::Append => "wa",
    }
  }

  fn java_string(env: &mut jni::Env<'_>, value: JObject<'_>) -> Result<String, jni::errors::Error> {
    if value.is_null() {
      return Ok(String::new());
    }
    let string = env.cast_local::<JString>(value)?;
    let chars = string.mutf8_chars(env)?;
    let owned = chars.to_str().into_owned();
    Ok(owned)
  }

  /// Open the document behind `uri` in `mode`.
  pub fn open(uri: &str, mode: ContentMode) -> Result<std::fs::File, String> {
    let fd = with_context("content open", |env, context, helpers| {
      let juri = env.new_string(uri)?;
      let jmode = env.new_string(mode_str(mode))?;
      env
        .call_static_method(
          helpers,
          jni::jni_str!("contentOpen"),
          jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)I"),
          &[JValue::Object(context), JValue::Object(&juri), JValue::Object(&jmode)],
        )?
        .i()
    })?;
    if fd < 0 {
      return Err("no such document, or no access to it".to_string());
    }
    // SAFETY: the descriptor was detached from its ParcelFileDescriptor on
    // the Java side: this File is its only owner.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
  }

  /// The document's metadata, or none when the provider has no such
  /// document.
  pub fn find(uri: &str) -> Result<Option<ContentStat>, String> {
    let record = with_context("content stat", |env, context, helpers| {
      let juri = env.new_string(uri)?;
      let value = env
        .call_static_method(
          helpers,
          jni::jni_str!("contentStat"),
          jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
          &[JValue::Object(context), JValue::Object(&juri)],
        )?
        .l()?;
      java_string(env, value)
    })?;
    Ok(parse_stat(&record))
  }

  /// The provider's display name for the document.
  pub fn display_name(uri: &str) -> Result<String, String> {
    let name = with_context("content display name", |env, context, helpers| {
      let juri = env.new_string(uri)?;
      let value = env
        .call_static_method(
          helpers,
          jni::jni_str!("contentDisplayName"),
          jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;"),
          &[JValue::Object(context), JValue::Object(&juri)],
        )?
        .l()?;
      java_string(env, value)
    })?;
    if name.is_empty() {
      return Err("no display name".to_string());
    }
    Ok(name)
  }

  /// The children of a folder.
  pub fn children(uri: &str) -> Result<Vec<ContentChild>, String> {
    let triples = with_context("content children", |env, context, helpers| {
      let juri = env.new_string(uri)?;
      let value = env
        .call_static_method(
          helpers,
          jni::jni_str!("contentChildren"),
          jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)[Ljava/lang/String;"),
          &[JValue::Object(context), JValue::Object(&juri)],
        )?
        .l()?;
      if value.is_null() {
        return Ok(None);
      }
      let array = env.cast_local::<JObjectArray<JString>>(value)?;
      java_strings(env, &array).map(Some)
    })?
    .ok_or_else(|| "not a folder, or no access to it".to_string())?;
    Ok(parse_children(&triples))
  }

  /// Delete the document.
  pub fn remove(uri: &str) -> Result<(), String> {
    let removed = with_context("content delete", |env, context, helpers| {
      let juri = env.new_string(uri)?;
      env
        .call_static_method(
          helpers,
          jni::jni_str!("contentDelete"),
          jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Z"),
          &[JValue::Object(context), JValue::Object(&juri)],
        )?
        .z()
    })?;
    if removed {
      Ok(())
    } else {
      Err("the provider refused".to_string())
    }
  }
}
