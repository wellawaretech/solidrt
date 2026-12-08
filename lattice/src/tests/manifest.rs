use crate::manifest::Manifest;

// A manifest with the required fields only, plus `extra` at the top level.
fn manifest(extra: &str) -> Manifest {
  Manifest::parse(&format!(r#"{{"appId":"com.example.app","bundle":{{"sha256":"","size":0}}{extra}}}"#))
    .expect("parse manifest")
}

#[test]
fn window_size_reads_the_declared_pair() {
  let manifest = manifest(r#","windowSize":{"width":900,"height":600}"#);
  assert_eq!(manifest.window_size(), Some((900, 600)));
}

#[test]
fn window_size_is_none_without_the_key() {
  assert_eq!(manifest("").window_size(), None);
}

#[test]
fn excluded_capabilities_is_empty_without_uses() {
  assert!(manifest("").excluded_capabilities().is_empty());
}

#[test]
fn excluded_capabilities_is_empty_when_every_declaration_is_used() {
  let manifest =
    manifest(r#","uses":["camera","microphone","haptics","internet","wake","exact-wake","notify","alarm"]"#);
  assert!(manifest.excluded_capabilities().is_empty());
}

#[test]
fn excluded_capabilities_lists_a_declaration_left_out() {
  let manifest = manifest(r#","uses":["microphone","haptics","wake","notify"]"#);
  // exact-wake and alarm are off unless the project declares them.
  assert_eq!(manifest.excluded_capabilities(), vec!["camera", "exact-wake", "alarm"]);
}

#[test]
fn background_is_none_without_the_key() {
  assert!(manifest("").background.is_none());
}

#[test]
fn background_names_a_plain_file_only() {
  let packed = manifest(r#","background":{"path":"background.fluxbc","sha256":"","size":0}"#);
  let bundle = packed.background.as_ref().expect("background listed");
  assert_eq!(bundle.plain_path(crate::manifest::BACKGROUND_DEFAULT_NAME), Some("background.fluxbc"));
  let escaping = manifest(r#","background":{"path":"../background.fluxbc","sha256":"","size":0}"#);
  let bundle = escaping.background.as_ref().expect("background listed");
  assert_eq!(bundle.plain_path(crate::manifest::BACKGROUND_DEFAULT_NAME), None);
}

#[test]
fn background_loads_from_a_pack_folder() {
  let dir = std::env::temp_dir().join(format!("lattice-background-{}", std::process::id()));
  std::fs::create_dir_all(&dir).expect("create test dir");
  std::fs::write(dir.join("background.js"), "export {}").expect("write entry");
  let manifest = manifest(r#","background":{"path":"background.js","sha256":"","size":0}"#);
  let loaded = manifest.load_background(&dir);
  std::fs::remove_dir_all(&dir).ok();
  assert!(matches!(loaded, Some(crate::AppSource::Text(source)) if source == "export {}"));
}
