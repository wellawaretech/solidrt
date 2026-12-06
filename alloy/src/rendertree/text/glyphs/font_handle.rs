// A font handle: what `flux:font` hands an app that draws glyphs itself
// (the sprite layer's text, a terminal grid). One registered face at one
// weight and style, its fallback chain, and one atlas of one cell kind
// holding cells of those faces only.
//
// The chain is explicit and fixed at creation: none (a character the face
// lacks is its notdef), the faces the app names in order, or the chain a
// `<text>` uses (`FontSet::fallback_chain`) expanded once. Every name must
// be registered, none may be the primary or repeat a face; an unknown
// primary is refused too, never silently substituted. A glyph is an
// explicit (face, glyph) pair: the face an index into `families()` (0 the
// primary), the glyph that face's own id; cells are keyed on the pair.
//
// A handle names its faces by `FaceId` into the registered set it was made
// over, and keeps each face's bytes to know that set: lattice replaces the
// registered fonts at an app switch or a Stop (after the app's eval is
// dropped, while its engine may still exist), which renumbers the faces.
// A handle made before that is stale: `prepare` errs, and a request for
// its glyphs fails, rather than shape or rasterize another font's glyphs.
//
// Cells are made from requests the owner submits to a worker
// (`requests`, one per face, then `mark_requested`) and land at the
// owner's frame (`land`). The packer exists from construction and its
// texture is created separately (`create_texture`), as the text atlas
// does, so the handle's logic is checkable without a GPU. A mask cell is
// made with the text atlas's own recipe (text_atlas::request) at phase 0,
// no darkening and the handle's hinting, so it equals the `<text>` cell
// of the same face, size, weight, stretch, italic and hinting.
use super::atlas::{create_texture, flush_texture, AtlasPacker, CellPlacement, InsertOutcome};
use super::cells::{CellKind, CellRequest, Hint};
use super::fonts::{weight_value, Face, FaceId, FontBytes, FontSet};
use super::shape::Fallback;
use super::text_atlas::{request, StyleKey};
use super::worker::CellsDone;
use crate::gpu::{SamplerState, TextureFormat};
use crate::rendertree::text::{prepare_units, FontStyle, PreparedColumns, RunStyle};
use crate::rendertree::PlatformContext;
use crate::Context;
use skrifa::outline::GlyphStyles;
use std::collections::HashSet;
use std::sync::Arc;

/// What `prepare` says for a handle made over fonts that were replaced
/// since.
const STALE: &str = "the registered fonts changed since the font was created; create the font again";

/// Where a handle's characters the primary face lacks may come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackChain<'a> {
  /// Nowhere: a missing character is the face's notdef.
  None,
  /// The chain a `<text>` uses, fixed at creation.
  Registered,
  /// These role aliases or registered family names, in order.
  Names(&'a [String]),
}

/// A cell's identity in a handle's atlas: the face, as an index into the
/// handle's faces, and that face's glyph id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
  pub face: usize,
  pub glyph: u16,
}

/// The cells one face of a handle is asked for: what the owner hands the
/// worker as one job, and lands back under `face`.
pub struct FaceRequest {
  /// Index into the handle's faces.
  pub face: usize,
  pub bytes: FontBytes,
  pub styles: GlyphStyles,
  pub request: CellRequest,
}

pub struct FontHandle {
  /// The primary first, then the chain in order.
  faces: Vec<FaceId>,
  /// Each face's name, as `Face::family` gives it.
  families: Vec<String>,
  /// Each face's bytes: the identity of the face its `FaceId` named when
  /// the handle was made (see the module header).
  bytes: Vec<FontBytes>,
  style: RunStyle,
  kind: CellKind,
  /// How a mask atlas's cells are hinted (a distance field never is).
  hint: Hint,
  packer: AtlasPacker<GlyphKey>,
  /// The packer's texture, once `create_texture` made it.
  texture: Option<u64>,
  /// Glyphs handed to the worker or already placed.
  requested: HashSet<GlyphKey>,
  /// Glyphs the worker could not make (no outline: a color glyph, an id
  /// past the font), or the full atlas refused: a request for them
  /// settles with nothing instead of waiting forever.
  failed: HashSet<GlyphKey>,
  /// Whether a full atlas was reported; once per handle is enough.
  full_logged: bool,
}

