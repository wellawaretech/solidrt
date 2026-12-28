// The version manifest, shared by the go client's version store
// (src/go/store.rs) and the packed runner's folder boot (src/main.rs). The
// manifest's canonical form is the exact JSON string the CLI serialized
// (packages/cli/src/project.ts); it is parsed here but never re-serialized -
// the version id is the sha256 of those exact bytes.

use alloy::rendertree::FontPayload;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
// The three structs are manifest.json's schema in full; which fields a build
// reads is that build's business.
#[allow(dead_code)]
pub struct Manifest {
  #[serde(rename = "appId")]
  pub app_id: String,
  // org is pack-only (the folder has no trailer to carry identity; dev
  // manifests have no use for it yet). displayName is in both: the player
  // listing and the default window title read it (absent only in manifests
  // from CLIs that predate the field).
  #[serde(default)]
  pub org: Option<String>,
  #[serde(default, rename = "displayName")]
  pub display_name: Option<String>,
  // The app icon: an assets/ path into this manifest's asset set, SVG by
  // contract (the CLI validates the extension). Absent when the app declares
  // none.
  #[serde(default)]
  pub icon: Option<String>,
  // The size the desktop window opens at, in logical points (the project's
  // `windowSize` key, checked by the CLI). Absent when the app declares
  // none.
  #[serde(default, rename = "windowSize")]
  pub window_size: Option<WindowSize>,
  // What the app uses, as the project declared it (the `uses` key,
  // resolved by the CLI). Absent means everything is used: a manifest from
  // an older CLI, or a file served on its own.
  #[serde(default)]
  pub uses: Option<Vec<String>>,
  // The service types the app advertises and browses, as the project
  // declared them (the `discovery` key, checked by the CLI). Read beside
  // `uses`: absent with it means none.
  #[serde(default)]
  pub discovery: Vec<String>,
  // Provenance: the CLI release (or git describe of the checkout) that built
  // this version; "unknown" only for manifests from CLIs that predate the
  // field. The packed runner warns when it differs from its own version
  // (src/main.rs); runtimeVersion remains the compat gate proper.
  #[serde(default = "unknown_version", rename = "solidrtVersion")]
  pub solidrt_version: String,
  pub bundle: ManifestBundle,
  // The app's background entry (the project's `solidrt.background`, packed
  // as background.fluxbc): what a wake runs in an engine of its own
  // (wake.rs, windowless_host.rs). Absent when the app has none.
  #[serde(default)]
  pub background: Option<ManifestBundle>,
  #[serde(default)]
  pub assets: Vec<AssetEntry>,
  #[serde(default)]
  pub fonts: Vec<FontRef>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub struct ManifestBundle {
  #[serde(default)]
  pub path: Option<String>,
  pub sha256: String,
  pub size: u64,
}

impl ManifestBundle {
  /// The bundle's file name, `default` when the manifest names none; None
  /// unless it is a plain file name (no separator, not hidden): a bundle
  /// cannot reach outside its distribution.
  pub fn plain_path<'a>(&'a self, default: &'a str) -> Option<&'a str> {
    let name = self.path.as_deref().unwrap_or(default);
    (!name.contains('/') && !name.contains('\\') && !name.starts_with('.')).then_some(name)
  }
}

/// The size the desktop window opens at, in logical points.
#[derive(Deserialize, Clone, Copy)]
pub struct WindowSize {
  pub width: u32,
  pub height: u32,
}

/// One collected assets/ file, as the manifest lists it.
#[derive(Deserialize, Clone)]
#[allow(dead_code)]
pub struct AssetEntry {
  pub path: String,
  pub sha256: String,
  pub size: u64,
}

/// A font annotation: an alias bound to an assets/ path registered at
/// startup, or to nothing (no path) when the app drops the runner's default
/// for that role (`"mono": false` in the project's font map). Several
/// annotations under one alias are one family's files (an array in the
/// project's font map), matched by weight, style and stretch.
#[derive(Deserialize)]
pub struct FontRef {
  pub alias: String,
  #[serde(default)]
  pub path: Option<String>,
}

/// An app's fonts as its manifest binds them: the files to register, and
/// every alias the manifest speaks for, bound or dropped, which the
/// program's font set must not fill (see fonts::merge_fonts).
#[derive(Default)]
pub struct AppFonts {
  pub fonts: Vec<FontPayload>,
  pub aliases: Vec<String>,
}

/// What an app's project declares, as its engines hold it to. The default is
/// for source with no project: it can use everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declared {
  /// Of `DECLARED_CAPABILITIES`, and "discovery", the ones the project does
  /// not use.
  pub excluded: Vec<&'static str>,
  /// The service types it advertises and browses (`flux:discovery`); None
  /// where nothing says, which allows every type.
  pub discovery: Option<Vec<String>>,
}

impl Declared {
  /// Hold an engine to it, as a plugin: what is excluded leaves
  /// `Flux.capabilities` and the calls behind it refuse, and so does a
  /// service type that is not named.
  pub fn install(&self, ctx: &flux::rquickjs::Ctx<'_>) {
    for name in &self.excluded {
      flux::exclude_capability(ctx, name);
    }
    if let Some(types) = &self.discovery {
      flux::discovery::set_declared_types(ctx, types.clone());
    }
  }
}

