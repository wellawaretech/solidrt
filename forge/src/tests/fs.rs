use super::{symlink, TempDir};
use crate::fs::FileWindow;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Duration;

// A file in `dir` with known content, plus a window over its middle
// section. The window is dropped before the directory (declared after it).
fn window(dir: &std::path::Path) -> FileWindow {
  let path = dir.join("window");
  let mut f = std::fs::File::create(&path).expect("create temp file");
  f.write_all(b"HEAD0123456789TAIL").expect("write temp file");
  let file = std::fs::File::open(&path).expect("open temp file");
  FileWindow { file, start: 4, len: 10, pos: 0 }
}

#[test]
fn window_reads_are_clamped() {
  let dir = TempDir::new("fs-window-read");
  let mut w = window(&dir);
  let mut all = Vec::new();
  w.read_to_end(&mut all).expect("read to end");
  // Only the windowed bytes, never the surrounding HEAD/TAIL.
  assert_eq!(all, b"0123456789");
  // At end-of-window reads return 0, like end-of-file.
  let mut buf = [0u8; 4];
  assert_eq!(w.read(&mut buf).expect("read at end"), 0);
}

#[test]
fn window_seeks_are_window_relative() {
  let dir = TempDir::new("fs-window-seek");
  let mut w = window(&dir);
  let mut buf = [0u8; 3];

  assert_eq!(w.seek(SeekFrom::Start(7)).expect("seek start"), 7);
  w.read_exact(&mut buf).expect("read after seek");
  assert_eq!(&buf, b"789");

  assert_eq!(w.seek(SeekFrom::End(-2)).expect("seek end"), 8);
  let mut two = [0u8; 2];
  w.read_exact(&mut two).expect("read tail");
  assert_eq!(&two, b"89");

  assert_eq!(w.seek(SeekFrom::Current(-4)).expect("seek current"), 6);
  w.read_exact(&mut buf).expect("read after relative seek");
  assert_eq!(&buf, b"678");

  // Past-end seeks are allowed (reads return 0); before-start seeks error.
  assert_eq!(w.seek(SeekFrom::Start(99)).expect("seek past end"), 99);
  assert_eq!(w.read(&mut buf).expect("read past end"), 0);
  assert!(w.seek(SeekFrom::End(-11)).is_err());
}

#[tokio::test]
async fn rename_moves_files_and_dirs() {
  let dir = TempDir::new("fs-rename");
  let at = |name: &str| dir.join(name).to_string_lossy().into_owned();

  // A file moves: the source is gone, the contents arrive under the new name.
  write(&at("draft.txt"), b"hello", IN_PLACE).await.expect("write draft");
  crate::fs::rename(&at("draft.txt"), &at("final.txt")).await.expect("rename file");
  assert!(!crate::fs::file_exists(&at("draft.txt")).await);
  assert_eq!(crate::fs::read(&at("final.txt")).await.expect("read final"), b"hello");

  // A directory moves whole, with what is inside it.
  crate::fs::create_dir(&at("old/inner")).await.expect("create dir");
  write(&at("old/inner/note.txt"), b"kept", IN_PLACE).await.expect("write nested");
  crate::fs::rename(&at("old"), &at("new")).await.expect("rename dir");
  assert!(!crate::fs::dir_exists(&at("old")).await);
  assert_eq!(crate::fs::read(&at("new/inner/note.txt")).await.expect("read moved"), b"kept");

  // An existing target is replaced, not refused (what the OS rename does).
  write(&at("other.txt"), b"replacement", IN_PLACE).await.expect("write other");
  crate::fs::rename(&at("other.txt"), &at("final.txt")).await.expect("rename over target");
  assert_eq!(crate::fs::read(&at("final.txt")).await.expect("read replaced"), b"replacement");

  // A missing source is an error: nothing moved, unlike remove's missing path.
  let gone = crate::fs::rename(&at("missing.txt"), &at("wherever.txt")).await;
  assert!(gone.is_err(), "rename of a missing source should error");
}

// rm is Node's fs.rm: a file goes; a directory only with recursive, and then
// with everything below it; a missing path is an error unless force.
#[tokio::test]
async fn rm_removes_a_file_and_a_tree_as_node_does() {
  use crate::fs::RmOptions;
  let dir = TempDir::new("fs-rm");
  let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
  let recursive = RmOptions { recursive: true, force: false };

  write(&at("one.txt"), b"x", IN_PLACE).await.expect("write file");
  crate::fs::rm(&at("one.txt"), RmOptions::default()).await.expect("rm a file");
  assert!(!crate::fs::file_exists(&at("one.txt")).await);

  crate::fs::create_dir(&at("tree/a/b")).await.expect("create tree");
  write(&at("tree/a/b/deep.txt"), b"x", IN_PLACE).await.expect("write deep");
  write(&at("tree/top.txt"), b"x", IN_PLACE).await.expect("write top");
  // Without recursive a directory is an error, and it stays whole.
  let refused = crate::fs::rm(&at("tree"), RmOptions::default()).await;
  assert!(refused.is_err_and(|e| e.contains("recursive")), "a directory needs recursive");
  assert!(crate::fs::file_exists(&at("tree/a/b/deep.txt")).await);
  crate::fs::rm(&at("tree"), recursive).await.expect("rm a tree");
  assert!(!crate::fs::dir_exists(&at("tree")).await);

  // A missing path: an error that names it, and nothing with force.
  let missing = crate::fs::rm(&at("tree"), recursive).await;
  assert!(missing.is_err_and(|e| e.starts_with("rm ") && e.contains("tree")), "a missing path is an error");
  crate::fs::rm(&at("tree"), RmOptions { recursive: true, force: true }).await.expect("force takes a missing path");
}

