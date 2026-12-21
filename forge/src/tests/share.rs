use super::TempDir;
use crate::blob::{Blob, BlobError};
use crate::share::{
  discard, safe_name, sheet_type, stage, StageError, Staged, SHARE_NAME_MAX_BYTES, SHARE_STAGING_DIR,
};

fn staged(bytes: &'static [u8], name: &str) -> Staged {
  Staged { blob: Blob::from_bytes(bytes), name: name.to_string() }
}

// The share folders under the cache folder, by number.
fn shares(cache: &std::path::Path) -> Vec<String> {
  let mut names: Vec<String> = std::fs::read_dir(cache.join(SHARE_STAGING_DIR))
    .expect("the staging folder")
    .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
    .collect();
  names.sort();
  names
}

#[tokio::test]
async fn files_are_written_with_their_bytes_and_names() {
  let cache = TempDir::new("share-write");
  let joined = Blob::concat([Blob::from_bytes(&b"two "[..]), Blob::from_bytes(&b"parts"[..])]);
  let files = vec![
    staged(b"first", "board.png"),
    staged(b"second", "board.png"),
    Staged { blob: joined, name: "notes.txt".to_string() },
  ];
  let locations = stage(&cache, files, 1024).await.expect("staged").locations;
  assert_eq!(locations.len(), 3);
  // Two files of one name do not collide.
  assert_ne!(locations[0], locations[1]);
  assert!(locations[0].ends_with("board.png"));
  assert!(locations[2].ends_with("notes.txt"));
  assert_eq!(std::fs::read(&locations[0]).expect("read"), b"first");
  assert_eq!(std::fs::read(&locations[1]).expect("read"), b"second");
  assert_eq!(std::fs::read(&locations[2]).expect("read"), b"two parts");
  assert!(locations.iter().all(|l| l.starts_with(&*cache.join(SHARE_STAGING_DIR).to_string_lossy())));
}

#[tokio::test]
async fn files_over_the_cap_are_refused_before_a_byte_is_written() {
  let cache = TempDir::new("share-cap");
  let refused = stage(&cache, vec![staged(b"12345", "a"), staged(b"678", "b")], 7).await;
  let refused = refused.expect_err("refused");
  assert_eq!(refused, StageError::TooLarge { total: 8, max: 7 });
  assert!(refused.to_string().contains("SHARE_STAGING_MAX_BYTES"));
  assert!(!cache.join(SHARE_STAGING_DIR).exists());
  // At the cap is taken.
  assert_eq!(stage(&cache, vec![staged(b"1234567", "a")], 7).await.expect("staged").locations.len(), 1);
}

#[tokio::test]
async fn a_share_keeps_the_files_of_the_one_before_it_only() {
  let cache = TempDir::new("share-keep");
  let first = stage(&cache, vec![staged(b"1", "a")], 1024).await.expect("first").locations;
  let second = stage(&cache, vec![staged(b"2", "b")], 1024).await.expect("second").locations;
  // The target of the first share may still read its file.
  assert!(std::path::Path::new(&first[0]).exists());
  assert_eq!(shares(&cache), vec!["0", "1"]);
  let third = stage(&cache, vec![staged(b"3", "c")], 1024).await.expect("third").locations;
  assert!(!std::path::Path::new(&first[0]).exists());
  assert!(std::path::Path::new(&second[0]).exists());
  assert!(std::path::Path::new(&third[0]).exists());
  assert_eq!(shares(&cache), vec!["1", "2"]);
}

#[tokio::test]
async fn a_share_the_sheet_did_not_take_leaves_the_one_before_it_the_newest() {
  let cache = TempDir::new("share-discard");
  let taken = stage(&cache, vec![staged(b"taken", "a")], 1024).await.expect("taken").locations;
  // The next share is cancelled: its folder goes, and the one before stays.
  let cancelled = stage(&cache, vec![staged(b"cancelled", "b")], 1024).await.expect("cancelled");
  discard(&cancelled.folder).await;
  assert!(!cancelled.folder.exists());
  assert_eq!(shares(&cache), vec!["0"]);
  // So the share after that keeps the taken one, which a target may read.
  stage(&cache, vec![staged(b"next", "c")], 1024).await.expect("next");
  assert!(std::path::Path::new(&taken[0]).exists());
  assert_eq!(shares(&cache), vec!["0", "1"]);
}

#[tokio::test]
async fn only_numbered_folders_in_the_runtime_s_folder_are_removed() {
  let cache = TempDir::new("share-owned");
  let root = cache.join(SHARE_STAGING_DIR);
  std::fs::create_dir_all(root.join("notes")).expect("create a foreign folder");
  std::fs::write(root.join("keep.txt"), b"keep").expect("write a foreign file");
  std::fs::write(cache.join("next-to-it.txt"), b"keep").expect("write beside the folder");
  for _ in 0..3 {
    stage(&cache, vec![staged(b"x", "x")], 1024).await.expect("staged");
  }
  assert!(root.join("notes").exists());
  assert!(root.join("keep.txt").exists());
  assert!(cache.join("next-to-it.txt").exists());
  assert_eq!(shares(&cache), vec!["1", "2", "keep.txt", "notes"]);
}