/// The name flux reads the exclusion of `flux:discovery` by. It is no name
/// of `uses`: the project declares it with its service types.
const DISCOVERY: &str = "discovery";

/// The names that are both a declaration (the project's `uses`) and a
/// build capability (`Flux.capabilities`): a name the project leaves out of
/// `uses` is excluded from the engine. `internet` is a declaration with no
/// build name (`http` is the build fact), so it stays a packaging fact.
/// `wake`, `exact-wake`, `notify` and `alarm` name no build capability
/// either, but flux reads their exclusion (`flux:wake` and `flux:notify`
/// refuse their calls, `Flux.permission` refuses the name).
pub const DECLARED_CAPABILITIES: &[&str] =
  &["camera", "microphone", "haptics", "wake", "exact-wake", "notify", "alarm"];

/// The file a background entry the manifest names no path for is read
/// from: the pack's.
pub const BACKGROUND_DEFAULT_NAME: &str = "background.fluxbc";

pub(crate) fn unknown_version() -> String {
  "unknown".to_string()
}

/// Manifest paths land on disk as-is, so only plain forward-slash relative
/// paths inside assets/ (the project's asset folder) or isolates/ (isolate
/// bundles) are acceptable; anything else means a malformed or hostile
/// manifest.
pub fn safe_asset_path(path: &str) -> bool {
  (path.starts_with("assets/") || path.starts_with("isolates/"))
    && !path.contains('\\')
    && path.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

impl Manifest {
  /// Parse the canonical manifest string.
  pub fn parse(manifest: &str) -> Result<Manifest, String> {
    serde_json::from_str(manifest).map_err(|e| format!("manifest parse failed: {e}"))
  }

  /// The size the desktop window opens at, in logical points; None when the
  /// manifest declares none.
  pub fn window_size(&self) -> Option<(u32, u32)> {
    self.window_size.map(|size| (size.width, size.height))
  }

  /// What the project declares: of `DECLARED_CAPABILITIES`, the ones absent
  /// from `uses` are excluded, and discovery is when `discovery` names no
  /// type. A manifest with no `uses` is of no project, and declares
  /// nothing.
  pub fn declared(&self) -> Declared {
    let Some(uses) = &self.uses else {
      return Declared::default();
    };
    let unused = |name: &&'static str| !uses.iter().any(|used| used == name);
    let mut excluded: Vec<&'static str> = DECLARED_CAPABILITIES.iter().copied().filter(unused).collect();
    if self.discovery.is_empty() {
      excluded.push(DISCOVERY);
    }
    Declared { excluded, discovery: Some(self.discovery.clone()) }
  }

  /// Parse `manifest.json` inside a version dir (or a pack folder). None when
  /// absent or unreadable.
  pub fn load(dir: &Path) -> Option<Manifest> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    match Manifest::parse(&text) {
      Ok(manifest) => Some(manifest),
      Err(e) => {
        log::warn!("[sol] {} in {}", e, dir.display());
        None
      }
    }
  }

  /// The background entry this manifest lists, read from `dir` (a pack
  /// folder): a `.js` file is source, anything else bytecode. None when it
  /// lists none, or when the file cannot be read (warned).
  pub fn load_background(&self, dir: &Path) -> Option<crate::AppSource> {
    let name = self.background.as_ref()?.plain_path(BACKGROUND_DEFAULT_NAME)?;
    let bytes = match std::fs::read(dir.join(name)) {
      Ok(bytes) => bytes,
      Err(e) => {
        log::warn!("[sol] Could not read the background entry {name}: {e}");
        return None;
      }
    };
    if name.ends_with(".js") {
      String::from_utf8(bytes).ok().map(crate::AppSource::Text)
    } else {
      Some(crate::AppSource::Bytecode(bytes))
    }
  }

  /// Load the font files this manifest annotates, relative to `dir`. A missing
  /// or unreadable font degrades to "not registered" (its role falls back)
  /// rather than failing the boot; its alias stays claimed either way, as
  /// the manifest bound it.
  pub fn load_fonts(&self, dir: &Path) -> AppFonts {
    self.fonts_with(|path| match std::fs::read(dir.join(path)) {
      Ok(bytes) => Some(bytes),
      Err(e) => {
        log::warn!("[sol] Could not read font {path}: {e}");
        None
      }
    })
  }

  /// The fonts this manifest annotates, each bound file read by `read` (a
  /// manifest-listed asset path; None when it cannot be read, which leaves
  /// the alias claimed with nothing under it). The one reading behind the
  /// folder boot (`load_fonts`) and the packed payload (the trailer index).
  pub fn fonts_with(&self, mut read: impl FnMut(&str) -> Option<Vec<u8>>) -> AppFonts {
    let mut app = AppFonts::default();
    for font in &self.fonts {
      if !app.aliases.contains(&font.alias) {
        app.aliases.push(font.alias.clone());
      }
      let Some(path) = font.path.as_deref().filter(|p| safe_asset_path(p)) else {
        continue;
      };
      if let Some(bytes) = read(path) {
        app.fonts.push(FontPayload { alias: Some(font.alias.clone()), bytes: std::borrow::Cow::Owned(bytes) });
      }
    }
    app
  }
}