// rm of a link removes the link, and a tree with a link inside it removes the
// link, never what it points to.
#[cfg(unix)]
#[tokio::test]
async fn rm_follows_no_symlink() {
  use crate::fs::RmOptions;
  let dir = TempDir::new("fs-rm-link");
  let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
  crate::fs::create_dir(&at("kept")).await.expect("create kept");
  write(&at("kept/file.txt"), b"x", IN_PLACE).await.expect("write kept");
  std::os::unix::fs::symlink(dir.join("kept"), dir.join("link")).expect("link to kept");
  crate::fs::rm(&at("link"), RmOptions::default()).await.expect("rm a link without recursive");
  assert!(std::fs::symlink_metadata(dir.join("link")).is_err(), "the link is gone");
  assert!(crate::fs::file_exists(&at("kept/file.txt")).await, "the target stays");

  crate::fs::create_dir(&at("tree")).await.expect("create tree");
  std::os::unix::fs::symlink(dir.join("kept"), dir.join("tree/inner")).expect("link inside the tree");
  crate::fs::rm(&at("tree"), RmOptions { recursive: true, force: false }).await.expect("rm the tree");
  assert!(!crate::fs::dir_exists(&at("tree")).await);
  assert!(crate::fs::file_exists(&at("kept/file.txt")).await, "the link's target stays");

  // A link to a file, and a link to nothing: each goes, with or without
  // recursive, and the file it points to stays. (On Windows a link to a
  // file is the case remove_dir_all refuses; its run there is owed.)
  std::os::unix::fs::symlink(dir.join("kept/file.txt"), dir.join("file-link")).expect("link to a file");
  crate::fs::rm(&at("file-link"), RmOptions::default()).await.expect("rm a link to a file");
  assert!(std::fs::symlink_metadata(dir.join("file-link")).is_err(), "the link to a file is gone");
  std::os::unix::fs::symlink(dir.join("kept/file.txt"), dir.join("file-link")).expect("link to a file again");
  crate::fs::rm(&at("file-link"), RmOptions { recursive: true, force: false })
    .await
    .expect("rm a link to a file, recursive");
  assert!(std::fs::symlink_metadata(dir.join("file-link")).is_err(), "the link is gone with recursive too");
  assert!(crate::fs::file_exists(&at("kept/file.txt")).await, "the linked file stays");
  std::os::unix::fs::symlink(dir.join("nothing"), dir.join("dangling")).expect("link to nothing");
  crate::fs::rm(&at("dangling"), RmOptions::default()).await.expect("rm a dangling link");
  assert!(std::fs::symlink_metadata(dir.join("dangling")).is_err(), "the dangling link is gone");
}

// A content document's rm says what failed as every rm does: `rm <path>: `
// in front, once, over ore's reason. Off Android there are no providers,
// and force does not take that for a missing document. The other calls
// on a content URI name themselves the same way.
#[cfg(not(target_os = "android"))]
#[tokio::test]
async fn rm_of_a_content_uri_names_the_call() {
  use crate::fs::RmOptions;
  let uri = "content://provider/document/1";
  let reason = "content URIs are not available on this platform";
  for options in [RmOptions::default(), RmOptions { recursive: true, force: true }] {
    let error = crate::fs::rm(uri, options).await.expect_err("no content providers here");
    assert_eq!(error, format!("rm {uri}: {reason}"));
  }
  let error = crate::fs::remove(uri).await.expect_err("no content providers here");
  assert_eq!(error, format!("remove {uri}: {reason}"));
  let error = crate::fs::stat(uri).await.err().expect("no content providers here");
  assert_eq!(error, format!("stat {uri}: {reason}"));
  let error = crate::fs::read(uri).await.expect_err("no content providers here");
  assert_eq!(error, format!("open {uri}: {reason}"));
}

// Sequential appends land in call order and only resolve once the bytes are
// in the file. Each append opens its own O_APPEND handle; without a flush the
// background write of one append can race the next one's (seen as swapped
// chunks in a downloaded file on a slow device).
#[tokio::test]
async fn append_keeps_sequential_chunks_in_order() {
  // Enough chunks of varying sizes to give a race a fair chance; a fast
  // desktop may still not hit it, so this is a regression guard.
  const CHUNKS: usize = 400;
  let dir = TempDir::new("fs-append");
  let path = dir.join("appended").to_string_lossy().into_owned();

  let mut expected = Vec::new();
  for i in 0..CHUNKS {
    let chunk: Vec<u8> = format!("chunk-{i:04}|").repeat(1 + i % 7).into_bytes();
    crate::fs::append(&path, &chunk).await.expect("append chunk");
    expected.extend_from_slice(&chunk);
  }
  let actual = crate::fs::read(&path).await.expect("read appended file");
  assert_eq!(actual.len(), expected.len());
  assert!(actual == expected, "appended chunks are out of order");
}