impl FontHandle {
  /// A handle over the face `style`'s family names exactly, with the
  /// fallback `chain`, and an empty atlas of `kind` cells that grows up to
  /// `max_side`. The app samples the atlas as a plain texture, so a mask
  /// atlas holds premultiplied white (rgba8). Errs on a family nothing
  /// registered, and on a chain entry that is not registered, is the
  /// primary face or repeats a face of the chain.
  pub fn new(
    fonts: &FontSet,
    style: RunStyle,
    kind: CellKind,
    hint: Hint,
    chain: FallbackChain<'_>,
    max_side: u32,
  ) -> Result<Self, String> {
    let primary = fonts
      .resolve_exact(&style.font_family)
      .ok_or_else(|| format!("font family '{}' is not a registered family or alias", style.font_family))?;
    let mut faces = vec![primary];
    match chain {
      FallbackChain::None => {}
      FallbackChain::Registered => faces.extend(fonts.fallback_chain(primary)),
      FallbackChain::Names(names) => {
        for name in names {
          let id = fonts
            .resolve_exact(name)
            .ok_or_else(|| format!("fallback '{name}' is not a registered family or alias"))?;
          if id == primary {
            return Err(format!("fallback '{name}' is the font's own face"));
          }
          if faces.contains(&id) {
            return Err(format!("fallback '{name}' repeats a face already in the chain"));
          }
          faces.push(id);
        }
      }
    }
    let registered: Vec<&Face> = faces.iter().filter_map(|&id| fonts.face(id)).collect();
    let families = registered.iter().map(|f| f.family().to_string()).collect();
    let bytes = registered.iter().map(|f| f.bytes().clone()).collect();
    let packer = AtlasPacker::new(kind, max_side).with_format(TextureFormat::Rgba8);
    Ok(Self {
      faces,
      families,
      bytes,
      style,
      kind,
      hint,
      packer,
      texture: None,
      requested: HashSet::new(),
      failed: HashSet::new(),
      full_logged: false,
    })
  }

