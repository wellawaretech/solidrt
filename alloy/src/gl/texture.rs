//! The GL half of the texture story: the process-lifetime sampler-object
//! cache and the GL texture objects behind uploaded ids. The vocabulary these
//! implement (SamplerState, TextureFormat) and the UI-side registry live in
//! `gpu::texture`; everything here takes the live context and runs on the
//! raster thread.

use crate::renderer::ISize;
use glow::HasContext;
use std::num::NonZeroU32;

use super::pass::{bind_target, binding_query};
use crate::gpu::texture::{
  check_cube_faces, mip_levels, mip_size, SamplerFilter, SamplerState, SamplerWrap, TextureFormat, TextureShape,
  ANISOTROPY_LEVELS, CUBE_FACES, MIN_ANISOTROPY,
};

/// The GL sampler objects covering every SamplerState combination (filter x
/// wrap x mipmap x anisotropy level), created once on the raster thread and
/// never freed (process-lifetime). Alloy's own passes bind one of these
/// alongside each sampled texture unit: a bound sampler object overrides
/// texture-object parameters, so per-texture sampling state holds
/// regardless of what the renderer writes into the texture objects it draws,
/// and nothing alloy sets leaks into the renderer's own draws (the pass unbinds
/// on exit). The anisotropy levels are clamped to the device maximum here,
/// the one place GL exists: a state keeps the app's requested level, the
/// object behind it samples at what the device can do (1 without
/// `GL_EXT_texture_filter_anisotropic`).
pub struct SamplerCache {
  samplers: [glow::Sampler; SamplerCache::COUNT],
  /// The one comparison sampler (see `compare()`), outside the indexed
  /// state combinations: comparison is picked by the program's declared
  /// sampler type, never by SamplerState.
  compare: glow::Sampler,
}

impl SamplerCache {
  pub(crate) const COUNT: usize = 2 * 2 * 2 * ANISOTROPY_LEVELS;