#[tokio::test]
async fn realpath_resolves_symlinks_and_dots() {
  let dir = TempDir::new("fs-realpath");
  std::fs::create_dir_all(dir.join("real")).expect("create real dir");
  // The reference is realpath's own spelling of the plain path: canonical,
  // but without the verbatim `\\?\` prefix std's canonicalize keeps on
  // Windows (realpath strips it so registries key on what the shell prints).
  let real = crate::fs::realpath(&dir.join("real").to_string_lossy()).await.expect("realpath of real dir");
  assert!(!real.starts_with(r"\\?\"), "verbatim prefix leaked: {real}");
  assert!(std::path::Path::new(&real).is_absolute());

  // ".." and "." collapse to the real directory.
  let dotted = dir.join("real").join("..").join(".").join("real");
  let resolved = crate::fs::realpath(&dotted.to_string_lossy()).await.expect("realpath of dotted path");
  assert_eq!(resolved, real);

  #[cfg(unix)]
  {
    std::os::unix::fs::symlink(&real, dir.join("link")).expect("create symlink");
    let via_link = crate::fs::realpath(&dir.join("link").to_string_lossy()).await.expect("realpath of symlink");
    assert_eq!(via_link, real);
  }

  let missing = crate::fs::realpath(&dir.join("missing").to_string_lossy()).await;
  assert!(missing.is_err(), "a missing path errors");
}

// A directory watch reports a created file and the target name of a rename
// (an editor's atomic save), and refuses a directory that does not exist.
#[tokio::test]
async fn dir_watcher_reports_create_and_rename_target() {
  use crate::fs::{DirWatcher, WatchKind};

  let dir = TempDir::new("fs-watch");
  let mut watcher = DirWatcher::open(&dir.to_string_lossy(), false).expect("open watcher");

  std::fs::write(dir.join("a.tmp"), "x").expect("write a.tmp");
  std::fs::rename(dir.join("a.tmp"), dir.join("a.txt")).expect("rename a.tmp");

  let mut seen = Vec::new();
  let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
  while tokio::time::Instant::now() < deadline {
    let next = tokio::time::timeout_at(deadline, watcher.recv()).await;
    let Ok(Some(event)) = next else { break };
    seen.push(event);
    if seen.iter().any(|e| e.kind == WatchKind::Rename && e.path.ends_with("a.txt")) {
      break;
    }
  }
  assert!(seen.iter().any(|e| e.kind == WatchKind::Create && e.path.ends_with("a.tmp")), "no create: {seen:?}");
  assert!(seen.iter().any(|e| e.kind == WatchKind::Rename && e.path.ends_with("a.txt")), "no rename target: {seen:?}");

  let missing = dir.join("no-such-dir");
  assert!(DirWatcher::open(&missing.to_string_lossy(), false).is_err());
}

// A project tree to scan: files at three depths, a hidden one, an empty
// directory.
fn glob_tree(tag: &str) -> TempDir {
  let dir = TempDir::new(&format!("fs-glob-{tag}"));
  for file in [
    "assets/lion_head.png",
    "assets/lion_tail.png",
    "assets/base.jpg",
    "assets/ui/icon.png",
    "assets/ui/dark/icon.png",
    "assets/.hidden.png",
    "src/index.tsx",
  ] {
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent().expect("the file has a directory")).expect("create directory");
    std::fs::write(&path, file).expect("write file");
  }
  std::fs::create_dir_all(dir.join("assets/empty")).expect("create empty directory");
  dir
}

// The paths come back as the OS spells them; compared with "/".
async fn glob_from(dir: &std::path::Path, pattern: &str) -> Vec<String> {
  let found = crate::fs::glob(pattern, Some(&dir.to_string_lossy())).await.expect("the scan ran");
  found.into_iter().map(|path| path.replace(std::path::MAIN_SEPARATOR, "/")).collect()
}

#[tokio::test]
async fn glob_lists_the_files_a_pattern_matches() {
  let dir = glob_tree("files");
  assert_eq!(glob_from(&dir, "assets/lion_*.png").await, ["assets/lion_head.png", "assets/lion_tail.png"]);
  assert_eq!(
    glob_from(&dir, "assets/*.png").await,
    ["assets/.hidden.png", "assets/lion_head.png", "assets/lion_tail.png"]
  );
  assert_eq!(glob_from(&dir, "assets/base.jpg").await, ["assets/base.jpg"]);
  assert_eq!(glob_from(&dir, "**/icon.png").await, ["assets/ui/dark/icon.png", "assets/ui/icon.png"]);
  assert_eq!(glob_from(&dir, "*/index.tsx").await, ["src/index.tsx"]);
}

// A closing "**" is every file below, as the matcher reads it, and a
// directory is never an answer, the empty one included.
#[tokio::test]
async fn glob_with_a_closing_double_star_lists_every_file_below() {
  let dir = glob_tree("below");
  assert_eq!(glob_from(&dir, "assets/ui/**").await, ["assets/ui/dark/icon.png", "assets/ui/icon.png"]);
  assert_eq!(
    glob_from(&dir, "assets/*").await,
    ["assets/.hidden.png", "assets/base.jpg", "assets/lion_head.png", "assets/lion_tail.png"]
  );
  assert_eq!(glob_from(&dir, "assets/empty/**").await, Vec::<String>::new());
  assert_eq!(glob_from(&dir, "**").await.len(), 7);
}

// What the scan lists is what the matcher matches: no file the one finds
// does the other refuse, and the reverse.
#[tokio::test]
async fn glob_agrees_with_the_matcher() {
  let dir = glob_tree("agree");
  let all = glob_from(&dir, "**").await;
  for pattern in
    ["assets/**", "assets/*", "**/*.png", "assets/ui/**/*.png", "assets/lion_?ead.png", "assets/[a-l]*.*", "src/**"]
  {
    let matched: Vec<String> = all
      .iter()
      .filter(|path| crate::path::matches_glob(path, pattern).expect("the pattern is well formed"))
      .cloned()
      .collect();
    assert_eq!(glob_from(&dir, pattern).await, matched, "{pattern}");
  }
}

#[tokio::test]
async fn glob_without_a_match_is_empty_and_a_malformed_pattern_errs() {
  let dir = glob_tree("none");
  assert_eq!(glob_from(&dir, "assets/tiger_*.png").await, Vec::<String>::new());
  assert_eq!(glob_from(&dir, "nowhere/**").await, Vec::<String>::new());
  let failed = crate::fs::glob("assets/[", Some(&dir.to_string_lossy())).await;
  assert_eq!(
    failed,
    Err("glob: the pattern \"assets/[\" is malformed at character 7: invalid range pattern".to_string())
  );
}

// A packed mount has no directories to walk: its files are the keys of its
// index, and the pattern is matched against those.
#[test]
fn glob_of_a_packed_mount_matches_its_index() {
  let index =
    ["assets/ui/icon.png", "assets/lion.png", "assets/model.sol3m", "isolates/worker.fluxbc"].map(String::from);
  let pattern = crate::path::glob_pattern("assets/**/*.png").expect("the pattern is well formed");
  assert_eq!(crate::fs::matching_paths(index.iter(), &pattern), ["assets/lion.png", "assets/ui/icon.png"]);
}

// --- blob writes ---

use crate::blob::{Blob, BlobError};
use crate::fs::{append_blob, append_blob_within, write, write_blob, write_blob_within, WriteOptions};

const IN_PLACE: WriteOptions = WriteOptions { atomic: false, private: false };
const ATOMIC: WriteOptions = WriteOptions { atomic: true, private: false };

// A fresh directory for one blob-write test.
fn blob_dir(tag: &str) -> TempDir {
  TempDir::new(&format!("fs-blob-{tag}"))
}

fn text(path: &std::path::Path) -> String {
  std::fs::read_to_string(path).expect("read back")
}

// The stray temporaries of atomic writes in `dir`.
fn temporaries(dir: &std::path::Path) -> Vec<String> {
  std::fs::read_dir(dir)
    .expect("list")
    .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
    .filter(|name| name.ends_with(".tmp"))
    .collect()
}

async fn file_blob(path: &std::path::Path) -> Blob {
  Blob::from_file(&path.to_string_lossy()).await.expect("from_file").0
}

#[tokio::test]
async fn a_write_in_place_reads_a_blob_of_the_target_first() {
  let dir = blob_dir("self");
  let target = dir.join("t.txt");
  std::fs::write(&target, b"keep me").expect("write");
  let own = file_blob(&target).await;
  let path = target.to_string_lossy().into_owned();
  write_blob(&path, &Blob::concat([own.clone(), Blob::from_bytes(&b"!"[..])]), IN_PLACE).await.expect("write");
  assert_eq!(text(&target), "keep me!");
  // An append of the target appends the file as it was.
  let own = file_blob(&target).await;
  append_blob(&path, &own).await.expect("append");
  assert_eq!(text(&target), "keep me!keep me!");
  assert!(temporaries(&dir).is_empty());
}

#[tokio::test]
async fn a_changed_source_leaves_the_target_untouched() {
  let dir = blob_dir("stale");
  let source = dir.join("src.txt");
  std::fs::write(&source, b"old").expect("write");
  let stale = file_blob(&source).await;
  std::fs::write(&source, b"new and longer").expect("change");
  let target = dir.join("dst.txt");
  std::fs::write(&target, b"untouched").expect("write");
  let path = target.to_string_lossy().into_owned();
  for options in [IN_PLACE, ATOMIC] {
    let error = write_blob(&path, &stale, options).await.expect_err("stale");
    assert!(matches!(BlobError::of(&error), BlobError::NotReadable(_)), "{error}");
    assert_eq!(text(&target), "untouched");
  }
  let error = append_blob(&path, &Blob::concat([Blob::from_bytes(&b"x"[..]), stale])).await.expect_err("stale");
  assert!(matches!(BlobError::of(&error), BlobError::NotReadable(_)), "{error}");
  assert_eq!(text(&target), "untouched");
  assert!(temporaries(&dir).is_empty());
}

#[tokio::test]
async fn a_blob_of_the_target_over_the_memory_cap_fails_before_the_target_is_touched() {
  let dir = blob_dir("cap");
  let target = dir.join("t.txt");
  std::fs::write(&target, b"0123456789").expect("write");
  let own = file_blob(&target).await;
  let path = target.to_string_lossy().into_owned();
  let error = write_blob_within(&path, &own, IN_PLACE, 4).await.expect_err("over the cap");
  assert!(error.to_string().contains("more than 4"), "{error}");
  assert!(error.to_string().contains("write with atomic"), "{error}");
  let error = append_blob_within(&path, &own, 4).await.expect_err("over the cap");
  assert!(error.to_string().contains("more than 4"), "{error}");
  assert!(!error.to_string().contains("atomic"), "an append has no atomic: {error}");
  assert_eq!(text(&target), "0123456789");
  // Another file of any size streams in place; `atomic` takes any size.
  let other = dir.join("other.txt");
  std::fs::write(&other, b"other bytes").expect("write");
  write_blob_within(&path, &file_blob(&other).await, IN_PLACE, 4).await.expect("streamed");
  assert_eq!(text(&target), "other bytes");
  let own = file_blob(&target).await;
  write_blob_within(&path, &Blob::concat([own.clone(), own]), ATOMIC, 4).await.expect("atomic");
  assert_eq!(text(&target), "other bytesother bytes");
}

#[tokio::test]
async fn only_the_parts_that_read_the_target_are_read_first() {
  let dir = blob_dir("parts");
  let target = dir.join("t.txt");
  std::fs::write(&target, b"0123").expect("write");
  let other = dir.join("other.txt");
  std::fs::write(&other, b"other bytes").expect("write");
  let path = target.to_string_lossy().into_owned();
  // The target's 4 bytes are read first, within the cap; the other file
  // streams, whatever its size.
  let blob = Blob::concat([file_blob(&target).await, file_blob(&other).await]);
  write_blob_within(&path, &blob, IN_PLACE, 4).await.expect("within the cap");
  assert_eq!(text(&target), "0123other bytes");
  let blob = Blob::concat([file_blob(&other).await, file_blob(&dir.join("t.txt")).await.slice(0, 4)]);
  append_blob_within(&path, &blob, 4).await.expect("within the cap");
  assert_eq!(text(&target), "0123other bytesother bytes0123");
}

#[cfg(unix)]
#[tokio::test]
async fn an_atomic_write_through_a_dangling_symlink_creates_its_target() {
  let dir = blob_dir("dangling");
  let made = dir.join("made.txt");
  let link = dir.join("link.txt");
  std::os::unix::fs::symlink("made.txt", &link).expect("symlink");
  let link_path = link.to_string_lossy().into_owned();
  write_blob(&link_path, &Blob::from_bytes(&b"blob"[..]), ATOMIC).await.expect("atomic blob");
  assert!(std::fs::symlink_metadata(&link).expect("meta").file_type().is_symlink());
  assert_eq!(text(&made), "blob");
  std::fs::remove_file(&made).expect("remove");
  write(&link_path, b"bytes", ATOMIC).await.expect("atomic");
  assert!(std::fs::symlink_metadata(&link).expect("meta").file_type().is_symlink());
  assert_eq!(text(&made), "bytes");
  assert!(temporaries(&dir).is_empty());
}

#[tokio::test]
async fn an_atomic_write_keeps_the_target_read_only() {
  let dir = blob_dir("readonly");
  let target = dir.join("ro.txt");
  std::fs::write(&target, b"before").expect("write");
  let mut permissions = std::fs::metadata(&target).expect("meta").permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(&target, permissions).expect("set read-only");
  let path = target.to_string_lossy().into_owned();
  write(&path, b"after", ATOMIC).await.expect("atomic write");
  assert_eq!(text(&target), "after");
  assert!(std::fs::metadata(&target).expect("meta").permissions().readonly());
  write_blob(&path, &Blob::concat([Blob::from_bytes(&b"a"[..]), Blob::from_bytes(&b"b"[..])]), ATOMIC)
    .await
    .expect("blob");
  assert_eq!(text(&target), "ab");
  assert!(std::fs::metadata(&target).expect("meta").permissions().readonly());
  assert!(temporaries(&dir).is_empty());
}

// Two writers of one read-only file at once: each replace is one rename
// that keeps the flag, so no interleaving leaves the file writable.
#[tokio::test]
async fn concurrent_atomic_writes_of_a_read_only_file_keep_it_read_only() {
  /// How many pairs of writes race.
  const ROUNDS: usize = 20;
  let dir = blob_dir("readonly-concurrent");
  let target = dir.join("ro.txt");
  std::fs::write(&target, b"before").expect("write");
  let mut permissions = std::fs::metadata(&target).expect("meta").permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(&target, permissions).expect("set read-only");
  let path = target.to_string_lossy().into_owned();
  for _ in 0..ROUNDS {
    let (a, b) = tokio::join!(write(&path, b"a", ATOMIC), write(&path, b"b", ATOMIC));
    a.expect("the first write");
    b.expect("the second write");
    assert!(std::fs::metadata(&target).expect("meta").permissions().readonly());
    assert!(["a", "b"].contains(&text(&target).as_str()));
  }
  assert!(temporaries(&dir).is_empty());
}

// A directory cannot be renamed over by a file: the replace fails after
// the read-only flag was set on the temporary (and, on Windows, cleared on
// the target).
#[tokio::test]
async fn a_failed_atomic_write_over_a_read_only_target_leaves_it_and_no_temporary() {
  let dir = blob_dir("readonly-failed");
  let target = dir.join("ro");
  std::fs::create_dir(&target).expect("create the target");
  let original = std::fs::metadata(&target).expect("meta").permissions();
  let mut permissions = original.clone();
  permissions.set_readonly(true);
  std::fs::set_permissions(&target, permissions).expect("set read-only");
  assert!(write(&target.to_string_lossy(), b"after", ATOMIC).await.is_err());
  assert!(std::fs::metadata(&target).expect("meta").permissions().readonly());
  assert!(temporaries(&dir).is_empty());
  std::fs::set_permissions(&target, original).expect("restore the permissions");
}

#[tokio::test]
async fn a_write_in_place_to_a_read_only_file_rejects_and_a_rename_replaces_it() {
  let dir = blob_dir("readonly-in-place");
  let target = dir.join("ro.txt");
  std::fs::write(&target, b"before").expect("write");
  let mut permissions = std::fs::metadata(&target).expect("meta").permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(&target, permissions).expect("set read-only");
  let path = target.to_string_lossy().into_owned();
  // Permissions do not bind every user (root on unix): there the OS opens
  // the file for writing, and in place has nothing to reject.
  if std::fs::OpenOptions::new().write(true).open(&target).is_err() {
    assert!(write(&path, b"after", IN_PLACE).await.is_err());
    assert!(write_blob(&path, &Blob::from_bytes(&b"after"[..]), IN_PLACE).await.is_err());
    assert!(crate::fs::append(&path, b"after").await.is_err());
    assert_eq!(text(&target), "before");
  }
  let source = dir.join("new.txt");
  std::fs::write(&source, b"renamed").expect("write the source");
  crate::fs::rename(&source.to_string_lossy(), &path).await.expect("rename over a read-only file");
  assert_eq!(text(&target), "renamed");
}

#[cfg(unix)]
#[tokio::test]
async fn writes_keep_a_symlink_a_hard_link_and_the_mode() {
  use std::os::unix::fs::PermissionsExt;
  /// A private file's mode.
  const PRIVATE: u32 = 0o600;
  let dir = blob_dir("links");
  let real = dir.join("real.txt");
  std::fs::write(&real, b"real").expect("write");
  std::fs::set_permissions(&real, std::fs::Permissions::from_mode(PRIVATE)).expect("chmod");
  let link = dir.join("link.txt");
  std::os::unix::fs::symlink(&real, &link).expect("symlink");
  let link_path = link.to_string_lossy().into_owned();
  // Atomic through the link: the file it leads to is replaced, the link and
  // the mode stay.
  write(&link_path, b"atomic", ATOMIC).await.expect("atomic");
  write_blob(&link_path, &Blob::concat([Blob::from_bytes(&b"blob "[..]), file_blob(&real).await]), ATOMIC)
    .await
    .expect("atomic blob");
  assert!(std::fs::symlink_metadata(&link).expect("meta").file_type().is_symlink());
  assert_eq!(text(&real), "blob atomic");
  assert_eq!(std::fs::metadata(&real).expect("meta").permissions().mode() & 0o777, PRIVATE);
  // In place through a hard link of the target: read first, the file kept.
  let hard = dir.join("hard.txt");
  std::fs::hard_link(&real, &hard).expect("hard link");
  write_blob(&real.to_string_lossy(), &Blob::concat([file_blob(&hard).await, Blob::from_bytes(&b"+"[..])]), IN_PLACE)
    .await
    .expect("in place");
  assert_eq!(text(&real), "blob atomic+");
  assert_eq!(text(&hard), "blob atomic+");
  assert_eq!(std::fs::metadata(&real).expect("meta").permissions().mode() & 0o777, PRIVATE);
}

#[tokio::test]
async fn a_dropped_atomic_write_removes_its_temporary() {
  /// The parts of the blob, each written by its own blocking write, so the
  /// copy is in flight long enough to be dropped.
  const PARTS: usize = 64;
  const PART_BYTES: usize = 1024 * 1024;
  let dir = blob_dir("dropped");
  let target = dir.join("big.bin");
  let part = bytes::Bytes::from(vec![7u8; PART_BYTES]);
  let blob = Blob::concat((0..PARTS).map(|_| Blob::from_bytes(part.clone())));
  let path = target.to_string_lossy().into_owned();
  let mut write = Box::pin(write_blob(&path, &blob, ATOMIC));
  let mut seen = false;
  for _ in 0..100_000 {
    tokio::select! {
      biased;
      _ = write.as_mut() => panic!("the write finished before it could be dropped"),
      _ = tokio::task::yield_now() => {}
    }
    if !temporaries(&dir).is_empty() {
      seen = true;
      break;
    }
  }
  assert!(seen, "the temporary appeared");
  drop(write);
  gone(|| temporaries(&dir).is_empty()).await;
  assert!(!target.exists());
}

/// Wait until `is_gone`: a write dropped while its file was being made
/// removes it on the thread that made it.
async fn gone(is_gone: impl Fn() -> bool) {
  const LIMIT: Duration = Duration::from_secs(10);
  const LOOK_EVERY: Duration = Duration::from_millis(5);
  tokio::time::timeout(LIMIT, async {
    while !is_gone() {
      tokio::time::sleep(LOOK_EVERY).await;
    }
  })
  .await
  .expect("the file is removed");
}

// The names an atomic write of `target` is about to try for its temporary.
pub(super) fn next_temporaries(target: &std::path::Path, count: usize) -> Vec<std::path::PathBuf> {
  let (made, _file) = ore::file_new::create_beside(target, ore::file_new::create).expect("a temporary");
  let name = made.path().file_stem().expect("a name").to_string_lossy().into_owned();
  let (start, number) = name.rsplit_once('.').expect("a number at the end");
  let number: u64 = number.parse().expect("a number");
  (1..=count as u64).map(|more| target.with_file_name(format!("{start}.{}.tmp", number + more))).collect()
}

/// More names than one write tries, with room for the numbers that other
/// tests take meanwhile.
const TAKEN_NAMES: usize = ore::file_new::MAX_BESIDE_NAMES * 8;

// A file that is already at the name of the temporary is somebody else's:
// the write neither cuts it nor removes it, and takes another name.
#[tokio::test]
async fn an_atomic_write_leaves_a_file_at_its_temporary_name() {
  const TAKEN: usize = ore::file_new::MAX_BESIDE_NAMES / 2;
  let blob = Blob::from_bytes(&b"new"[..]);
  for options in [ATOMIC, PRIVATE_ATOMIC] {
    let dir = blob_dir("taken");
    let target = dir.join("t.txt");
    let path = target.to_string_lossy().into_owned();
    let mut planted = next_temporaries(&target, TAKEN);
    planted.iter().for_each(|name| std::fs::write(name, "theirs").expect("plant"));
    write(&path, b"new", options).await.expect("bytes");
    assert_eq!(text(&target), "new");
    let more = next_temporaries(&target, TAKEN);
    more.iter().for_each(|name| std::fs::write(name, "theirs").expect("plant"));
    write_blob(&path, &blob, options).await.expect("a blob");
    planted.extend(more);
    planted.iter().for_each(|name| assert_eq!(text(name), "theirs"));
  }
}

// Windows answers for a folder with a refused access, not with a taken name.
#[tokio::test]
async fn an_atomic_write_passes_a_folder_at_its_temporary_name() {
  for options in [ATOMIC, PRIVATE_ATOMIC] {
    let dir = blob_dir("taken-folder");
    let target = dir.join("t.txt");
    let planted = next_temporaries(&target, ore::file_new::MAX_BESIDE_NAMES / 2);
    planted.iter().for_each(|name| std::fs::create_dir(name).expect("plant"));
    write(&target.to_string_lossy(), b"new", options).await.expect("write");
    assert_eq!(text(&target), "new");
    assert!(planted.iter().all(|name| name.is_dir()));
  }
}

// A symlink there would lead the bytes to a file of somebody's choice, and
// become the target with the rename.
#[tokio::test]
async fn an_atomic_write_does_not_follow_a_symlink_at_its_temporary_name() {
  for options in [ATOMIC, PRIVATE_ATOMIC] {
    let dir = blob_dir("planted");
    let (target, elsewhere) = (dir.join("t.txt"), dir.join("elsewhere"));
    std::fs::write(&elsewhere, "theirs").expect("write");
    for name in next_temporaries(&target, ore::file_new::MAX_BESIDE_NAMES / 2) {
      if !symlink(&elsewhere, &name) {
        return;
      }
    }
    write(&target.to_string_lossy(), b"new", options).await.expect("write");
    assert_eq!(text(&elsewhere), "theirs");
    assert!(!std::fs::symlink_metadata(&target).expect("meta").is_symlink());
    assert_eq!(text(&target), "new");
  }
}

#[tokio::test]
async fn an_atomic_write_gives_up_when_every_temporary_name_is_taken() {
  for options in [ATOMIC, PRIVATE_ATOMIC] {
    let dir = blob_dir("all-taken");
    let target = dir.join("t.txt");
    std::fs::write(&target, "old").expect("write");
    let planted = next_temporaries(&target, TAKEN_NAMES);
    planted.iter().for_each(|name| std::fs::write(name, "theirs").expect("plant"));
    let error = write(&target.to_string_lossy(), b"new", options).await.expect_err("no name left");
    assert!(error.contains("is taken"), "{error}");
    assert_eq!(text(&target), "old");
    assert_eq!(temporaries(&dir).len(), TAKEN_NAMES);
  }
}

// --- private writes ---

const PRIVATE_IN_PLACE: WriteOptions = WriteOptions { atomic: false, private: true };
const PRIVATE_ATOMIC: WriteOptions = WriteOptions { atomic: true, private: true };

/// Whether only the owner reads the file at `path`, as the system reports
/// it: the permission bits.
#[cfg(unix)]
fn owner_only(path: &std::path::Path) -> bool {
  use std::os::unix::fs::PermissionsExt;
  std::fs::metadata(path).expect("meta").permissions().mode() & 0o777 == 0o600
}

/// Whether only the owner reads the file at `path`, as the system reports
/// it: one access entry, this user's, full and not inherited (`(I)`).
#[cfg(windows)]
fn owner_only(path: &std::path::Path) -> bool {
  let output = |command: &mut std::process::Command| {
    let out = command.output().expect("run the tool");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).to_lowercase()
  };
  let user = output(&mut std::process::Command::new("whoami"));
  let listed = output(std::process::Command::new("icacls").arg(path));
  let entries: Vec<&str> = listed.lines().filter(|line| line.contains(":(")).collect();
  matches!(entries[..], [entry] if entry.trim_end().ends_with(&format!("{}:(f)", user.trim())))
}

