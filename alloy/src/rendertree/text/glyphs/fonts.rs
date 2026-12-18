// The registered fonts as the glyph engine sees them: the one reader of
// the font bytes. A face keeps the bytes (shared with the worker thread,
// which parses them with skrifa per job), a harfrust font at the default
// location, instanced on the weight axis of a variable font per requested
// weight so a `fontWeight: 700` run shapes with the 700 advances rather
// than the regular ones, on its width axis per requested stretch and on
// its italic axis for an italic run, the underline metrics the decoration
// path draws with, and the autohinter's glyph styles (its per-glyph script
// classification, invariant per font) derived here once so a rasterizer on
// either thread hints without deriving them inside a frame.
//
// Resolution by name and style: a name (an alias, or a family name
// `family_names` reads) holds every face registered under it, and a run
// picks the one CSS font matching picks for its stretch, style and weight
// (CSS Fonts 4, "Matching font styles"), the first registered on a tie.
// Several static files under one alias form one family: `fontWeight` 700
// selects the bold file, and synthetic bold or italic fills only what the
// matched face lacks.
use crate::rendertree::text::UnderlineMetrics;
use crate::rendertree::text::{FontStyle, FontWeight, RunStyle};
use crate::rendertree::FontPayload;
use harfrust::font::Variation as HarfVariation;
use harfrust::{Font, Tag};
use skrifa::attribute::Style;
use skrifa::instance::{Location, LocationRef, Size};
use skrifa::outline::GlyphStyles;
use skrifa::string::StringId;
use skrifa::{FontRef, MetadataProvider, Tag as SkrifaTag};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// The weight axis tag of a variable font (OpenType `wght`).
const WEIGHT_AXIS: &[u8; 4] = b"wght";
/// The width axis tag (OpenType `wdth`): CSS font-stretch's percentage,
/// 100 normal.
const WIDTH_AXIS: &[u8; 4] = b"wdth";
/// The italic axis tag (OpenType `ital`): a font with one draws an italic
/// run at its italic instance, with no synthetic slant.
const ITALIC_AXIS: &[u8; 4] = b"ital";
/// The `ital` axis values of an upright and an italic instance (OpenType
/// defines 0 as upright, 1 as italic).
const ITALIC_OFF: f32 = 0.0;
const ITALIC_ON: f32 = 1.0;
/// The step between `FontWeight`'s CSS numbers: Thin is 100, Black 900.
const WEIGHT_STEP: u16 = 100;
/// The first bold-class weight (CSS semibold): a request at or above it is
/// drawn emboldened on a static face whose own weight is below it (the
/// synthetic bold browsers apply to a regular face, and never to a face
/// that is bold itself).
const SYNTHETIC_BOLD_FROM: u16 = 600;
/// CSS's normal weight: a request from it to medium looks heavier first,
/// up to medium, before it looks lighter (CSS font matching).
const NORMAL_WEIGHT: u16 = 400;
/// CSS's medium weight: the top of that window, past which a heavier face
/// comes after the lighter ones.
const MEDIUM_WEIGHT: u16 = 500;
/// CSS font-stretch's normal width, in percent: a request at or below it
/// looks narrower first, one above it wider first.
const NORMAL_STRETCH: f32 = 100.0;

/// Index of a face in the set: stable for the set's life.
pub type FaceId = usize;

/// The shared font bytes: what harfrust and skrifa parse. A borrowed
/// payload (the embedded Notos) costs no copy; an owned one (a packed
/// trailer font) is moved in once.
pub type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// One registered font file.
pub struct Face {
  bytes: FontBytes,
  /// The face's name: its first family name, else the alias it was
  /// registered under, else empty.
  family: String,
  /// The font at its default location; instances derive from it.
  font: Font,
  units_per_em: f32,
  /// The weight axis range when the font is variable in weight.
  weight_axis: Option<(f32, f32)>,
  /// The width axis range when the font is variable in width.
  width_axis: Option<(f32, f32)>,
  /// The italic axis range when the font carries one.
  italic_axis: Option<(f32, f32)>,
  /// The face's own weight at its default location (OS/2 `usWeightClass`,
  /// else `head.macStyle`'s bold bit, else 400): what tells a static bold
  /// file from a static regular one.
  own_weight: u16,
  /// The face's own slant, italic, oblique or upright (OS/2
  /// `fsSelection`, else `head.macStyle`): a slanted face's glyphs are
  /// slanted already.
  own_slant: Slant,
  /// The face's own width at its default location, CSS font-stretch's
  /// percentage (OS/2 `usWidthClass`, else 100): what tells a static
  /// condensed file from a normal one.
  own_stretch: f32,
  /// The font's underline position and thickness, in em.
  underline: UnderlineMetrics,
  /// The autohinter's per-glyph styles (an Arc inside: a clone is the
  /// same set), what every hinter of the face is built with.
  styles: GlyphStyles,
  /// Instances per (weight, width bits, italic), built on first use (deriving one
  /// shares the parsed tables; only the location differs). Interior
  /// mutability so a set borrowed shared (the platform's `glyphs()`) still
  /// instances.
  instances: RefCell<HashMap<(u16, u32, bool), Font>>,
}