  pub fn new(gl: &glow::Context, max_anisotropy: u32) -> Self {
    let mut samplers = [None; Self::COUNT];
    for filter in [SamplerFilter::Linear, SamplerFilter::Nearest] {
      for wrap in [SamplerWrap::Clamp, SamplerWrap::Repeat] {
        for mipmap in [false, true] {
          for slot in 0..ANISOTROPY_LEVELS {
            let anisotropy = MIN_ANISOTROPY << slot;
            // The base level is texture-object state, not the sampler's:
            // one object serves every base level.
            let state = SamplerState { filter, wrap, mipmap, anisotropy, ..SamplerState::default() };
            let mag = match filter {
              SamplerFilter::Linear => glow::LINEAR,
              SamplerFilter::Nearest => glow::NEAREST,
            };
            // Minification through the chain picks the nearer two levels and
            // blends them; within a level the declared filter applies.
            let min = match (filter, mipmap) {
              (_, false) => mag,
              (SamplerFilter::Linear, true) => glow::LINEAR_MIPMAP_LINEAR,
              (SamplerFilter::Nearest, true) => glow::NEAREST_MIPMAP_LINEAR,
            };
            let wrap_st = match wrap {
              SamplerWrap::Clamp => glow::CLAMP_TO_EDGE,
              SamplerWrap::Repeat => glow::REPEAT,
            };
            let device_level = u32::from(anisotropy).min(max_anisotropy);
            unsafe {
              let sampler = gl.create_sampler().expect("glGenSamplers failed");
              gl.sampler_parameter_i32(sampler, glow::TEXTURE_MIN_FILTER, min as i32);
              gl.sampler_parameter_i32(sampler, glow::TEXTURE_MAG_FILTER, mag as i32);
              gl.sampler_parameter_i32(sampler, glow::TEXTURE_WRAP_S, wrap_st as i32);
              gl.sampler_parameter_i32(sampler, glow::TEXTURE_WRAP_T, wrap_st as i32);
              // The third axis of a 3D texture; ignored on every other
              // shape, so one object serves them all.
              gl.sampler_parameter_i32(sampler, glow::TEXTURE_WRAP_R, wrap_st as i32);
              // The parameter is only legal with the extension; a device
              // without it reports a maximum of 1 and the write is skipped.
              if device_level > 1 {
                gl.sampler_parameter_f32(sampler, glow::TEXTURE_MAX_ANISOTROPY_EXT, device_level as f32);
              }
              samplers[Self::index(state)] = Some(sampler);
            }
          }
        }
      }
    }
    // The comparison sampler: LINEAR so the hardware compares the four
    // neighbours and bilinearly weights the RESULTS (2x2 PCF - the step a
    // shader-side loop cannot take, which blends depth values), LEQUAL to
    // match the `ref <= depth` convention every shadow lookup here uses.
    let compare = unsafe {
      let sampler = gl.create_sampler().expect("glGenSamplers failed");
      gl.sampler_parameter_i32(sampler, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
      gl.sampler_parameter_i32(sampler, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
      gl.sampler_parameter_i32(sampler, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
      gl.sampler_parameter_i32(sampler, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
      gl.sampler_parameter_i32(sampler, glow::TEXTURE_COMPARE_MODE, glow::COMPARE_REF_TO_TEXTURE as i32);
      gl.sampler_parameter_i32(sampler, glow::TEXTURE_COMPARE_FUNC, glow::LEQUAL as i32);
      sampler
    };
    SamplerCache { samplers: samplers.map(|s| s.expect("all sampler states populated")), compare }
  }

  pub fn get(&self, state: SamplerState) -> glow::Sampler {
    self.samplers[Self::index(state)]
  }

  /// The sampler for a `sampler2DShadow` binding: `texture(map, vec3(uv,
  /// ref))` returns the LEQUAL compare of `ref` against the depth texture,
  /// LINEAR-weighted over the 2x2 footprint. Only meaningful on a
  /// depth-format texture (the resolver enforces that).
  pub fn compare(&self) -> glow::Sampler {
    self.compare
  }

  pub(crate) fn index(state: SamplerState) -> usize {
    let base = (state.filter as usize) * 4 + (state.wrap as usize) * 2 + (state.mipmap as usize);
    base * ANISOTROPY_LEVELS + SamplerState::anisotropy_slot(state.anisotropy)
  }
}

/// The fragment stage of the comparison warm-up draw: one comparison tap
/// through the sampler the warm-up binds; the result is never read.
const COMPARE_WARM_FRAGMENT: &str =
  "uniform sampler2DShadow uDepth;\nvoid main() { fragColor = vec4(texture(uDepth, vec3(0.5, 0.5, 0.5))); }";

/// Spend the process's first comparison-sampled draw on a throwaway
/// program. On the Adreno 610 (SM-T500, OpenGL ES 3.2 V@0502.0) the first
/// program object in the process to draw through a `sampler2DShadow`
/// against a depth texture that was cleared and never drawn into keeps
/// returning 1.0 (lit) from every comparison for the rest of its life;
/// every program that draws through the comparison sampler after it is
/// fine, and setting the comparison mode on the texture object as well
/// changes nothing. In a scene that is the first receiving material, whose
/// shadow atlas holds only its clear while every caster still has zero
/// records, so no shadow ever lands on it until an engine swap compiles
/// the material again. Measured on the device, not documented by the
/// vendor; see okf/notes/adreno-first-comparison-draw.md. One 1x1 depth
/// texture cleared through its own FBO, one tap into a 1x1 color target,
/// everything deleted again: a fraction of a millisecond at raster start,
/// on every platform, so the path is always the same. Restores the FBO
/// binding and the depth state it touches; a failure only logs, the
/// warm-up is not load-bearing anywhere else.
pub(crate) fn warm_compare_sampler(gl: &glow::Context, samplers: &SamplerCache) {
  use super::pass::{render_program_to_fbo, PassInput};
  use super::program::ShaderProgram;
  use super::storage::{create_depth_texture, create_target};
  unsafe {
    let depth = match create_depth_texture(gl, 1, 1) {
      Ok(tex) => tex,
      Err(e) => {
        log::warn!("[alloy] comparison sampler warm-up skipped: {e}");
        return;
      }
    };
    let depth_fbo = match gl.create_framebuffer() {
      Ok(fbo) => fbo,
      Err(e) => {
        log::warn!("[alloy] comparison sampler warm-up skipped: glGenFramebuffers failed: {e}");
        gl.delete_texture(depth);
        return;
      }
    };
    // The clear that leaves the texture in the state a fresh shadow atlas
    // is in. Depth mask and clear-depth value are renderer-cached state:
    // saved and restored, as run_pass does.
    let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
    let prev_depth_mask = gl.get_parameter_i32(glow::DEPTH_WRITEMASK) != 0;
    let prev_clear_depth = gl.get_parameter_f32(glow::DEPTH_CLEAR_VALUE);
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(depth_fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::TEXTURE_2D, Some(depth), 0);
    gl.depth_mask(true);
    gl.clear_depth_f32(1.0);
    gl.clear(glow::DEPTH_BUFFER_BIT);
    gl.depth_mask(prev_depth_mask);
    gl.clear_depth_f32(prev_clear_depth);
    gl.bind_framebuffer(glow::FRAMEBUFFER, super::prev_framebuffer(prev_fbo));
    match (create_target(gl, 1, 1, TextureFormat::Rgba8), ShaderProgram::new_fragment(gl, COMPARE_WARM_FRAGMENT, true))
    {
      (Ok((color, color_fbo)), Ok(program)) => {
        // create_target allocates only: attach the color and check it.
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(color_fbo));
        gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(color), 0);
        let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, super::prev_framebuffer(prev_fbo));
        if status == glow::FRAMEBUFFER_COMPLETE {
          let input = PassInput::d2("uDepth", depth, Some(samplers.compare()));
          render_program_to_fbo(gl, &program, Some(color_fbo), 1, 1, &[], &[input], None);
          log::debug!("[alloy] comparison sampler warmed up");
        } else {
          log::warn!("[alloy] comparison sampler warm-up skipped: framebuffer status {status:#x}");
        }
        program.delete(gl);
        gl.delete_framebuffer(color_fbo);
        gl.delete_texture(color);
      }
      (color, program) => {
        if let Ok((color, color_fbo)) = color {
          gl.delete_framebuffer(color_fbo);
          gl.delete_texture(color);
        }
        match program {
          Ok(program) => program.delete(gl),
          Err(e) => log::warn!("[alloy] comparison sampler warm-up skipped: {e}"),
        }
      }
    }
    gl.delete_framebuffer(depth_fbo);
    gl.delete_texture(depth);
  }
}

/// A GL texture that is adopted by the renderer right after creation. The
/// renderer takes ownership of the GL name and deletes it when its Texture
/// drops, so
/// GpuTexture deliberately does NOT delete the name (no Drop impl) - doing so
/// would double-free the name and corrupt whatever live texture reuses it.
/// The exception is every non-2D shape (a cube map, a 3D texture, an array
/// texture): the renderer adopts 2D names only, so such a name stays ours and
/// the raster thread deletes it on destroy. Raster-thread-only: creation
/// and uploads are GL work.
pub struct GpuTexture {
  pub gl_texture: glow::Texture,
  pub width: u32,
  pub height: u32,
  /// The slices of a 3D texture or the layers of an array; 1 for every
  /// other shape.
  pub depth: u32,
  /// The shape; picks the bind target of every use of the name.
  pub shape: TextureShape,
  /// Declared sampling for this id; shader passes resolve it to a sampler
  /// object at bind time. The texture-object parameters set below are only a
  /// completeness fallback, not this state's storage.
  pub sampler: SamplerState,
  /// Pixel format, fixed at creation; uploads size and unpack against it.
  pub format: TextureFormat,
  /// Free-form debug name from the create (WebGPU's label), surfaced in the
  /// resource inventory and raster-side messages. Not unique; survives
  /// id-stable resizes (the raster side inherits it on replace-at-id).
  pub label: Option<String>,
}

/// Set the bound texture object's first sampled level (`TEXTURE_BASE_LEVEL`,
/// the one sampling axis that is object state rather than a sampler
/// object's; see `SamplerState::base_level`). Written unconditionally (GL's
/// default is 0) so the create paths and a live change share one call.
unsafe fn set_base_level(gl: &glow::Context, target: u32, level: u8) {
  gl.tex_parameter_i32(target, glow::TEXTURE_BASE_LEVEL, i32::from(level));
}

/// Rebuild the mip chain of `texture` from its level 0 (glGenerateMipmap
/// allocates the levels on first use). Raster-thread GL; restores the
/// texture binding it touches.
pub fn generate_mipmap(gl: &glow::Context, texture: glow::Texture) {
  unsafe {
    let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_2D);
    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
    gl.generate_mipmap(glow::TEXTURE_2D);
    gl.bind_texture(glow::TEXTURE_2D, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
  }
}

/// `generate_mipmap` for a cube map name: the chain of all six faces from
/// their level 0. Restores the cube map binding it touches.
pub fn generate_cube_mipmap(gl: &glow::Context, texture: glow::Texture) {
  unsafe {
    let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_CUBE_MAP);
    gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(texture));
    gl.generate_mipmap(glow::TEXTURE_CUBE_MAP);
    gl.bind_texture(glow::TEXTURE_CUBE_MAP, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
  }
}