/// A file at `path` that others read too.
fn write_open_to_all(path: &std::path::Path, bytes: &[u8]) {
  std::fs::write(path, bytes).expect("write");
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
  }
  assert!(!owner_only(path));
}

#[tokio::test]
async fn a_private_write_is_for_the_owner_only() {
  let dir = blob_dir("private");
  let blob = Blob::from_bytes(&b"secret"[..]);
  for (at, options) in [PRIVATE_IN_PLACE, PRIVATE_ATOMIC].into_iter().enumerate() {
    let new = |name: &str| dir.join(format!("{name}{at}.key"));
    let old = |name: &str| {
      let path = new(name);
      write_open_to_all(&path, b"a longer old content");
      path
    };
    for path in [new("new"), old("old")] {
      write(&path.to_string_lossy(), b"secret", options).await.expect("write");
      assert_eq!(text(&path), "secret");
      assert!(owner_only(&path), "{options:?} {}", path.display());
    }
    for path in [new("new-blob"), old("old-blob")] {
      write_blob(&path.to_string_lossy(), &blob, options).await.expect("write the blob");
      assert_eq!(text(&path), "secret");
      assert!(owner_only(&path), "{options:?} {}", path.display());
    }
  }
  assert!(temporaries(&dir).is_empty());
}

// The file that takes the bytes is private while they go in, not only once
// the write is done.
#[tokio::test]
async fn a_private_write_is_private_while_it_runs() {
  /// The parts of the blob, each written by its own blocking write, so the
  /// copy is in flight long enough to be looked at.
  const PARTS: usize = 64;
  const PART_BYTES: usize = 1024 * 1024;
  const SECRET: u8 = 7;
  let part = bytes::Bytes::from(vec![SECRET; PART_BYTES]);
  let blob = Blob::concat((0..PARTS).map(|_| Blob::from_bytes(part.clone())));
  let starts_secret = |path: &std::path::Path| {
    let mut first = [0u8];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut first)).is_ok() && first == [SECRET]
  };
  for options in [PRIVATE_IN_PLACE, PRIVATE_ATOMIC] {
    let dir = blob_dir(if options.atomic { "private-temporary" } else { "private-in-place" });
    let target = dir.join("big.key");
    write_open_to_all(&target, b"old");
    let path = target.to_string_lossy().into_owned();
    let mut write = Box::pin(write_blob(&path, &blob, options));
    let taking = loop {
      tokio::select! {
        biased;
        _ = write.as_mut() => panic!("the write finished before it could be looked at"),
        _ = tokio::task::yield_now() => {}
      }
      let taking = match options.atomic {
        true => temporaries(&dir).first().map(|name| dir.join(name)),
        false => Some(target.clone()),
      };
      if let Some(taking) = taking.filter(|path| starts_secret(path)) {
        break taking;
      }
    };
    assert!(owner_only(&taking), "{options:?}");
    drop(write);
  }
}

