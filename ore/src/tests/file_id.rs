use super::{symlink, TempDir};
use crate::file_id;

#[test]
fn two_spellings_of_one_path_are_one_file() {
  let dir = TempDir::new("file-id-spellings");
  let file = dir.join("a.txt");
  std::fs::write(&file, b"a").expect("write");
  let other = dir.join("sub").join("..").join("a.txt");
  std::fs::create_dir_all(dir.join("sub")).expect("create sub");
  assert_eq!(file_id::of(&file), file_id::of(&other));
  assert!(file_id::of(&file).is_some());
}

#[test]
fn two_files_differ_and_a_missing_one_has_none() {
  let dir = TempDir::new("file-id-differ");
  std::fs::write(dir.join("a"), b"a").expect("write a");
  std::fs::write(dir.join("b"), b"a").expect("write b");
  assert_ne!(file_id::of(&dir.join("a")), file_id::of(&dir.join("b")));
  assert_eq!(file_id::of(&dir.join("missing")), None);
}

#[test]
fn a_hard_link_is_the_file_it_names() {
  let dir = TempDir::new("file-id-hard");
  let file = dir.join("target");
  std::fs::write(&file, b"t").expect("write");
  std::fs::hard_link(&file, dir.join("hard")).expect("hard link");
  assert_eq!(file_id::of(&file), file_id::of(&dir.join("hard")));
  assert!(file_id::of(&file).is_some());
}

#[test]
fn a_symlink_is_the_file_it_names_and_an_entry_of_its_own() {
  let dir = TempDir::new("file-id-soft");
  let file = dir.join("target");
  std::fs::write(&file, b"t").expect("write");
  if !symlink(&file, &dir.join("soft")) {
    return;
  }
  assert_eq!(file_id::of(&file), file_id::of(&dir.join("soft")));
  assert_eq!(file_id::of(&file), file_id::of_entry(&file));
  assert!(file_id::of_entry(&dir.join("soft")).is_some());
  assert_ne!(file_id::of(&file), file_id::of_entry(&dir.join("soft")));
}

#[test]
fn an_open_file_keeps_its_identity_through_a_rename() {
  let dir = TempDir::new("file-id-open");
  let (from, to) = (dir.join("from"), dir.join("to"));
  let file = std::fs::File::create(&from).expect("create");
  assert!(file_id::of_open(&file).is_some());
  assert_eq!(file_id::of_open(&file), file_id::of(&from));
  std::fs::rename(&from, &to).expect("rename");
  std::fs::write(&from, b"another").expect("write");
  assert_eq!(file_id::of_open(&file), file_id::of(&to));
  assert_ne!(file_id::of_open(&file), file_id::of(&from));
}