/// The GL storage triple (internal format, pixel layout, component type) of
/// a format, for the allocating `glTexImage2D` calls.
pub(super) fn gl_storage(format: TextureFormat) -> (u32, u32, u32) {
  match format {
    TextureFormat::Rgba8 => (glow::RGBA8, glow::RGBA, glow::UNSIGNED_BYTE),
    TextureFormat::R8 => (glow::R8, glow::RED, glow::UNSIGNED_BYTE),
    TextureFormat::Rg8 => (glow::RG8, glow::RG, glow::UNSIGNED_BYTE),
    TextureFormat::Depth24 => (glow::DEPTH_COMPONENT24, glow::DEPTH_COMPONENT, glow::UNSIGNED_INT),
    TextureFormat::R32f => (glow::R32F, glow::RED, glow::FLOAT),
    TextureFormat::Rgba32f => (glow::RGBA32F, glow::RGBA, glow::FLOAT),
    TextureFormat::Rgba16f => (glow::RGBA16F, glow::RGBA, glow::HALF_FLOAT),
    TextureFormat::Rgba32ui => (glow::RGBA32UI, glow::RGBA_INTEGER, glow::UNSIGNED_INT),
    TextureFormat::R8ui => (glow::R8UI, glow::RED_INTEGER, glow::UNSIGNED_BYTE),
    TextureFormat::Rg8ui => (glow::RG8UI, glow::RG_INTEGER, glow::UNSIGNED_BYTE),
    TextureFormat::Rgba8ui => (glow::RGBA8UI, glow::RGBA_INTEGER, glow::UNSIGNED_BYTE),
    TextureFormat::Rgba8Srgb => (glow::SRGB8_ALPHA8, glow::RGBA, glow::UNSIGNED_BYTE),
    // Compressed storage is allocated by glCompressedTexImage2D from the
    // blocks themselves (`new_compressed`); the layout and type are moot.
    TextureFormat::Etc2Rgba8 => (glow::COMPRESSED_RGBA8_ETC2_EAC, glow::RGBA, glow::UNSIGNED_BYTE),
    TextureFormat::Etc2Rgba8Srgb => (glow::COMPRESSED_SRGB8_ALPHA8_ETC2_EAC, glow::RGBA, glow::UNSIGNED_BYTE),
    TextureFormat::Bc7Rgba8 => (glow::COMPRESSED_RGBA_BPTC_UNORM, glow::RGBA, glow::UNSIGNED_BYTE),
    TextureFormat::Bc7Rgba8Srgb => (glow::COMPRESSED_SRGB_ALPHA_BPTC_UNORM, glow::RGBA, glow::UNSIGNED_BYTE),
  }
}