impl Face {
  /// The bytes, for the rasterizer's and the metrics' skrifa parse.
  pub fn bytes(&self) -> &FontBytes {
    &self.bytes
  }

  /// The autohinter's glyph styles of the face, for the rasterizer's
  /// hinters (handed to a worker job with the bytes).
  pub fn styles(&self) -> &GlyphStyles {
    &self.styles
  }

  pub fn units_per_em(&self) -> f32 {
    self.units_per_em
  }

  /// The face's name: its first family name, else its alias, else empty.
  pub fn family(&self) -> &str {
    &self.family
  }

  /// The weight axis value a requested weight resolves to, clamped into
  /// the axis range; None for a static font.
  pub fn weight_setting(&self, weight: u16) -> Option<f32> {
    self.weight_axis.map(|(min, max)| (weight as f32).clamp(min, max))
  }

  /// The width axis value a requested stretch (CSS font-stretch's
  /// percentage, 100 normal) resolves to, clamped into the axis range;
  /// None for a font without a width axis, which draws at its one width.
  pub fn width_setting(&self, stretch: f32) -> Option<f32> {
    self.width_axis.map(|(min, max)| stretch.clamp(min, max))
  }

  /// The italic axis value an italic or upright run resolves to, clamped
  /// into the axis range; None for a font without the axis.
  pub fn italic_setting(&self, italic: bool) -> Option<f32> {
    let value = if italic { ITALIC_ON } else { ITALIC_OFF };
    self.italic_axis.map(|(min, max)| value.clamp(min, max))
  }

  /// Whether a requested weight needs synthetic emboldening: the font has
  /// no weight axis, the weight is bold-class and the face itself is not
  /// (a static bold file at 700 draws as the file does).
  pub fn synthetic_bold(&self, weight: u16) -> bool {
    self.weight_axis.is_none() && weight >= SYNTHETIC_BOLD_FROM && self.own_weight < SYNTHETIC_BOLD_FROM
  }

  /// Whether an italic run needs a synthetic slant: the font has no italic
  /// axis and is not italic or oblique itself.
  pub fn synthetic_italic(&self) -> bool {
    self.italic_axis.is_none() && self.own_slant == Slant::Upright
  }

  /// Where the face stands in CSS font matching for `query`, lower first:
  /// stretch decides, then style, then weight, each by the face's range
  /// (an axis's, else its own value). An italic axis covers both styles.
  fn rank(&self, query: &FaceQuery) -> (Rank, usize, Rank) {
    let stretch = self.width_axis.unwrap_or((self.own_stretch, self.own_stretch));
    let weight = self.weight_axis.unwrap_or((self.own_weight as f32, self.own_weight as f32));
    let style = if self.italic_axis.is_some() { 0 } else { style_rank(self.own_slant, query.italic) };
    (stretch_rank(stretch, query.stretch), style, weight_rank(weight, query.weight))
  }

  /// The glyph the face's character map gives `ch`, None when the face has
  /// none for it (what a warm-up filters a repertoire through, and what
  /// fallback asks of each face in turn).
  pub fn glyph_id(&self, ch: char) -> Option<u16> {
    let id = self.font.charmap().map_unicode(ch)?.to_u32() as u16;
    (id != 0).then_some(id)
  }

  /// The face's underline geometry, from its `post` table.
  pub fn underline(&self) -> UnderlineMetrics {
    self.underline
  }