  // The registered face at the handle's face `index`, when it is still the
  // face the handle was made over; None for an index outside the list or
  // a face the registered fonts no longer hold there.
  fn face<'f>(&self, fonts: &'f FontSet, index: usize) -> Option<&'f Face> {
    let face = fonts.face(*self.faces.get(index)?)?;
    Arc::ptr_eq(face.bytes(), &self.bytes[index]).then_some(face)
  }

  /// The names of the handle's faces: the primary as resolved, then the
  /// chain in order. A prepared glyph's face indexes this list.
  pub fn families(&self) -> &[String] {
    &self.families
  }

  pub fn style(&self) -> &RunStyle {
    &self.style
  }

  pub fn kind(&self) -> CellKind {
    self.kind
  }

  pub fn hint(&self) -> Hint {
    self.hint
  }

  /// The atlas's current size in texels.
  pub fn size(&self) -> (u32, u32) {
    self.packer.size()
  }

  /// The atlas texture, once `create_texture` made it.
  pub fn texture(&self) -> Option<u64> {
    self.texture
  }

  /// Create the atlas texture over the cells as they stand.
  pub fn create_texture(&mut self, ctx: &Context, sampler: SamplerState, label: &str) -> Result<u64, String> {
    let texture = create_texture(ctx, &mut self.packer, sampler, label)?;
    self.texture = Some(texture);
    Ok(texture)
  }

  /// Upload what changed since the last flush. Returns whether anything
  /// was sent; nothing before `create_texture`.
  pub fn flush(&mut self, ctx: &Context) -> Result<bool, String> {
    match self.texture {
      Some(texture) => flush_texture(ctx, texture, &mut self.packer),
      None => Ok(false),
    }
  }

  /// Free the texture. The handle draws nothing after this.
  pub fn destroy(&mut self, ctx: &Context) {
    if let Some(texture) = self.texture.take() {
      ctx.destroy_texture(texture);
    }
  }

  /// Shape `text` in `style` (the handle's, or the owner's per-call
  /// variant of it: size, line height, letter spacing) over the handle's
  /// faces: `prepare_units` with the chain as the fallback, as columns with
  /// the glyph table, each glyph's face an index into `families()`. Errs
  /// when the registered fonts were replaced since the handle was made.
  pub fn prepare(
    &self,
    platform: &PlatformContext,
    text: &str,
    style: &RunStyle,
    carets: bool,
  ) -> Result<PreparedColumns, String> {
    if !(0..self.faces.len()).all(|index| self.face(&platform.glyphs(), index).is_some()) {
      return Err(STALE.to_string());
    }
    let units = prepare_units(platform, text, style, &[], carets, Fallback::Faces(&self.faces[1..]));
    let mut columns = PreparedColumns::from_units(text, &units, false, carets, true);
    if let Some(table) = &mut columns.glyphs {
      for face in &mut table.face {
        // The shaper takes a glyph from the primary or a face of the list
        // it was given, all checked current above.
        *face = self.faces.iter().position(|f| f == face).ok_or(STALE)?;
      }
    }
    Ok(columns)
  }

  /// The pairs `faces[i]`, `glyphs[i]` as keys: errs on lists of different
  /// lengths or a face that is not an index into `families()`.
  pub fn keys(&self, faces: &[u16], glyphs: &[u16]) -> Result<Vec<GlyphKey>, String> {
    if faces.len() != glyphs.len() {
      return Err(format!("{} faces for {} glyphs; entry i of each is one glyph", faces.len(), glyphs.len()));
    }
    let count = self.faces.len();
    faces
      .iter()
      .zip(glyphs)
      .map(|(&face, &glyph)| {
        let face = face as usize;
        if face >= count {
          return Err(format!("face indices are in 0..{}, got {face}", count - 1));
        }
        Ok(GlyphKey { face, glyph })
      })
      .collect()
  }

  /// The cells of `keys` neither requested before nor failed, one request
  /// per face, each with that face's bytes. Submitting one is the owner's
  /// (with `mark_requested` once the worker took it). A key whose face
  /// `fonts` no longer holds (see the module header) fails here, so a
  /// request for it settles.
  pub fn requests(&mut self, fonts: &FontSet, keys: &[GlyphKey]) -> Vec<FaceRequest> {
    let mut out: Vec<FaceRequest> = Vec::new();
    for &key in keys {
      if self.requested.contains(&key) || self.failed.contains(&key) {
        continue;
      }
      if let Some(pending) = out.iter_mut().find(|r| r.face == key.face) {
        if !pending.request.glyphs.contains(&key.glyph) {
          pending.request.glyphs.push(key.glyph);
        }
        continue;
      }
      let Some(face) = self.face(fonts, key.face) else {
        self.failed.insert(key);
        continue;
      };
      let id = self.faces[key.face];
      let weight = weight_value(self.style.font_weight);
      let italic = self.style.font_style == FontStyle::Italic;
      // The text atlas's recipe at phase 0, no darkening: a handle's cells
      // are placed by their sampler (msdf) or drawn at whole pixels (mask).
      let key_style = StyleKey::new(id, self.kind.ppem(), weight, self.style.font_stretch, italic, 0.0, self.hint);
      let mut cell_request = request(face, key_style, 0, vec![key.glyph]);
      cell_request.kind = self.kind;
      out.push(FaceRequest {
        face: key.face,
        bytes: face.bytes().clone(),
        styles: face.styles().clone(),
        request: cell_request,
      });
    }
    out
  }

  /// The worker took `glyphs` of `face`: not asked for again.
  pub fn mark_requested(&mut self, face: usize, glyphs: &[u16]) {
    self.requested.extend(glyphs.iter().map(|&glyph| GlyphKey { face, glyph }));
  }

  /// Land a job's cells, made for `face`: each placed in the atlas (which
  /// grows as needed), or failed when the atlas is full at its cap (logged
  /// once per handle); the glyphs the worker could not make fail too.
  pub fn land(&mut self, face: usize, done: CellsDone) {
    for cell in done.cells {
      let key = GlyphKey { face, glyph: cell.key };
      if self.packer.insert(cell.with_key(key)) == InsertOutcome::Full {
        if !self.full_logged {
          let (width, height) = self.packer.size();
          log::warn!("[font] a font atlas is full at its {width}x{height} cap: glyphs that do not fit stay missing");
          self.full_logged = true;
        }
        self.failed.insert(key);
      }
    }
    self.failed.extend(done.failed.into_iter().map(|glyph| GlyphKey { face, glyph }));
  }

  /// Whether every one of `keys` is placed or failed: a request for them
  /// can settle.
  pub fn settled(&self, keys: &[GlyphKey]) -> bool {
    keys.iter().all(|key| self.packer.placement(*key).is_some() || self.failed.contains(key))
  }

  /// Where the cell of glyph `glyph` of face `face` (an index into
  /// `families()`) sits in the atlas; None for a face outside the list or
  /// a glyph not (yet) in the atlas.
  pub fn placement(&self, face: usize, glyph: u16) -> Option<CellPlacement> {
    if face >= self.faces.len() {
      return None;
    }
    self.packer.placement(GlyphKey { face, glyph })
  }
}