/// The completeness-fallback filter of a texture object (see `new`): depth
/// and 32-bit float textures are only complete at NEAREST.
fn fallback_filter(format: TextureFormat) -> u32 {
  if !format.filterable() {
    glow::NEAREST
  } else {
    glow::LINEAR
  }
}

impl GpuTexture {
  pub fn new(gl: &glow::Context, size: ISize, sampler: SamplerState, format: TextureFormat) -> Self {
    let (width, height) = (size.width as u32, size.height as u32);
    let (internal, layout, ty) = gl_storage(format);
    unsafe {
      let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_2D);
      let gl_texture = gl.create_texture().expect("glGenTextures failed");
      gl.bind_texture(glow::TEXTURE_2D, Some(gl_texture));
      gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        internal as i32,
        width as i32,
        height as i32,
        0,
        layout,
        ty,
        glow::PixelUnpackData::Slice(None),
      );
      // No mips exist: the default MIN_FILTER references mipmaps, which would
      // make the texture sampling-incomplete (reads as black) when the renderer
      // samples it. Completeness fallback only - the declared SamplerState is
      // applied via sampler objects in alloy's passes and via per-draw
      // sampling in the renderer, never through these parameters (the renderer
      // rewrites them on every draw of the texture). Depth and 32-bit float
      // textures are only complete at NEAREST (float linear needs an
      // extension).
      let filter = fallback_filter(format);
      gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter as i32);
      gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter as i32);
      set_base_level(gl, glow::TEXTURE_2D, sampler.base_level);
      gl.bind_texture(glow::TEXTURE_2D, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
      GpuTexture { gl_texture, width, height, depth: 1, shape: TextureShape::D2, sampler, format, label: None }
    }
  }

  /// A block-compressed 2D texture (`TextureFormat::is_compressed`),
  /// allocated and filled in one go from `blocks`: the base level alone, or
  /// with `sampler.mipmap` the full chain level-major
  /// (`TextureFormat::chain_byte_len`; checked UI-side, backstopped here),
  /// one glCompressedTexImage2D per level. Create-once like a cube map:
  /// `upload` refuses it (no chain can be regenerated, and compressed
  /// storage takes no glTexSubImage2D). Restores the 2D binding it touches.
  pub fn new_compressed(
    gl: &glow::Context,
    size: ISize,
    blocks: &[u8],
    sampler: SamplerState,
    format: TextureFormat,
  ) -> Result<Self, String> {
    let (width, height) = (size.width as u32, size.height as u32);
    let levels = if sampler.mipmap { mip_levels(width.max(height)) } else { 1 };
    let expected = if sampler.mipmap { format.chain_byte_len(width, height) } else { format.byte_len(width, height) };
    if blocks.len() != expected {
      return Err(format!(
        "{} {width}x{height} with {levels} level(s) takes {expected} bytes, got {}",
        format.name(),
        blocks.len()
      ));
    }
    let (internal, _, _) = gl_storage(format);
    unsafe {
      let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_2D);
      let gl_texture = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
      gl.bind_texture(glow::TEXTURE_2D, Some(gl_texture));
      let mut offset = 0;
      for level in 0..levels {
        let (w, h) = (mip_size(width, level), mip_size(height, level));
        let len = format.byte_len(w, h);
        gl.compressed_tex_image_2d(
          glow::TEXTURE_2D,
          level as i32,
          internal as i32,
          w as i32,
          h as i32,
          0,
          len as i32,
          &blocks[offset..offset + len],
        );
        offset += len;
      }
      // The chain is complete as uploaded (or absent); the fallback filter
      // keeps the object sampling-complete for the renderer like `new`.
      gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, levels as i32 - 1);
      let filter = fallback_filter(format);
      gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter as i32);
      gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter as i32);
      set_base_level(gl, glow::TEXTURE_2D, sampler.base_level);
      gl.bind_texture(glow::TEXTURE_2D, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
      Ok(GpuTexture { gl_texture, width, height, depth: 1, shape: TextureShape::D2, sampler, format, label: None })
    }
  }

  /// A cube map from six `size` x `size` faces in GL order (+X, -X, +Y, -Y,
  /// +Z, -Z), each `format.byte_len(size, size)` bytes, or from an explicit
  /// mip chain (the full chain level-major; see `check_cube_faces` - checked
  /// UI-side, backstopped here), allocated and uploaded in one go - a cube
  /// map is create-once. The mip chain, when the sampling declares one, is
  /// generated from the six faces here, or uploaded level by level when
  /// given explicitly (no generation, so no color-renderable format
  /// needed). Wrap modes do not apply: GLES 3.0 filters across cube faces
  /// seamlessly. Restores the cube map binding it touches.
  pub fn new_cube(
    gl: &glow::Context,
    size: u32,
    faces: &[Vec<u8>],
    sampler: SamplerState,
    format: TextureFormat,
  ) -> Result<Self, String> {
    let levels = check_cube_faces(size, faces, format)?;
    let (internal, layout, ty) = gl_storage(format);
    let (_, _, alignment) =
      upload_layout(format).ok_or_else(|| format!("{} is not an upload format", format.name()))?;
    unsafe {
      let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_CUBE_MAP);
      let gl_texture = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
      gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(gl_texture));
      gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, alignment);
      for (i, face) in faces.iter().enumerate() {
        let level = (i / CUBE_FACES) as u32;
        let edge = mip_size(size, level) as i32;
        gl.tex_image_2d(
          glow::TEXTURE_CUBE_MAP_POSITIVE_X + (i % CUBE_FACES) as u32,
          level as i32,
          internal as i32,
          edge,
          edge,
          0,
          layout,
          ty,
          glow::PixelUnpackData::Slice(Some(face)),
        );
      }
      if alignment != 4 {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
      }
      let filter = fallback_filter(format);
      gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, glow::TEXTURE_MIN_FILTER, filter as i32);
      gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, glow::TEXTURE_MAG_FILTER, filter as i32);
      if sampler.mipmap && levels == 1 {
        gl.generate_mipmap(glow::TEXTURE_CUBE_MAP);
      }
      // After the chain exists: a raised base level would derive it from
      // the level the id starts at (see generate_chain).
      set_base_level(gl, glow::TEXTURE_CUBE_MAP, sampler.base_level);
      gl.bind_texture(glow::TEXTURE_CUBE_MAP, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
      Ok(GpuTexture {
        gl_texture,
        width: size,
        height: size,
        depth: 1,
        shape: TextureShape::Cube,
        sampler,
        format,
        label: None,
      })
    }
  }

  /// A volume (`TextureShape::D3` or `D2Array`): `depth` slices or layers
  /// of `width` x `height` at `format`, allocated as immutable storage
  /// (glTexStorage3D: every level of the chain at once when the sampling
  /// declares one, complete by construction) and filled from `pixels`,
  /// slice-major (`depth` x `format.byte_len(width, height)` bytes,
  /// checked UI-side, backstopped here) through the box upload path. The
  /// chain, when declared, is generated from the volume. Mutable: the
  /// whole volume (`upload`) or a box of it (`upload_box`) re-uploads in
  /// place. Restores the shape's binding it touches.
  pub fn new_volume(
    gl: &glow::Context,
    shape: TextureShape,
    width: u32,
    height: u32,
    depth: u32,
    pixels: &[u8],
    sampler: SamplerState,
    format: TextureFormat,
  ) -> Result<Self, String> {
    if !shape.is_volume() {
      return Err(format!("{} is not a volume shape", shape.name()));
    }
    let expected = format.byte_len(width, height) * depth as usize;
    if pixels.len() != expected {
      return Err(format!("{} {width}x{height}x{depth} takes {expected} bytes, got {}", format.name(), pixels.len()));
    }
    if upload_layout(format).is_none() {
      return Err(format!("{} is not a volume upload format", format.name()));
    }
    let levels = if sampler.mipmap { shape.mip_levels(width, height, depth) } else { 1 };
    let (internal, _, _) = gl_storage(format);
    let target = bind_target(shape);
    unsafe {
      let prev = gl.get_parameter_i32(binding_query(shape));
      let gl_texture = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
      gl.bind_texture(target, Some(gl_texture));
      gl.tex_storage_3d(target, levels as i32, internal, width as i32, height as i32, depth as i32);
      // Immutable storage sizes the chain itself; the fallback filter keeps
      // the object sampling-complete like `new` (the declared sampling is
      // applied through sampler objects at bind).
      let filter = fallback_filter(format);
      gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, filter as i32);
      gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, filter as i32);
      set_base_level(gl, target, sampler.base_level);
      gl.bind_texture(target, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
      let texture = GpuTexture { gl_texture, width, height, depth, shape, sampler, format, label: None };
      texture.upload_inner(gl, Some(pixels), ISize::new(width as i64, height as i64));
      Ok(texture)
    }
  }

  /// Upload `data` from client memory: the driver copies it out before the
  /// call returns.
  pub fn upload(&self, gl: &glow::Context, data: &[u8], size: ISize) {
    self.upload_inner(gl, Some(data), size);
  }

  /// Upload from whatever is currently bound as GL_PIXEL_UNPACK_BUFFER (see
  /// UploadStaging), reading it from offset 0. The pixels are already in GPU
  /// memory, so the driver is free to service the copy asynchronously.
  pub fn upload_staged(&self, gl: &glow::Context, size: ISize) {
    self.upload_inner(gl, None, size);
  }

  /// Upload `data` from client memory into the `width` x `height` rect at
  /// (`x`, `y`) of level 0, leaving the mip chain alone: a caller writing
  /// several rects (a glyph atlas flush) regenerates it once after, with
  /// `regenerate_mipmaps`. No pixel-unpack buffer may be bound.
  pub fn upload_rect(&self, gl: &glow::Context, data: &[u8], x: u32, y: u32, width: u32, height: u32) {
    if self.shape != TextureShape::D2 {
      // Gated UI-side (a cube map is create-once, a volume takes a box);
      // backstop.
      log::warn!("[alloy] rect upload into {} ignored: a rect is a 2D upload", self.shape.describe());
      return;
    }
    let Some((gl_format, ty, alignment)) = upload_layout(self.format) else {
      log::warn!("[alloy] rect upload into a {} texture ignored: it is not an upload format", self.format.name());
      return;
    };
    unsafe {
      let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_2D);
      gl.bind_texture(glow::TEXTURE_2D, Some(self.gl_texture));
      gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, alignment);
      gl.tex_sub_image_2d(
        glow::TEXTURE_2D,
        0,
        x as i32,
        y as i32,
        width as i32,
        height as i32,
        gl_format,
        ty,
        glow::PixelUnpackData::Slice(Some(data)),
      );
      // Shared context state (see upload_inner): back to the GL default.
      if alignment != 4 {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
      }
      gl.bind_texture(glow::TEXTURE_2D, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
    }
  }

  /// Upload `data` from client memory into the `width` x `height` x `depth`
  /// box at (`x`, `y`, `z`) of level 0 of a volume (`z` a slice of a 3D
  /// texture, a layer of an array), slice-major and tightly packed,
  /// leaving the mip chain alone like `upload_rect`: the caller writing
  /// several boxes (a brick pool's dirty bricks) regenerates it once after,
  /// with `regenerate_mipmaps`. No pixel-unpack buffer may be bound.
  #[allow(clippy::too_many_arguments)]
  pub fn upload_box(
    &self,
    gl: &glow::Context,
    data: &[u8],
    x: u32,
    y: u32,
    z: u32,
    width: u32,
    height: u32,
    depth: u32,
  ) {
    if !self.shape.is_volume() {
      // Gated UI-side (a 2D texture takes a rect); backstop.
      log::warn!("[alloy] box upload into {} ignored: a box is a volume upload", self.shape.describe());
      return;
    }
    let Some((gl_format, ty, alignment)) = upload_layout(self.format) else {
      log::warn!("[alloy] box upload into a {} texture ignored: it is not an upload format", self.format.name());
      return;
    };
    let target = bind_target(self.shape);
    unsafe {
      let prev = gl.get_parameter_i32(binding_query(self.shape));
      gl.bind_texture(target, Some(self.gl_texture));
      gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, alignment);
      gl.tex_sub_image_3d(
        target,
        0,
        x as i32,
        y as i32,
        z as i32,
        width as i32,
        height as i32,
        depth as i32,
        gl_format,
        ty,
        glow::PixelUnpackData::Slice(Some(data)),
      );
      // Shared context state (see upload_inner): back to the GL default.
      if alignment != 4 {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
      }
      gl.bind_texture(target, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
    }
  }

  /// Storage like `like`'s on the current context, content undefined: the
  /// context-loss rebuild (okf/done/gpu-context-loss.md), where every id
  /// must exist again at its declared size, shape, format and sampling
  /// before anything draws, and the content is the owner's to re-supply.
  /// Every level a mip-sampled id samples is allocated, so the object is
  /// complete; a chain the uploads regenerate is regenerated at the next
  /// upload as always. Compressed storage, which no upload ever
  /// respecifies, is immutable (glTexStorage2D), as a volume's is.
  pub fn allocate_like(gl: &glow::Context, like: &GpuTexture) -> Result<GpuTexture, String> {
    let (width, height, depth, format, sampler, shape) =
      (like.width, like.height, like.depth, like.format, like.sampler, like.shape);
    let (internal, layout, ty) = gl_storage(format);
    let filter = fallback_filter(format);
    let size = ISize::new(width as i64, height as i64);
    let texture = match shape {
      TextureShape::D2 if !format.is_compressed() => {
        let texture = GpuTexture::new(gl, size, sampler, format);
        texture.regenerate_mipmaps(gl);
        texture
      }
      TextureShape::D2 => unsafe {
        let levels = if sampler.mipmap { mip_levels(width.max(height)) } else { 1 };
        let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_2D);
        let gl_texture = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
        gl.bind_texture(glow::TEXTURE_2D, Some(gl_texture));
        gl.tex_storage_2d(glow::TEXTURE_2D, levels as i32, internal, width as i32, height as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter as i32);
        set_base_level(gl, glow::TEXTURE_2D, sampler.base_level);
        gl.bind_texture(glow::TEXTURE_2D, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
        GpuTexture { gl_texture, width, height, depth: 1, shape, sampler, format, label: None }
      },
      TextureShape::Cube => unsafe {
        let levels = if sampler.mipmap { mip_levels(width) } else { 1 };
        let prev = gl.get_parameter_i32(glow::TEXTURE_BINDING_CUBE_MAP);
        let gl_texture = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
        gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(gl_texture));
        for level in 0..levels {
          let edge = mip_size(width, level) as i32;
          for face in 0..CUBE_FACES as u32 {
            gl.tex_image_2d(
              glow::TEXTURE_CUBE_MAP_POSITIVE_X + face,
              level as i32,
              internal as i32,
              edge,
              edge,
              0,
              layout,
              ty,
              glow::PixelUnpackData::Slice(None),
            );
          }
        }
        gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, glow::TEXTURE_MIN_FILTER, filter as i32);
        gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, glow::TEXTURE_MAG_FILTER, filter as i32);
        set_base_level(gl, glow::TEXTURE_CUBE_MAP, sampler.base_level);
        gl.bind_texture(glow::TEXTURE_CUBE_MAP, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
        GpuTexture { gl_texture, width, height, depth: 1, shape, sampler, format, label: None }
      },
      TextureShape::D3 | TextureShape::D2Array => unsafe {
        let levels = if sampler.mipmap { shape.mip_levels(width, height, depth) } else { 1 };
        let target = bind_target(shape);
        let prev = gl.get_parameter_i32(binding_query(shape));
        let gl_texture = gl.create_texture().map_err(|e| format!("glGenTextures failed: {e}"))?;
        gl.bind_texture(target, Some(gl_texture));
        gl.tex_storage_3d(target, levels as i32, internal, width as i32, height as i32, depth as i32);
        gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, filter as i32);
        gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, filter as i32);
        set_base_level(gl, target, sampler.base_level);
        gl.bind_texture(target, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
        GpuTexture { gl_texture, width, height, depth, shape, sampler, format, label: None }
      },
    };
    Ok(GpuTexture { label: like.label.clone(), ..texture })
  }

  /// Rebuild the mip chain from level 0, when the id keeps one; a no-op
  /// otherwise (and on a cube map, whose chain is fixed at creation). The
  /// whole-frame and whole-volume uploads do this themselves.
  pub fn regenerate_mipmaps(&self, gl: &glow::Context) {
    if !self.sampler.mipmap || self.shape == TextureShape::Cube {
      return;
    }
    let target = bind_target(self.shape);
    unsafe {
      let prev = gl.get_parameter_i32(binding_query(self.shape));
      gl.bind_texture(target, Some(self.gl_texture));
      self.generate_chain(gl, target);
      gl.bind_texture(target, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
    }
  }

  /// glGenerateMipmap on the bound `target`, from level 0. GL derives the
  /// chain from BASE_LEVEL down, so a raised base level is dropped to 0
  /// for the call and restored after it; left in place, every level under
  /// it would be derived from the level the id starts sampling at, and
  /// that level itself would keep its stale content.
  unsafe fn generate_chain(&self, gl: &glow::Context, target: u32) {
    let base = self.sampler.base_level;
    if base > 0 {
      set_base_level(gl, target, 0);
    }
    gl.generate_mipmap(target);
    if base > 0 {
      set_base_level(gl, target, base);
    }
  }

  /// Change the id's declared sampling in place (`set_texture_sampling`):
  /// the state shader passes resolve to a sampler object at bind, plus the
  /// one axis that is texture-object state, the base level, applied to the
  /// object now. The chain is storage and does not change here (the mip
  /// flag is kept by the UI side).
  pub fn set_sampler(&mut self, gl: &glow::Context, sampler: SamplerState) {
    let base_changed = sampler.base_level != self.sampler.base_level;
    self.sampler = sampler;
    if !base_changed {
      return;
    }
    let target = bind_target(self.shape);
    unsafe {
      let prev = gl.get_parameter_i32(binding_query(self.shape));
      gl.bind_texture(target, Some(self.gl_texture));
      set_base_level(gl, target, sampler.base_level);
      gl.bind_texture(target, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
    }
  }

  /// The whole-frame (2D) or whole-volume (3D, array) upload of level 0,
  /// from client memory or from the bound pixel-unpack buffer, followed by
  /// the chain regeneration when the id keeps one.
  fn upload_inner(&self, gl: &glow::Context, data: Option<&[u8]>, size: ISize) {
    if self.shape == TextureShape::Cube {
      // Gated UI-side (a cube map is create-once); backstop.
      log::warn!("[alloy] upload into a cube map ignored: cube maps are create-once");
      return;
    }
    let (width, height) = (size.width as i32, size.height as i32);
    // RGBA8 rows are width*4, always a multiple of 4, so the default unpack
    // alignment holds. R8 rows are width*1 and must unpack at alignment 1 or
    // any width not divisible by 4 reads rows off by their padding - the
    // whole reason the format exists is to avoid that per-frame repacking.
    // RG8 rows are width*2; alignment 1 is correct for every width. Float
    // rows are multiples of 4 bytes at any width, so the default holds.
    let Some((gl_format, ty, alignment)) = upload_layout(self.format) else {
      // Gated UI-side (a depth id is not an upload texture, a compressed
      // one is create-once); backstop.
      log::warn!("[alloy] upload into a {} texture ignored: it is not an upload format", self.format.name());
      return;
    };
    let target = bind_target(self.shape);
    unsafe {
      let prev = gl.get_parameter_i32(binding_query(self.shape));
      gl.bind_texture(target, Some(self.gl_texture));
      gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, alignment);
      let pixels = match data {
        Some(pixels) => glow::PixelUnpackData::Slice(Some(pixels)),
        None => glow::PixelUnpackData::BufferOffset(0),
      };
      if self.shape.is_volume() {
        gl.tex_sub_image_3d(target, 0, 0, 0, 0, width, height, self.depth as i32, gl_format, ty, pixels);
      } else {
        gl.tex_sub_image_2d(target, 0, 0, 0, width, height, gl_format, ty, pixels);
      }
      // Unpack alignment is context state shared with the renderer's own uploads
      // (glyph atlas), which assume the GL default of 4; restore it.
      if alignment != 4 {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
      }
      if self.sampler.mipmap {
        self.generate_chain(gl, target);
      }
      gl.bind_texture(target, NonZeroU32::new(prev as u32).map(glow::NativeTexture));
      // No glFinish: the texture is sampled later on this same (single) GL
      // context, so program order already sequences the upload first.
    }
  }
}