  /// The harfrust font instanced at `weight`, `stretch` and `italic` (the
  /// default location for a static font), built once per triple. A clone
  /// shares the instance.
  pub fn instance(&self, weight: u16, stretch: f32, italic: bool) -> Font {
    let axes: Vec<HarfVariation> = [
      self.weight_setting(weight).map(|value| HarfVariation { tag: Tag::new(WEIGHT_AXIS), value }),
      self.width_setting(stretch).map(|value| HarfVariation { tag: Tag::new(WIDTH_AXIS), value }),
      self.italic_setting(italic).map(|value| HarfVariation { tag: Tag::new(ITALIC_AXIS), value }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if axes.is_empty() {
      return self.font.clone();
    }
    self
      .instances
      .borrow_mut()
      .entry((weight, stretch.to_bits(), italic))
      .or_insert_with(|| self.font.instance_builder().variations(axes).build())
      .clone()
  }
}

/// A face's own slant, as CSS font matching tells the styles apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slant {
  Upright,
  Oblique,
  Italic,
}

/// What a run asks of a family's faces: CSS's weight, style and stretch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceQuery {
  /// CSS weight number, 100 to 900.
  pub weight: u16,
  pub italic: bool,
  /// CSS font-stretch's percentage, 100 normal.
  pub stretch: f32,
}

impl FaceQuery {
  /// Regular, upright, normal width.
  pub const REGULAR: FaceQuery = FaceQuery { weight: NORMAL_WEIGHT, italic: false, stretch: NORMAL_STRETCH };

  /// What `style` asks of its family.
  pub fn of(style: &RunStyle) -> Self {
    Self {
      weight: weight_value(style.font_weight),
      italic: style.font_style == FontStyle::Italic,
      stretch: style.font_stretch,
    }
  }
}

/// What a group of faces is registered under. An alias and a family name
/// of the same spelling are different groups.
#[derive(PartialEq, Eq)]
enum GroupKey {
  /// An alias: a role ("sans", "serif", "mono") or an app's own. Fallback
  /// tries these groups before the faces registered by family name alone.
  Alias(String),
  /// The family name of a face registered without an alias.
  Family(String),
}

/// The faces registered under one alias (or, for a face without one, its
/// family name): what fallback tries as a unit, its best match first.
struct Group {
  key: GroupKey,
  faces: Vec<FaceId>,
}

impl Group {
  fn aliased(&self) -> bool {
    matches!(self.key, GroupKey::Alias(_))
  }
}

/// Every registered face, resolvable by alias or family name and style.
#[derive(Default)]
pub struct FontSet {
  faces: Vec<Face>,
  /// Every face a name was registered for, in registration order.
  by_name: HashMap<String, Vec<FaceId>>,
  /// In the order of their first face's registration.
  groups: Vec<Group>,
}

/// The family alias every client registers its default face under.
const DEFAULT_ROLE: &str = "sans";

impl FontSet {
  /// Register `bytes` under `alias` and the family names the file
  /// declares, beside the faces already under them. Errs, registering
  /// nothing, when the bytes are not a font either parser reads; the
  /// caller decides what that costs (a panic at startup, a warning
  /// mid-session).
  pub fn register(&mut self, bytes: FontBytes, alias: Option<&str>) -> Result<(), String> {
    let Some(font) = Font::new(bytes.clone(), 0) else {
      return Err("not a font file (no readable table directory)".to_string());
    };
    let Ok(skrifa_font) = FontRef::from_index(bytes.as_ref().as_ref(), 0) else {
      return Err("not a font file (unreadable by the rasterizer)".to_string());
    };
    let mut weight_axis = None;
    let mut width_axis = None;
    let mut italic_axis = None;
    for axis in skrifa_font.axes().iter() {
      if axis.tag() == SkrifaTag::new(WEIGHT_AXIS) {
        weight_axis = Some((axis.min_value(), axis.max_value()));
      } else if axis.tag() == SkrifaTag::new(WIDTH_AXIS) {
        width_axis = Some((axis.min_value(), axis.max_value()));
      } else if axis.tag() == SkrifaTag::new(ITALIC_AXIS) {
        italic_axis = Some((axis.min_value(), axis.max_value()));
      }
    }
    let attributes = skrifa_font.attributes();
    let own_weight = attributes.weight.value().round() as u16;
    let own_slant = match attributes.style {
      Style::Normal => Slant::Upright,
      Style::Italic => Slant::Italic,
      Style::Oblique(_) => Slant::Oblique,
    };
    let own_stretch = attributes.stretch.percentage();
    let families = family_names(&skrifa_font);
    let underline = underline_metrics(&skrifa_font);
    let styles = GlyphStyles::new(&skrifa_font.outline_glyphs());
    let id = self.faces.len();
    let family = families.first().cloned().or_else(|| alias.map(str::to_string)).unwrap_or_default();
    self.faces.push(Face {
      bytes,
      family,
      units_per_em: font.units_per_em() as f32,
      font,
      weight_axis,
      width_axis,
      italic_axis,
      own_weight,
      own_slant,
      own_stretch,
      underline,
      styles,
      instances: RefCell::new(HashMap::new()),
    });
    let key = match alias {
      Some(alias) => GroupKey::Alias(alias.to_string()),
      None => GroupKey::Family(self.faces[id].family.clone()),
    };
    match self.groups.iter_mut().find(|g| g.key == key) {
      Some(g) => g.faces.push(id),
      None => self.groups.push(Group { key, faces: vec![id] }),
    }
    for key in alias.map(str::to_string).into_iter().chain(families) {
      let faces = self.by_name.entry(key).or_default();
      // A file may name its family more than once (a typographic record,
      // another locale).
      if !faces.contains(&id) {
        faces.push(id);
      }
    }
    Ok(())
  }

