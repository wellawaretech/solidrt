use super::{decode_params, describe, opt, opt_f32, opt_finite_f32, opt_radius, paint, str_of};
use crate::alloy_plugins::value::PropValue;
use alloy::rendertree::Damage;
use alloy::rendertree::{TargetParams, Texture, TextureFit};

pub fn apply(
  tex: &mut Texture,
  name: &str,
  value: &PropValue,
  gpu_params: &dyn Fn(u64, TargetParams<'_>) -> Result<(), String>,
) -> Result<Option<Damage>, String> {
  Ok(Some(match name {
    "src" => {
      // null/undefined clears, number sets the id.
      let id = if value.is_null() {
        None
      } else {
        Some(value.as_f64().ok_or_else(|| format!("src must be a texture id (number), got {}", describe(value)))? as u64)
      };
      // The held params first: a src that refuses them leaves the element
      // as it was.
      if let Some((id, params)) = id.and_then(|id| Some((id, tex.params_for_src(id)?))) {
        gpu_params(id, params).map_err(|e| format!("params do not fit src {id}: {e}"))?;
      }
      tex.set_src(id)
    }
    "fit" => tex.set_fit(opt(value, |v| {
      Ok(match str_of(v, "fit")? {
        "fill" => TextureFit::Fill,
        "cover" => TextureFit::Cover,
        "contain" => TextureFit::Contain,
        "none" => TextureFit::None,
        "scale-down" => TextureFit::ScaleDown,
        v => return Err(format!("Unknown fit value \"{v}\"; expected fill, cover, contain, none or scale-down")),
      })
    })?),
    "srcX" => tex.set_src_x(opt_f32(value, "srcX")?),
    "srcY" => tex.set_src_y(opt_f32(value, "srcY")?),
    "srcW" => tex.set_src_w(opt_f32(value, "srcW")?),
    "srcH" => tex.set_src_h(opt_f32(value, "srcH")?),
    "x" => tex.set_x(opt_f32(value, "x")?),
    "y" => tex.set_y(opt_f32(value, "y")?),
    "w" => tex.set_w(opt_f32(value, "w")?),
    "h" => tex.set_h(opt_f32(value, "h")?),
    "anchorX" => tex.set_anchor_x(opt_finite_f32(value, "anchorX")?),
    "anchorY" => tex.set_anchor_y(opt_finite_f32(value, "anchorY")?),
    "blendMode" => tex.set_blend_mode(paint::blend_mode_of(value)?),
    "opacity" => tex.set_opacity(opt_f32(value, "opacity")?),
    "radius" => tex.set_radius(opt_radius(value, "radius")?),
    // Params are target state, written through the GPU channel like the
    // imperative setTargetParams (one write path; unknown names, arities,
    // and non-target ids all error there). Target state is not element
    // state, so no tree damage - the raster flush renders once per frame
    // however often a signal writes, and content damage covers any
    // enclosing snapshot boundary. The element holds them too, for a
    // target it is given later: JSX sets constant props before reactive
    // ones, so `params` often comes before the first `src`. Null or an
    // empty object lets go of them; the target keeps its last values.
    "params" => {
      let params = decode_params(value)?;
      if let Some(id) = tex.texture_id.filter(|_| !params.is_empty()) {
        gpu_params(id, TargetParams::Write(&params))?;
      }
      tex.set_params(params)
    }
    _ => return Ok(None),
  }))
}