// `atomic` keeps the permissions of the file it replaces, the read-only flag
// among them; a private write gives the file its own.
#[tokio::test]
async fn a_private_atomic_write_does_not_keep_the_target_read_only() {
  let dir = blob_dir("private-readonly");
  let target = dir.join("ro.key");
  std::fs::write(&target, b"before").expect("write");
  let mut permissions = std::fs::metadata(&target).expect("meta").permissions();
  permissions.set_readonly(true);
  std::fs::set_permissions(&target, permissions).expect("set read-only");
  write(&target.to_string_lossy(), b"after", PRIVATE_ATOMIC).await.expect("atomic write");
  assert_eq!(text(&target), "after");
  assert!(!std::fs::metadata(&target).expect("meta").permissions().readonly());
  assert!(owner_only(&target));
}

#[tokio::test]
async fn a_content_document_cannot_be_private() {
  const DOCUMENT: &str = "content://provider/document/1";
  for options in [PRIVATE_IN_PLACE, PRIVATE_ATOMIC] {
    let error = write(DOCUMENT, b"secret", options).await.expect_err("bytes");
    assert!(error.contains("cannot be private"), "{error}");
    let error = write_blob(DOCUMENT, &Blob::from_bytes(&b"secret"[..]), options).await.expect_err("a blob");
    assert!(error.to_string().contains("cannot be private"), "{error}");
  }
}