  /// Register every payload in order; `on_error` hears of each one that is
  /// not a font (alias, reason) and the set goes on without it.
  pub fn from_payloads(fonts: &[FontPayload], on_error: impl Fn(&str, &str)) -> Self {
    let mut set = Self::default();
    for FontPayload { alias, bytes } in fonts {
      let bytes: FontBytes = Arc::new(bytes.clone());
      if let Err(e) = set.register(bytes, alias.as_deref()) {
        on_error(alias.as_deref().unwrap_or("<unaliased>"), &e);
      }
    }
    set
  }

  /// The face a family name resolves to for `query`: the best match among
  /// the faces registered under the alias or family name, else among the
  /// "sans" role's (what every client registers its default face as),
  /// else among the first registered group's. None only for an empty set.
  pub fn resolve(&self, family: &str, query: &FaceQuery) -> Option<FaceId> {
    self
      .resolve_exact(family, query)
      .or_else(|| self.resolve_exact(DEFAULT_ROLE, query))
      .or_else(|| self.best(&self.groups.first()?.faces, query))
  }

  /// The best match for `query` among the faces registered under exactly
  /// `family` (an alias or a family name), with no default: None for a
  /// name nothing registered.
  pub fn resolve_exact(&self, family: &str, query: &FaceQuery) -> Option<FaceId> {
    self.best(self.by_name.get(family)?, query)
  }

  // The best match for `query` among `faces`, the first on a tie.
  fn best(&self, faces: &[FaceId], query: &FaceQuery) -> Option<FaceId> {
    faces.iter().copied().min_by_key(|&id| self.faces[id].rank(query))
  }

  pub fn face(&self, id: FaceId) -> Option<&Face> {
    self.faces.get(id)
  }

  /// The faces a cluster `primary` cannot shape in `query`'s style may
  /// come from, in the order they are tried: every face other than
  /// `primary`, by group (the faces under one alias, or one family name
  /// without), the aliased groups first, then the rest, each in
  /// registration order, and within a group its best match for `query`
  /// first. What `Fallback::Registered` searches.
  pub fn fallback_chain(&self, primary: FaceId, query: &FaceQuery) -> Vec<FaceId> {
    let aliased = self.groups.iter().filter(|g| g.aliased());
    let others = self.groups.iter().filter(|g| !g.aliased());
    let mut chain = Vec::with_capacity(self.faces.len());
    for group in aliased.chain(others) {
      let mut faces: Vec<FaceId> = group.faces.iter().copied().filter(|&id| id != primary).collect();
      faces.sort_by_key(|&id| self.faces[id].rank(query));
      chain.extend(faces);
    }
    chain
  }

  pub fn is_empty(&self) -> bool {
    self.faces.is_empty()
  }
}