#[tokio::test]
async fn a_file_that_changed_is_not_readable() {
  let cache = TempDir::new("share-changed");
  let source = cache.join("source");
  std::fs::write(&source, b"before").expect("write source");
  let (blob, _) = Blob::from_file(&source.to_string_lossy()).await.expect("blob");
  std::fs::write(&source, b"after, longer").expect("change source");
  let taken = stage(&cache, vec![staged(b"taken", "a")], 1024).await.expect("taken");
  // The first file writes, the second fails: the folder goes with it.
  let files = vec![staged(b"written", "first"), Staged { blob: blob.slice(1, 3), name: "part".to_string() }];
  let failed = stage(&cache, files, 1024).await;
  assert!(matches!(failed, Err(StageError::Blob(BlobError::NotReadable(_)))));
  // The failed staging left no folder of its own behind, so the taken
  // share stays the newest one kept.
  assert_eq!(shares(&cache), vec!["0"]);
  assert!(taken.folder.exists());
}

#[tokio::test]
async fn a_whole_file_blob_names_its_file_and_a_part_of_one_does_not() {
  let dir = TempDir::new("share-whole");
  let path = dir.join("whole");
  std::fs::write(&path, b"whole file").expect("write");
  let path = path.to_string_lossy().into_owned();
  let (blob, _) = Blob::from_file(&path).await.expect("blob");
  assert_eq!(blob.whole_file(), Some(path.as_str()));
  assert_eq!(blob.slice(0, 4).whole_file(), None);
  assert_eq!(Blob::concat([blob.clone(), blob.clone()]).whole_file(), None);
  assert_eq!(Blob::from_bytes(&b"memory"[..]).whole_file(), None);
}

#[test]
fn a_name_is_one_file_name_on_every_platform() {
  assert_eq!(safe_name("board.png"), "board.png");
  assert_eq!(safe_name("../up/../x.png"), ".._up_.._x.png");
  assert_eq!(safe_name("a\\b:c*d?e\"f<g>h|i\0j\nk"), "a_b_c_d_e_f_g_h_i_j_k");
  assert_eq!(safe_name(""), "file");
  assert_eq!(safe_name(".."), "file");
  assert_eq!(safe_name(" . "), "file");
  assert_eq!(safe_name(".hidden"), ".hidden");
}

#[test]
fn trailing_dots_and_spaces_go_and_windows_device_names_get_a_prefix() {
  assert_eq!(safe_name("notes.txt. . "), "notes.txt");
  assert_eq!(safe_name("CON"), "_CON");
  assert_eq!(safe_name("con.txt"), "_con.txt");
  assert_eq!(safe_name("Com1.tar.gz"), "_Com1.tar.gz");
  assert_eq!(safe_name("lpt9"), "_lpt9");
  assert_eq!(safe_name("nul ."), "_nul");
  assert_eq!(safe_name("console.txt"), "console.txt");
  assert_eq!(safe_name("CONIN$"), "_CONIN$");
  assert_eq!(safe_name("conout$.log"), "_conout$.log");
  assert_eq!(safe_name("COM\u{b9}"), "_COM\u{b9}");
  assert_eq!(safe_name("com\u{b2}.txt"), "_com\u{b2}.txt");
  assert_eq!(safe_name("LPT\u{b3}"), "_LPT\u{b3}");
  assert_eq!(safe_name("lpt\u{b9}.bin"), "_lpt\u{b9}.bin");
  assert_eq!(safe_name("COM\u{b4}"), "COM\u{b4}");
  assert_eq!(safe_name("com10"), "com10");
}

#[test]
fn a_long_name_is_cut_at_a_character_boundary_keeping_its_extension() {
  let long = format!("{}.png", "a".repeat(300));
  let cut = safe_name(&long);
  assert_eq!(cut.len(), SHARE_NAME_MAX_BYTES);
  assert!(cut.ends_with("a.png"));
  // A multibyte character is never split.
  let wide = format!("{}.txt", "\u{e9}".repeat(150));
  let cut = safe_name(&wide);
  assert!(cut.len() <= SHARE_NAME_MAX_BYTES);
  assert!(cut.ends_with("\u{e9}.txt"));
  // A long extension after a two-byte character keeps that character: the
  // extension stays while it fits beside it (197 and 198 bytes), and a
  // longer one (199) is cut with the rest of the name.
  for extension_bytes in [197, 198, 199] {
    let extension = format!(".{}", "e".repeat(extension_bytes - 1));
    let cut = safe_name(&format!("{}{extension}", "\u{e9}".repeat(50)));
    assert!(cut.len() <= SHARE_NAME_MAX_BYTES, "{extension_bytes}: {} bytes", cut.len());
    assert!(cut.starts_with('\u{e9}'), "{extension_bytes}: the stem was dropped");
    assert_eq!(cut.ends_with(&extension), extension_bytes < 199, "{extension_bytes}: the extension");
  }
  // An extension too long to keep is cut with the rest.
  let extension = format!("x.{}", "e".repeat(300));
  assert_eq!(safe_name(&extension).len(), SHARE_NAME_MAX_BYTES);
}

#[test]
fn a_sheet_is_given_the_essence_of_a_file_s_type() {
  assert_eq!(sheet_type("image/png"), "image/png");
  assert_eq!(sheet_type("text/plain;charset=utf-8"), "text/plain");
  assert_eq!(sheet_type("IMAGE/PNG ; q=1"), "image/png");
  assert_eq!(sheet_type(""), "");
  assert_eq!(sheet_type("png"), "");
  assert_eq!(sheet_type("image/"), "");
}