// A symlink to a missing file: the write makes the file it names, as one
// that is not private does.
#[tokio::test]
async fn a_private_write_through_a_dangling_symlink_creates_its_target() {
  let dir = blob_dir("private-dangling");
  let blob = Blob::from_bytes(&b"secret"[..]);
  let paths = |name: &str| (dir.join(format!("{name}.link")), dir.join(name));
  let ((bytes_link, bytes_target), (blob_link, blob_target)) = (paths("bytes"), paths("blob"));
  if !symlink("bytes".as_ref(), &bytes_link) || !symlink("blob".as_ref(), &blob_link) {
    return;
  }
  write(&bytes_link.to_string_lossy(), b"secret", PRIVATE_IN_PLACE).await.expect("bytes");
  write_blob(&blob_link.to_string_lossy(), &blob, PRIVATE_IN_PLACE).await.expect("a blob");
  for (link, target) in [(bytes_link, bytes_target), (blob_link, blob_target)] {
    assert!(std::fs::symlink_metadata(&link).expect("meta").is_symlink());
    assert_eq!(text(&target), "secret");
    assert!(owner_only(&target));
  }
}

/// A source of one chunk that then breaks, or never goes on.
struct HalfSource {
  chunk: Option<bytes::Bytes>,
  breaks: bool,
}