/// The unpack layout (pixel format, component type, row alignment) of an
/// upload format; None for the render-written depth format and the
/// create-once compressed formats (`new_compressed` fills those).
fn upload_layout(format: TextureFormat) -> Option<(u32, u32, i32)> {
  match format {
    TextureFormat::Rgba8 => Some((glow::RGBA, glow::UNSIGNED_BYTE, 4)),
    TextureFormat::R8 => Some((glow::RED, glow::UNSIGNED_BYTE, 1)),
    TextureFormat::Rg8 => Some((glow::RG, glow::UNSIGNED_BYTE, 1)),
    TextureFormat::R32f => Some((glow::RED, glow::FLOAT, 4)),
    TextureFormat::Rgba32f => Some((glow::RGBA, glow::FLOAT, 4)),
    TextureFormat::Rgba16f => Some((glow::RGBA, glow::HALF_FLOAT, 4)),
    TextureFormat::Rgba32ui => Some((glow::RGBA_INTEGER, glow::UNSIGNED_INT, 4)),
    TextureFormat::R8ui => Some((glow::RED_INTEGER, glow::UNSIGNED_BYTE, 1)),
    TextureFormat::Rg8ui => Some((glow::RG_INTEGER, glow::UNSIGNED_BYTE, 1)),
    TextureFormat::Rgba8ui => Some((glow::RGBA_INTEGER, glow::UNSIGNED_BYTE, 4)),
    TextureFormat::Rgba8Srgb => Some((glow::RGBA, glow::UNSIGNED_BYTE, 4)),
    TextureFormat::Depth24
    | TextureFormat::Etc2Rgba8
    | TextureFormat::Etc2Rgba8Srgb
    | TextureFormat::Bc7Rgba8
    | TextureFormat::Bc7Rgba8Srgb => None,
  }
}
