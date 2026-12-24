// GL libraries carried inside a single-file packed executable (trailer kind 3,
// see src/main.rs and packages/cli/src/packer.ts). The OS loader cannot load a
// library from memory, so they are materialized into the packed app's cache
// tree and preloaded from there before SDL initializes
// (`ore::gl_surface::preload_library`, which knows what each platform's
// loader needs). Only Windows and macOS ship GL libraries (ANGLE) with the
// runner; elsewhere the CLI embeds nothing and there is nothing to do.
//
// Everything here fails soft: on any error the libraries simply are not
// preloaded, window creation fails as it would have anyway, and alloy's error
// message names the missing libraries.

/// Extract `libs` (filename, bytes) into `<pref SolidRT/app_id>/cache/gl/` and
/// preload them in order. Order is the CLI's contract: libGLESv2 first, so
/// libEGL's import of it resolves against the loaded module.
pub fn provision(app_id: &str, libs: &[(String, Vec<u8>)]) {
  if libs.is_empty() {
    return;
  }
  let app_id = if crate::storage::safe_component(app_id) { app_id } else { "default" };
  let dir = match ore::folders::pref_dir("SolidRT", app_id) {
    Ok(dir) => dir.join("cache").join("gl"),
    Err(e) => {
      log::warn!("[sol] no writable pref path for GL libraries: {e}");
      return;
    }
  };
  if let Err(e) = std::fs::create_dir_all(&dir) {
    log::warn!("[sol] cannot create GL library dir {}: {e}", dir.display());
    return;
  }
  for (name, bytes) in libs {
    // The CLI only writes plain filenames, but the trailer is untrusted input:
    // never let a name traverse out of the tree.
    if !crate::storage::safe_component(name) {
      log::warn!("[sol] ignoring GL library with unsafe name {name:?}");
      continue;
    }
    if let Err(e) = ore::gl_surface::preload_library(&dir.join(name), bytes) {
      log::warn!("[sol] GL library not preloaded: {e}");
    }
  }
}
