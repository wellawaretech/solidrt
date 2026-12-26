use super::{decode_params, decode_texture_bindings, describe, opt_f32, opt_finite_f32, opt_radius};
use crate::alloy_plugins::value::PropValue;
use alloy::rendertree::{Damage, Shader};

/// What a `<shader>` write asks the alloy context to check against the
/// element's paint shader before the element takes it: its params
/// (`Context::validate_paint_params`) or its sampler inputs
/// (`Context::validate_paint_inputs`). The element holds ids only, so the
/// uniform table is the context's.
pub enum PaintCheck<'a> {
  Params(&'a [(String, alloy::ParamValue)]),
  Inputs(&'a [alloy::TextureBinding]),
}

pub fn apply(
  shader: &mut Shader,
  name: &str,
  value: &PropValue,
  validate: &dyn Fn(u64, PaintCheck<'_>) -> Result<(), String>,
) -> Result<Option<Damage>, String> {
  Ok(Some(match name {
    "src" => {
      // null/undefined clears, number sets the paint shader id.
      let id = if value.is_null() {
        None
      } else {
        Some(value.as_f64().ok_or_else(|| format!("src must be a paint shader id (number), got {}", describe(value)))?
          as u64)
      };
      // What the element was given before it had a shader is checked here,
      // against the first one. A refusal leaves the element as it was.
      if let Some(id) = id {
        if let Some(params) = shader.unchecked_params() {
          validate(id, PaintCheck::Params(&params)).map_err(|e| format!("params do not fit src {id}: {e}"))?;
        }
        if let Some(textures) = shader.unchecked_textures() {
          validate(id, PaintCheck::Inputs(textures)).map_err(|e| format!("textures do not fit src {id}: {e}"))?;
        }
      }
      shader.set_src(id)
    }
    // Element state, unlike a texture's params (which are its target's):
    // validated against the current src's uniforms, then held on the node,
    // a paint damage. With no src yet they are held unchecked: JSX sets
    // constant props before reactive ones, so `params` often comes first,
    // and the src write checks them. Null or an empty object clears.
    "params" => {
      let params = decode_params(value)?;
      if let Some(id) = shader.shader_id.filter(|_| !params.is_empty()) {
        validate(id, PaintCheck::Params(&params))?;
      }
      shader.set_params(params)
    }
    "textures" => {
      let textures = decode_texture_bindings(value)?;
      if let Some(id) = shader.shader_id.filter(|_| !textures.is_empty()) {
        validate(id, PaintCheck::Inputs(&textures))?;
      }
      shader.set_textures(textures)
    }
    "radius" => shader.set_radius(opt_radius(value, "radius")?),
    "x" => shader.set_x(opt_f32(value, "x")?),
    "y" => shader.set_y(opt_f32(value, "y")?),
    "w" => shader.set_w(opt_f32(value, "w")?),
    "h" => shader.set_h(opt_f32(value, "h")?),
    "anchorX" => shader.set_anchor_x(opt_finite_f32(value, "anchorX")?),
    "anchorY" => shader.set_anchor_y(opt_finite_f32(value, "anchorY")?),
    _ => return Ok(None),
  }))
}