impl HalfSource {
  fn stream(breaks: bool) -> crate::stream::ByteStream {
    Box::pin(HalfSource { chunk: Some(bytes::Bytes::from_static(b"half")), breaks })
  }
}

impl futures_core::Stream for HalfSource {
  type Item = Result<bytes::Bytes, std::io::Error>;

  fn poll_next(
    mut self: std::pin::Pin<&mut Self>,
    _cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<Option<Self::Item>> {
    match self.chunk.take() {
      Some(chunk) => std::task::Poll::Ready(Some(Ok(chunk))),
      None if self.breaks => std::task::Poll::Ready(Some(Err(std::io::Error::other("the source broke")))),
      None => std::task::Poll::Pending,
    }
  }
}

// An app that asks "is there a key" does not find half of one.
#[tokio::test]
async fn a_failed_private_write_removes_only_a_file_it_made() {
  let dir = blob_dir("private-failed");
  let path = dir.join("key");
  let name = path.to_string_lossy().into_owned();
  let err = |e| e;
  crate::fs::pour_private(&name, HalfSource::stream(true), err).await.expect_err("the source broke");
  assert!(!path.exists());
  std::fs::write(&path, "old").expect("write");
  crate::fs::pour_private(&name, HalfSource::stream(true), err).await.expect_err("the source broke");
  assert!(path.exists());
}

#[tokio::test]
async fn a_dropped_private_write_removes_a_file_it_made() {
  let dir = blob_dir("private-dropped");
  let path = dir.join("key");
  let name = path.to_string_lossy().into_owned();
  let mut write = Box::pin(crate::fs::pour_private(&name, HalfSource::stream(false), |e| e));
  while !path.exists() {
    tokio::select! {
      biased;
      _ = write.as_mut() => panic!("the source never ends"),
      _ = tokio::task::yield_now() => {}
    }
  }
  drop(write);
  gone(|| !path.exists()).await;
}

// The file this write made is gone: another writer renamed its own over it.
#[tokio::test]
async fn a_dropped_private_write_leaves_a_file_that_took_the_place_of_its_own() {
  let dir = blob_dir("private-replaced");
  let path = dir.join("key");
  let name = path.to_string_lossy().into_owned();
  let mut first = Box::pin(crate::fs::pour_private(&name, HalfSource::stream(false), |e| e));
  while !std::fs::read(&path).is_ok_and(|bytes| bytes == b"half") {
    tokio::select! {
      biased;
      _ = first.as_mut() => panic!("the source never ends"),
      _ = tokio::task::yield_now() => {}
    }
  }
  write(&name, b"theirs", PRIVATE_ATOMIC).await.expect("the other writer");
  drop(first);
  assert_eq!(text(&path), "theirs");
}