/// Where a face's range of one property lies from a requested value in CSS
/// font matching, in search order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Side {
  /// The range holds the value.
  Inside,
  /// On the side searched first (lighter faces for a request below
  /// normal weight, narrower ones for a request at or below normal width).
  Near,
  /// On the other side.
  Far,
  /// Heavier than medium, for a request from normal to medium: after the
  /// lighter faces.
  PastMedium,
}

/// A face's range of one property against a requested value, lower first:
/// the side, then the distance to the range's near edge (a non-negative
/// float's bits, which order as the float does; 0 inside).
pub(crate) type Rank = (Side, u32);

// The rank of `range` for `desired`, `below_first` when the faces lighter
// or narrower than the request are searched before the heavier or wider.
fn axis_rank((low, high): (f32, f32), desired: f32, below_first: bool) -> Rank {
  let (below, distance) = if desired > high {
    (true, desired - high)
  } else if desired < low {
    (false, low - desired)
  } else {
    return (Side::Inside, 0);
  };
  (if below == below_first { Side::Near } else { Side::Far }, distance.to_bits())
}

/// CSS's weight order: a request from normal to medium looks heavier up to
/// medium, then lighter, then heavier than medium; a lighter request looks
/// lighter first, a heavier one heavier first.
pub(crate) fn weight_rank(range: (f32, f32), desired: u16) -> Rank {
  if (NORMAL_WEIGHT..=MEDIUM_WEIGHT).contains(&desired) {
    let (side, distance) = axis_rank(range, desired as f32, false);
    let past_medium = side == Side::Near && range.0 > MEDIUM_WEIGHT as f32;
    return (if past_medium { Side::PastMedium } else { side }, distance);
  }
  axis_rank(range, desired as f32, desired < NORMAL_WEIGHT)
}

/// CSS's stretch order: a request at or below normal looks narrower first,
/// one above it wider first.
pub(crate) fn stretch_rank(range: (f32, f32), desired: f32) -> Rank {
  axis_rank(range, desired, desired <= NORMAL_STRETCH)
}

// CSS's style order, lower first: an italic request looks italic, then
// oblique, then upright; an upright one upright, then oblique, then italic.
fn style_rank(slant: Slant, italic: bool) -> usize {
  let order = if italic {
    [Slant::Italic, Slant::Oblique, Slant::Upright]
  } else {
    [Slant::Upright, Slant::Oblique, Slant::Italic]
  };
  order.iter().position(|&s| s == slant).unwrap_or(order.len())
}

/// The weight enum as the CSS number the axis and the synthetic
/// bold rule read: Thin 100 through Black 900.
pub fn weight_value(weight: FontWeight) -> u16 {
  (weight as u16 + 1) * WEIGHT_STEP
}

// A face's underline geometry in em, from its `post` table; the shipped
// Notos' values for a face without one.
fn underline_metrics(font: &FontRef<'_>) -> UnderlineMetrics {
  let metrics = font.metrics(Size::unscaled(), LocationRef::default());
  let Some(underline) = metrics.underline else {
    return UnderlineMetrics::DEFAULT;
  };
  let upem = metrics.units_per_em as f32;
  UnderlineMetrics { position: -underline.offset / upem, thickness: underline.thickness / upem }
}

/// The names a font registers under besides its alias: every family
/// record of its `name` table, then every typographic family record, each
/// in table order, decoded where the encoding is known (Unicode and Mac
/// Roman; a record in another encoding decodes empty and is skipped).
pub fn family_names(font: &FontRef<'_>) -> Vec<String> {
  [StringId::FAMILY_NAME, StringId::TYPOGRAPHIC_FAMILY_NAME]
    .into_iter()
    .flat_map(|id| font.localized_strings(id))
    .map(|s| s.to_string())
    .filter(|name| !name.is_empty())
    .collect()
}

/// The location in the font's variation space for a weight, a width and
/// an italic axis setting (every other axis at its default), as the
/// metrics and the outlines read it.
pub(super) fn axis_location(
  font: &FontRef<'_>,
  weight: Option<f32>,
  width: Option<f32>,
  italic: Option<f32>,
) -> Location {
  let settings = [
    weight.map(|value| (SkrifaTag::new(WEIGHT_AXIS), value)),
    width.map(|value| (SkrifaTag::new(WIDTH_AXIS), value)),
    italic.map(|value| (SkrifaTag::new(ITALIC_AXIS), value)),
  ];
  font.axes().location(settings.into_iter().flatten())
}
