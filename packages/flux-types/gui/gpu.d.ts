// Low-level GPU textures and shaders (gui-enabled runtime only). The
// imperative primitive; @solidrt/core's gpu helpers add reactive auto-cleanup
// on top. Each id space has its own destroyer: texture ids (the public token
// used as `<texture src>` and sampler inputs -> destroyTexture), buffer ids
// (-> destroyBuffer), and the raw shading layer's shader-stage ids
// (-> destroyShader), program ids (-> destroyProgram), render-pipeline
// ids (-> destroyRenderPipeline), and paint shader ids (-> destroyPaintShader).
// Layering: compileShader/linkProgram are the raw GL primitives (complete
// sources, explicit header opt-in); compileFragmentProgram is their one
// shorthand (a fragment body over the runtime's covering-triangle vertex
// stage, as one program); createRenderPipeline pairs a program with
// draw state (topology, blend, cull, depth, vertex layout - how it draws);
// createShaderTarget builds a texture-backed target over a pipeline (size,
// buffer, uniforms, clear - where it draws); createDrawTarget holds an
// ordered, mutable LIST of such draws in one target (addDraw/removeDraw +
// per-entry setters, sharing one depth buffer) - the multi-pass render pass.
// createShaderTexture/createPipelineTexture are fused conveniences (compile +
// link + pipeline + target in one call, header on request) - named for what
// they return. createPaintShader is the one shader with no target: a
// fragment program a `<shader>` element draws straight into the frame.
//
// Sampling is a per-texture property declared at creation: every create path
// accepts `{ filter?, wrap?, mipmap? }` ("linear"/"nearest", "clamp"/"repeat",
// boolean; defaults linear + clamp + no mips for every origin). The state
// follows the id everywhere it is sampled - shader passes and `<texture>`
// display alike - and survives id-stable resizes. It cannot be changed after
// creation. `mipmap: true` keeps a mip chain on the id, regenerated after
// every upload or render, so shader sampling minifies without aliasing.
//
// Compositing several targets is a render-tree job, not a shader one: stack
// `<texture>` elements and set their `blendMode` (the full Skia set, e.g.
// "plus" for an additive pass over a base pass) instead of writing a pass that
// samples both. WITHIN one pipeline draw, `blend: "add"` accumulates
// overlapping geometry additively; anything else (a shader texture, or a
// pipeline without the option) draws with GL blending disabled and overwrites.
//
// The render contract. A target's contents are a pure function of its inputs
// (params, bound textures, geometry): the runtime renders it whenever inputs
// change - zero, one, or many times per frame, at its discretion - so a pass
// must not depend on its own previous output or on how often it runs. When a
// pass IS state (accumulation, feedback, simulation), create the target with
// `render: "manual"`: the runtime then never renders it, only an explicit
// renderTarget(id) does, in call order - the app owns the stepping. Targets
// sampling a manual target update after each explicit render; a manual
// target's own params/geometry writes take effect at its next render.
// `loadOp: "load"` (manual-only) keeps the previous contents under each
// draw - single-target accumulation - and copyTexture(src, dst) seeds or
// snapshots a manual target GPU-side. Both compose with renderTarget in
// call order.
//
// Async twins. Each call that compiles (compileShader, linkProgram,
// compileFragmentProgram, createShaderTexture, createPipelineTexture,
// createPaintShader) and readTexture has an `Async` twin that takes the
// same arguments and resolves the same id or result. The sync forms stay:
// they suit startup compiles, one-shot bakes and tests that read after a
// render, and a bad shader throws on the line that wrote it. Reach for a
// twin for work that happens while the app animates (a shader editor,
// live coding, a per-frame readback). Errors: everything the call itself
// can check (an unknown id, a wrong stage kind, a header that does not
// match the `header` option, a size over a limit, a bad vocabulary word,
// a texture that cannot be read back) throws at the call, under the twin's
// name; only what needs the compiled program rejects, with the message
// the sync form throws (the compile or link log, a GPU loss during the
// job, and for the fused twins an unknown param or a sampler binding the
// shader does not take). Ordering: a twin takes its place in the one
// command order like every GPU call; readTextureAsync reads the pixels as
// of its call (a renderTarget, copyTexture or upload issued before it is
// included, one issued after it is not). Delivery: the promise settles at
// the start of a later frame, and the job holds the app awake until it
// lands, so `settle` waits for it. Nothing cancels a job: a caller that no
// longer wants a result destroys it when it arrives. Where
// `limits.parallelShaderCompile` is true the compile runs off the render
// thread and no frame waits on it; elsewhere it still frees the app's
// thread, but the render thread compiles at the command and a frame can
// drop.
//
// The pixel contract. Three facts hold for every texture and target:
//
// - Clip space is y-down. `gl_Position` y = -1 is the top of the target, +1
//   the bottom (GL's row 0 is clip y = -1, and the renderer samples row 0 as
//   the top). A vertex stage carrying camera-up geometry must negate y, or fold
//   the flip into its projection, or it draws upside down: Vulkan's
//   convention, not desktop GL's. The runtime's vertex stage absorbs the same
//   flip already, so `vUV` is 0..1 with top-left origin and a fragment body
//   never sees it.
// - Color is premultiplied alpha. A target's RGB is expected already
//   multiplied by its A - `vec4(rgb * a, a)`, not `vec4(rgb, a)`, which
//   composites as opaque. That is what the renderer composites and what
//   `<texture blendMode>` blends; `clearColor` is premultiplied too, so the
//   default transparent black needs no thought.
// - Values are non-linear RGBA8, with no color-space concept. Every texture
//   and target holds 8-bit RGBA UNORM exactly as written; nothing converts to
//   or from linear light. `filter: "linear"` averages and `blend: "add"`
//   accumulates non-linear values - the usual approximation, stated so
//   shaders written today stay correct if a format vocabulary arrives.

declare module "flux:gpu" {
  /**
   * A GPU texture handle: what every texture-producing call returns and every
   * texture-consuming site takes (`<texture src>`, sampler bindings, the
   * texture mutators and destroyTexture). At runtime it is a plain number;
   * the brand exists so each id space is its own type and a cross-space slip
   * - `destroyBuffer(textureId)`, `createShaderTarget(programId, ...)` - is a
   * type error instead of an operation on an unrelated live resource (every
   * space counts from 1, so a wrong id is usually a valid id in the wrong
   * space). Ids widen to number freely; only number -> id is blocked.
   */
  export type TextureId = number & { readonly __texture: unique symbol }
  /** The vertex-buffer id space ({@link createBuffer}); see {@link TextureId} for the brand model. */
  export type BufferId = number & { readonly __buffer: unique symbol }
  /** The compiled-stage id space ({@link compileShader}); see {@link TextureId} for the brand model. */
  export type ShaderStageId = number & { readonly __shaderStage: unique symbol }
  /** The linked-program id space ({@link linkProgram}); see {@link TextureId} for the brand model. */
  export type ProgramId = number & { readonly __program: unique symbol }
  /** The render-pipeline id space ({@link createRenderPipeline}); see {@link TextureId} for the brand model. */
  export type RenderPipelineId = number & { readonly __renderPipeline: unique symbol }
  /** The paint shader id space ({@link createPaintShader}); see {@link TextureId} for the brand model. */
  export type PaintShaderId = number & { readonly __paintShader: unique symbol }
  /**
   * A draw-entry handle on a draw target ({@link addDraw}); see
   * {@link TextureId} for the brand model. Target-scoped and stable: an id
   * keeps naming its entry across other adds and removes (never an index),
   * and a removed entry's id errors from then on rather than aliasing.
   */
  export type DrawId = number & { readonly __draw: unique symbol }
  /**
   * Shader uniform values by name. A number drives a scalar uniform (`float`,
   * or `int`/`bool`, truncated); a flat number array drives a typed uniform
   * whose declared GLSL type sets the expected length: 2/3/4 for
   * `vec2`/`vec3`/`vec4`, 16 (column-major) for `mat4`. An array uniform
   * (`vec3 uLight[4]`) goes by its bare name and takes one flat array of
   * element length times array size (12 here; a light list or palette is one
   * write). Dispatch follows the
   * shader's own declaration, and every write is validated against it at the
   * call site: a name with no active uniform, a value whose length does not
   * fit the declared type, a `sampler2D` named here (samplers bind via
   * `textures`), or a value that is not a number / number array throws.
   * A uniform that is declared but optimized out by the compiler is accepted
   * with a warning and the write is skipped, so one param object can drive
   * shader variants that do not all use every uniform.
   * An `undefined` (or `null`) value is skipped, so conditional spreads stay
   * usable. A `Float32Array`/`Float64Array` is accepted as a flat array. The
   * same decoder serves the `<texture params>`, view and window shader props,
   * so the prop and the imperative path accept and reject identically.
   */
  export type ShaderParams = Record<string, number | number[] | Float32Array | Float64Array>
  /** Magnification/minification filter; "linear" (default) or hard-pixel "nearest". */
  export type FilterMode = "linear" | "nearest"
  /** Sampling outside 0..1: "clamp" (default, extend edge pixels) or "repeat" (tile). */
  export type WrapMode = "clamp" | "repeat"
  /**
   * Per-texture sampling, declared at creation as a property of the id.
   * Applies wherever the texture is sampled: shader/pipeline
   * sampler2D inputs AND `<texture src>` display (a "nearest" texture
   * upscales with hard pixels on screen - the pixel-art path). `wrap` only
   * matters to shaders sampling outside 0..1; the display draw never tiles.
   *
   * `mipmap` (default false) keeps a mip chain on the id: rebuilt by the
   * runtime after every upload (data textures) and every render (targets,
   * automatically - nothing to schedule), and used by shader sampling when
   * the texture is minified (trilinear for "linear", per-level nearest for
   * "nearest"). Without it minification skips texels and aliases. Only
   * shader sampling minifies through the chain; the `<texture>` display
   * draw samples the full-size level. Regeneration is one GPU pass per
   * upload or render, so a per-frame texture pays it per frame.
   *
   * `anisotropy` (default 1 = off) is the anisotropic filtering level, Three's
   * `texture.anisotropy`: the most taps a shader sample may take along the
   * axis a surface is foreshortened on, so a tiled ground plane seen at a
   * grazing angle stays sharp to the horizon instead of smearing into the
   * mip level its long axis picks. Any number >= 1; rounded down to a power
   * of two, capped at 16 and then at the device's `limits.maxAnisotropy`
   * (1 on a device without the extension - the texture then samples as
   * today, no error). Only meaningful with `mipmap: true` (it filters
   * through the chain), ignored by the `<texture>` display draw like the
   * chain itself. Below 1 or non-finite throws.
   *
   * `baseLevel` (default 0) is the first mip level the texture samples
   * (Unity's mipmap limit): 1 skips the full-size level and samples from
   * the half-size one down, a quarter of the texel bandwidth and memory
   * traffic for every tap - the texture quality knob a low tier turns.
   * Needs `mipmap: true` and a level the chain has (an integer below the
   * level count), else throws; a render target's output is its level 0, so
   * targets refuse it. Every sampling axis but `mipmap` changes later with
   * {@link setTextureSampling}.
   */
  export type SamplerOptions = { filter?: FilterMode; wrap?: WrapMode; mipmap?: boolean; anisotropy?: number; baseLevel?: number }
  /**
   * A change to a texture's declared sampling ({@link setTextureSampling}):
   * each field given replaces the current value, absent keeps it, in the
   * {@link SamplerOptions} vocabulary. `mipmap` is not here: the chain is
   * storage, fixed at creation.
   */
  export type SamplerUpdate = { filter?: FilterMode; wrap?: WrapMode; anisotropy?: number; baseLevel?: number }
  /**
   * One `textures` binding value: a texture id, sampled with the texture's
   * own declared state, or `{ id, filter?, wrap? }` to sample that id with a
   * different filter and/or wrap in this binding only (blur a "nearest"
   * atlas linearly; tile a clamped target in one consumer). The override is
   * a per-pass deviation: the texture's own state stays what `<texture>`
   * paints and what every binding without an override uses. `mipmap` is
   * not overridable - the chain either exists on the id or it does not.
   */
  export type TextureBinding = TextureId | { id: TextureId; filter?: FilterMode; wrap?: WrapMode }
  /**
   * Sampler inputs by uniform name; see {@link TextureBinding}. The uniform's
   * declared type picks what may bind: a `sampler2D` takes any 2D texture,
   * a `samplerCube` a cube map ({@link createCubeTexture}), a `sampler3D`
   * a 3D texture ({@link createTexture3D}), a `sampler2DArray` an array
   * texture ({@link createArrayTexture}), a `sampler2DShadow` a draw
   * target's depth texture, and the `usampler*` of each shape an
   * integer-format texture ("rgba32ui", "rgba8ui", "rg8ui", "r8ui") of
   * that shape; a mismatch throws. An
   * `undefined` (or `null`) binding is skipped, like a param; an id must be
   * a non-negative integer (a negative or fractional value throws).
   */
  export type TextureBindings = Record<string, TextureBinding>
  /**
   * A free-form debug name every create accepts (WebGPU's label): surfaced by
   * the dev server's GPU inventory (get_gpu_resources) and in engine log
   * messages, so a chain of targets reads as "bloom-h samples particle-verts"
   * instead of anonymous ids. Not unique, never interpreted; set at create,
   * kept across id-stable resizes ({@link resizeTexture},
   * {@link setTargetSize}).
   */
  export type LabelOption = { label?: string }
  /**
   * The one preamble rule, on every compile entry: the call states whether
   * the runtime's header is prepended, and the source is never sniffed.
   * `header: true` prepends the entry's header, and a source whose first
   * directive (after blank and comment lines, the GLSL rule) is `#version`
   * throws "this source has its own #version line: pass header: false".
   * `header: false` compiles the source as written, and a source whose
   * first directive is not `#version` throws "a complete source starts
   * with #version 300 es, or pass header: true". The default differs by
   * who owns the vertex stage: true on {@link compileFragmentProgram},
   * {@link createShaderTexture} and {@link createPipelineTexture} (one flag
   * for both stages), false on {@link compileShader}. See
   * {@link createShaderTexture} for the header text.
   */
  export type HeaderOption = { header?: boolean }
  /**
   * Pixel format of an uploaded texture, declared at creation and fixed for
   * the id's lifetime (like the sampler state). "rgba8" (default) is 4 bytes
   * per pixel. "r8" is the single-channel format - 1 byte per pixel - for
   * palette-indexed or grayscale content: upload raw indices and look the
   * color up in the shader, so palette effects are a palette-texture write
   * instead of touching every pixel. Any width works (no 4-byte row padding;
   * the engine uploads r8 at unpack alignment 1). A shader samples an r8
   * texture as `(v, 0, 0, 1)` - read `.r`; displaying one via `<texture src>`
   * shows that same red-channel reading. Shader/pipeline targets and
   * readbacks stay RGBA8.
   *
   * "r32f" and "rgba32f" are the float data-texture formats, for float
   * payloads a shader fetches - per-sector heights read in a vertex stage,
   * bone matrices at scale, lookup tables wider than 8 bits - without
   * fixed-point encoding into RGBA8 channels. One f32 per channel: data is a
   * Float32Array of width*height (r32f, sampled as `(v, 0, 0, 1)`) or
   * width*height*4 (rgba32f, a vec4 per texel). Upload-and-sample only, and
   * nearest-only - `filter` defaults to "nearest" and "linear", `mipmap` and
   * `anisotropy` throw (float linear filtering is not in core GLES 3.0;
   * fetch exact texels with `texelFetch`). No readback or copy path
   * (readTexture and copyTexture throw: float is not color-renderable in
   * core), and displaying one via `<texture src>` is out of contract - these
   * are shader data, not image content.
   *
   * "rgba16f" is the HDR image format (environment maps, panoramas): the same
   * Float32Array payload (width*height*4), packed to half float on upload,
   * and filterable like a byte format (RGBA16F is texture-filterable in core
   * GLES 3.0), so `filter` defaults to "linear" and `anisotropy` applies.
   * `mipmap: true` needs half float to be color-renderable on the device
   * (`limits.halfFloatRenderable`; an extension almost every device has) and
   * throws where it is not. Sample-only like the 32-bit formats (no
   * readback, copy or display); also a draw target format where half float
   * is renderable ({@link createDrawTarget}, {@link createCubeDrawTarget}:
   * HDR views, probes and bakes).
   *
   * "rgba8-srgb" is "rgba8" whose bytes are sRGB-encoded: a shader sampling
   * it reads linear light (the decode is done in hardware, before filtering,
   * so `filter`, `mipmap` and `anisotropy` are all correct); alpha is not
   * decoded. The color-map format of linear-space lighting - base color and
   * emissive maps - while data maps (normal, roughness, metallic) stay
   * "rgba8". Sample-only: readTexture and copyTexture throw (a readback
   * would decode rather than return the stored bytes) and displaying one
   * via `<texture src>` is out of contract; also a draw target format (the
   * target encodes what a pass writes).
   *
   * "rgba32ui" is the integer data-texture format: four u32 per texel
   * (a Uint32Array of width*height*4), fetched through a `usampler2D` as a
   * uvec4 and unpacked in the shader (`uintBitsToFloat`, `unpackHalf2x16`,
   * `unpackUnorm4x8`) - bit-exact packed records where a float texel would
   * canonicalize the bits (a splat cloud's records and SH bands, any
   * packed table). Nearest-only and sample-only exactly like "rgba32f"
   * (integer textures never filter), and a float sampler over it (or a
   * `usampler2D` over a non-integer format) throws at bind.
   *
   * "r8ui", "rg8ui" and "rgba8ui" are the 8-bit integer formats: one, two
   * or four bytes per texel (a Uint8Array of width*height*1/2/4, the row
   * alignment of "r8"/"rgba8"), fetched through a `usampler2D` as a
   * uint/uvec2/uvec4 holding the bytes as plain integers - an index per
   * texel into a palette or codebook, a label, a small id - where an
   * "rgba8" would hand the shader a unorm to scale back. The same integer
   * rules as "rgba32ui": nearest-only, sample-only, `usampler*` only.
   *
   * "etc2-rgba8", "etc2-rgba8-srgb", "bc7-rgba8" and "bc7-rgba8-srgb" are
   * the block-compressed formats: 4x4 texel blocks of 16 bytes (1 byte per
   * texel, a quarter of rgba8) that the sampler decodes for free, so a
   * texture-heavy scene holds a quarter of the GPU memory. The payload is
   * the raw blocks as a Uint8Array: ceil(width/4) * ceil(height/4) * 16
   * bytes per level, and with `mipmap: true` the FULL chain concatenated
   * level-major down to 1x1 (a compressed chain is uploaded, never
   * generated - the runtime cannot build mips on compressed storage). The
   * "-srgb" twins decode to linear light on sample exactly like
   * "rgba8-srgb". Filterable like the byte formats (linear, mipmap,
   * anisotropy all apply), and create-once and sample-only: createMutableTexture,
   * uploadTexture, resizeTexture, readTexture, copyTexture and cube maps
   * throw for them, and `<texture src>` display is out of contract.
   * Availability differs by device, which is the point of the two codecs:
   * the "etc2-*" formats are GLES 3.0 core and every device takes them
   * (a desktop driver without the hardware format expands them to RGBA8,
   * losing the memory cut but not correctness), so ETC2 is the only
   * compressed format that is portable to SHIP raw; the "bc7-*" formats
   * exist where `limits.bc7Textures` is true (every desktop: ANGLE over
   * D3D11 and Metal, Mesa) and throw elsewhere, so BC7 is a load-time
   * target - what `transcodeTexture` in flux:image picks on a desktop from
   * one shipped KTX2 payload - not a format an app ships raw.
   */
  export type TextureFormat =
    | "rgba8"
    | "rgba8-srgb"
    | "r8"
    | "r32f"
    | "rgba32f"
    | "rgba16f"
    | "rgba32ui"
    | "r8ui"
    | "rg8ui"
    | "rgba8ui"
    | "etc2-rgba8"
    | "etc2-rgba8-srgb"
    | "bc7-rgba8"
    | "bc7-rgba8-srgb"
  export type TextureFormatOption = { format?: TextureFormat }
  /**
   * Frames whose GPU work has completed, as a count: every frame numbered
   * below it (the `frame` an onFrame callback receives) has retired. A
   * frame in flight still samples the textures and reads the buffers it
   * was drawn with, and writing one of those (an upload, a render into a
   * target, a resize) before the frame retires makes a tiled driver drain
   * its queue first - tens of milliseconds on a phone GPU. So a resource
   * is free to write once every frame submitted before its release has
   * retired: `retiredFrames() >= submittedFrames()` as of the release;
   * the resource pool in @solidrt/core/gpu applies the rule to what it
   * hands out. Advances as the runtime's present fences signal (headless,
   * after each frame's own bounded wait); a frame the GPU is still on
   * advances nothing.
   */
  export function retiredFrames(): number
  /**
   * Frames handed to the GPU so far, as a count: one past the highest
   * frame number submitted (a frame the demand gate skipped submits
   * nothing). Equal to `retiredFrames()` when the GPU is done with
   * everything; the difference is the frames in flight.
   */
  export function submittedFrames(): number
  /**
   * This device's hard ceilings, queried once at startup: process constants.
   * Every create and bind validates against them at the call site, so an
   * oversize target throws naming the limit instead of failing later as a
   * driver error, and a binding list past the unit cap throws instead of
   * silently sampling garbage. Values at or below these are safe on this
   * device; the GLES 3.0 floors (2048 / 16 / 16) are the portable baseline
   * every device guarantees.
   */
  export let limits: {
    /** Largest width/height of any texture or render target, in pixels (>= 2048). */
    maxTextureSize: number
    /** Largest face edge of a cube map, in pixels (>= 2048); its own GL ceiling. */
    maxCubeMapSize: number
    /**
     * Largest width, height AND depth of a 3D texture, in texels: its own
     * ceiling, and a low one - GLES 3.0 guarantees only 256 (against 2048
     * for 2D), because a volume's cost is cubic. Size volumes within it;
     * a create over it throws naming the limit.
     */
    max3DTextureSize: number
    /**
     * Most layers of an array texture (>= 256); a layer's width and
     * height are bounded by `maxTextureSize`.
     */
    maxArrayTextureLayers: number
    /**
     * Sampler inputs one pass may bind (>= 16): a target's `textures`
     * entries; on a window shader the runtime-filled `uSource` (and
     * `uPrevious` when declared) count toward it too.
     */
    maxTextureUnits: number
    /** Vertex attributes one pipeline may declare (>= 16). */
    maxVertexAttribs: number
    /**
     * Highest `anisotropy` level the device samples at (a power of two, 1
     * when the device has no anisotropic filtering). A report, not a
     * ceiling: a higher requested level is clamped to it silently, so
     * `anisotropy: limits.maxAnisotropy` is the "as sharp as this device
     * goes" spelling.
     */
    maxAnisotropy: number
    /**
     * vec4 uniform slots a vertex stage may declare (>= 256): a mat4 costs
     * 4, a `mat4 u[N]` array 4N. What bounds a bone-palette array - a
     * dynamically indexed array keeps every declared element active, so
     * the declaration itself must fit or the program fails to link.
     */
    maxVertexUniformVectors: number
    /**
     * Whether half float is color-renderable on this device (the
     * EXT_color_buffer_half_float extension, which almost every device
     * has): what a generated mip chain needs, so `mipmap: true` on an
     * "rgba16f" texture throws where this is false.
     */
    halfFloatRenderable: boolean
    /**
     * Whether the "bc7-rgba8" and "bc7-rgba8-srgb" formats upload on this
     * device (the EXT_texture_compression_bptc extension: every desktop,
     * no mobile GPU). The "etc2-*" formats are GLES 3.0 core and need no
     * flag. A loader with one shipped payload picks BC7 where this is
     * true and ETC2 otherwise; `transcodeTexture` in flux:image applies
     * that rule when given no target.
     */
    bc7Textures: boolean
    /**
     * Whether the driver compiles and links in parallel
     * (GL_KHR_parallel_shader_compile, which ANGLE and Mesa expose): an
     * async twin's compile then runs off the render thread and no frame
     * waits on it. Where false, an async compile still frees the app's
     * thread, but the render thread compiles at the command and a frame
     * can drop. A fact to check before promising a live shader edit drops
     * no frame.
     */
    parallelShaderCompile: boolean
  }
  /**
   * Create an immutable texture from a pixel buffer holding exactly one
   * frame at the declared format's size. The view type must match the
   * format: byte formats ("rgba8", "rgba8-srgb", "r8") take a Uint8Array,
   * float formats ("r32f", "rgba32f", "rgba16f") a Float32Array. A
   * compressed format ("etc2-*", "bc7-*") takes its raw blocks as a
   * Uint8Array, the full mip chain when `mipmap: true` (see
   * {@link TextureFormat}); the byte count in the error names what is
   * expected. Returns the texture id.
   */
  export function createTexture(data: Uint8Array | Float32Array | Uint32Array, width: number, height: number, opts?: SamplerOptions & TextureFormatOption & LabelOption): TextureId
  /**
   * Create a cube map from six square faces in GL order (+X, -X, +Y, -Y,
   * +Z, -Z), each exactly one `size` x `size` frame at the declared format
   * (view type per format as in {@link createTexture}) - or from an explicit
   * mip chain: an array of such six-face arrays, level 0 first, sizes
   * halving down to the 1x1 level (the FULL chain; a shorter one throws),
   * uploaded as given instead of generated, so it carries prefiltered
   * levels and needs no color-renderable format (an "rgba16f" chain works
   * on every device). Explicit levels imply `mipmap: true` (`mipmap: false`
   * with them throws). Returns an ordinary texture id that only a `uniform
   * samplerCube` binding consumes - sampled by direction (`texture(uEnv,
   * dir)`, `textureLod` for a level when the chain exists). Sampler-only
   * and create-once: `<texture src>` cannot display it, and uploadTexture,
   * resizeTexture, readTexture and copyTexture throw for it. `wrap` is
   * accepted and has no effect (cube filtering is seamless). A cube map on a
   * `sampler2D`, or a 2D texture on a `samplerCube`, throws at the bind.
   * GL's convention holds: each face is what a lookup in that direction
   * returns (the cube seen from outside), so a face set authored as seen
   * from inside (Three's) is mirrored per image before upload.
   */
  export function createCubeTexture(faces: (Uint8Array | Float32Array | Uint32Array)[] | (Uint8Array | Float32Array | Uint32Array)[][], size: number, opts?: SamplerOptions & TextureFormatOption & LabelOption): TextureId
  /**
   * Create a 3D texture: `depth` slices of `width` x `height` texels at
   * the declared format, `data` holding exactly the whole volume
   * slice-major - texel (x, y, z) at index `(z * height + y) * width + x`,
   * rows top-down like a 2D upload, slice 0 first - in the view type the
   * format takes (see {@link createTexture}; uncompressed formats only).
   * Returns an ordinary texture id that only a `uniform sampler3D` (or
   * `usampler3D` for an integer format) consumes, sampled by position:
   * `texture(uVolume, p)` with `p` in 0..1 on all three axes, filtered
   * across all three (hardware trilinear with `filter: "linear"`) - the
   * storage of a brick pool, a 3D LUT or a density field. Texel i's centre
   * is at `(i + 0.5) / size` on each axis: a LUT lookup maps its input to
   * `(v * (size - 1) + 0.5) / size`. `wrap` applies on all three axes;
   * `mipmap: true` generates a chain that halves depth with width and
   * height (the generated-chain rule on the format holds, see
   * `halfFloatRenderable`). Mutable: {@link uploadTexture} rewrites the
   * whole volume (`data` of the same size) or one box of it. Sampler-only:
   * `<texture src>` cannot display it, and readTexture, copyTexture and
   * resizeTexture throw. Every axis is bounded by `limits.max3DTextureSize`
   * (a 256-texel floor); a 256^3 "rgba8" volume is 64 MB plus a seventh
   * for its chain, so size volumes deliberately.
   */
  export function createTexture3D(data: Uint8Array | Float32Array | Uint32Array, width: number, height: number, depth: number, opts?: SamplerOptions & TextureFormatOption & LabelOption): TextureId
  /**
   * Create an array texture: `layers` same-size layers of `width` x
   * `height` texels at the declared format, `data` holding exactly every
   * layer back to back (layer 0 first; each layer laid out like a 2D
   * upload) in the view type the format takes (uncompressed formats only).
   * Returns an ordinary texture id that only a `uniform sampler2DArray`
   * (or `usampler2DArray` for an integer format) consumes, sampled by layer:
   * `texture(uLayers, vec3(uv, layer))`, where `layer` is an UNNORMALIZED
   * index (0, 1, 2, ... - rounded to the nearest layer and clamped, never
   * divided by the count), and filtering, `wrap` and the mip chain apply
   * within a layer only (no bleeding between layers, unlike an atlas; no
   * blending across layers, unlike a 3D texture). Terrain splat sets, decal
   * and sprite sheets of equal size: many maps behind one sampler and one
   * draw. Mutable: {@link uploadTexture} rewrites the whole array or one box
   * of it (`z` the layer, `depth` the layer count written). Sampler-only
   * like a 3D texture. A layer is bounded by `limits.maxTextureSize`, the
   * layer count by `limits.maxArrayTextureLayers` (a 256-layer floor).
   */
  export function createArrayTexture(data: Uint8Array | Float32Array | Uint32Array, width: number, height: number, layers: number, opts?: SamplerOptions & TextureFormatOption & LabelOption): TextureId
  /**
   * Create a texture intended to be updated later via {@link uploadTexture}. The
   * seed buffer must hold at least one frame at the declared format's size
   * and may hold more (uploadTexture selects a frame by offset); like
   * {@link createTexture}, the view type must match the format (Uint8Array
   * for byte formats, Float32Array for float formats). A `null` seed
   * allocates the storage alone, its contents unspecified until written:
   * for a texture its owner fills through uploadTexture before anything
   * samples it - a large data block uploaded in row bands straight from
   * its source view, a stream whose producer writes the first frame.
   */
  export function createMutableTexture(data: Uint8Array | Float32Array | Uint32Array | null, width: number, height: number, opts?: SamplerOptions & TextureFormatOption & LabelOption): TextureId
  /** A rect of a 2D texture, in texels from its top-left: the third argument of {@link uploadTexture}. */
  export type TextureRect = { x: number, y: number, width: number, height: number }
  /**
   * A box of a 3D or array texture, in texels from its top-left-front
   * corner (`z` the first slice of a 3D texture or the first layer of an
   * array, `depth` how many): the third argument of {@link uploadTexture}
   * for a volume. WebGPU's writeTexture origin and size.
   */
  export type TextureBox = { x: number, y: number, z: number, width: number, height: number, depth: number }
  /**
   * Replace a mutable texture's pixels; the frame size and required view
   * type (Uint8Array for byte formats, Float32Array for float formats)
   * follow the format the id was created with, and a 3D or array texture's
   * frame is its whole volume. `data` may hold several frames; a numeric
   * `at` (default 0) selects which frame to upload. A rect `at` uploads
   * `data` as exactly that rect of a 2D texture instead - `data` then
   * holds `width * height` pixels - and the rect must lie inside the
   * texture (GL's texSubImage2D with an offset): how a runtime atlas writes
   * one cell without re-sending the sheet. A box `at` is the same for a 3D
   * or array texture ({@link TextureBox}; `data` holds `width * height *
   * depth` texels, slice-major): one brick of a pool, one layer of an
   * array. A rect on a volume id, or a box on a 2D id, throws naming the
   * form the id takes. A mip chain regenerates after every form.
   */
  export function uploadTexture(id: TextureId, data: Uint8Array | Float32Array | Uint32Array, at?: number | TextureRect | TextureBox): void
  /**
   * Replace a texture's storage with a new size at the same id (an id-stable
   * resize): `<texture src>` references and shader sampler bindings keep
   * working, and shaders sampling the texture re-render. `data` seeds the new
   * contents and, like {@link createMutableTexture}, must hold at least one
   * frame at the id's format (which survives the resize, like the sampler
   * state). Render target ids are rejected - resize those with
   * {@link setTargetSize}.
   */
  export function resizeTexture(id: TextureId, data: Uint8Array | Float32Array | Uint32Array, width: number, height: number): void
  /**
   * Destroy a texture (immutable, mutable, or shader). Frame-safe: the id is
   * reclaimed by the runtime once the render tree no longer references it, so
   * destroying the old id in the same update that repoints `<texture src>` at
   * its replacement never paints a blank frame, whatever order the two land
   * in. A destroyed id that stays mounted keeps drawing (and stays allocated)
   * until it is unmounted or repointed.
   */
  export function destroyTexture(id: TextureId): void
  /**
   * Compile a GLSL ES fragment shader into an offscreen texture of the given
   * size. `params` sets initial uniforms by name (see {@link ShaderParams}
   * for the value shapes and the validation contract - a typo'd name throws
   * here, at the create). It is its own argument, not an option, because it
   * is the initial value of a live channel - the same values the `<texture
   * params>` prop and {@link setTargetParams} drive later; pass `null` (or
   * omit it) for a shader with none. `opts.textures` binds sampler2D
   * uniforms to texture ids - any texture id, including another
   * shader/pipeline target's output, under a name that must be an active
   * `sampler2D` uniform. Bound targets are live dependencies: when a source
   * re-renders (its params, geometry, or data change), every target sampling
   * it re-renders too, transitively through chains, before the next frame or
   * readback - no per-frame uniform write is needed to keep a chain current.
   * Returns the resulting texture id. The fused convenience, defined as the
   * raw spelling `createShaderTarget(createRenderPipeline(
   * compileFragmentProgram(src, { header })), w, h, params, opts)` in one
   * engine call: the program and pipeline are owned by the target and die
   * with it (the inventory reports no `programId` for the target). A
   * stateful or shared fullscreen pass (`render: "manual"`, `loadOp`,
   * `clearColor`, one compile across targets) is that spelling written out:
   * {@link compileFragmentProgram} + {@link createRenderPipeline} +
   * {@link createShaderTarget}.
   *
   * `header` (default true here) prepends the fragment contract header
   * (`#version 300 es`, precision, `in vec2 vUV`, `out vec4 fragColor`,
   * `uniform vec2 iResolution`). It declares exactly what the runtime
   * provides - an app-driven uniform (a time value, say) is the source's
   * own declaration, driven through params like any other. A source whose
   * first directive is `#version` throws: pass `header: false`, and the
   * source compiles as written, so a shader with its own uniform names (a
   * port from elsewhere) needs no rewriting and no drop to the raw layer.
   * The runtime's vertex stage still supplies `vUV` to a complete source;
   * declare `in vec2 vUV;` yourself to read it. A complete source may also
   * declare `iResolution` as vec3 (a common convention in ported shaders);
   * it is then filled as `(w, h, 1.0)`. `header: false` on a source without
   * `#version` throws too. The source is never sniffed: the call states it
   * (see {@link HeaderOption}). {@link compileShader} defaults to false and
   * its header has no `vUV` (the vertex stage is yours);
   * {@link createPipelineTexture} defaults to true, one flag for both
   * stages. One naming trap: GLSL ES reserves `packed` as a keyword, so
   * `vec4 packed = texture(...)` fails with a syntax error that does not
   * name the identifier - pick another name.
   */
  export function createShaderTexture(
    fragmentSrc: string,
    width: number,
    height: number,
    params?: ShaderParams | null,
    opts?: { textures?: TextureBindings } & HeaderOption & SamplerOptions & LabelOption,
  ): TextureId
  /**
   * The async twin of {@link createShaderTexture}: the same arguments, and
   * what the call can check (the header rule, the size and sampling
   * against the limits, a depth binding's filter) throws at the call. The
   * compile runs as a job; the promise resolves the texture id at the
   * start of a later frame, or rejects with the sync form's error: the
   * compile log, a param the shader does not declare, a sampler binding it
   * does not take. The bound textures are held from the call on, so one
   * destroyed during the compile still feeds the new target.
   */
  export function createShaderTextureAsync(
    fragmentSrc: string,
    width: number,
    height: number,
    params?: ShaderParams | null,
    opts?: { textures?: TextureBindings } & HeaderOption & SamplerOptions & LabelOption,
  ): Promise<TextureId>
  /**
   * Compile a single shader stage from raw GLSL ES: the primitive under
   * {@link linkProgram}, GL's own model (a "shader" is one stage; linking
   * stages yields a program). By default (`header: false`) the source is
   * complete - it declares its own `#version 300 es`, precision, varyings
   * and uniforms; nothing is injected, and a source without `#version`
   * throws. With `header: true` the standard header is prepended explicitly:
   * `#version 300 es`, `precision highp float;`, `uniform vec2 iResolution;`,
   * plus `out vec4 fragColor;` for a fragment stage (the same text
   * {@link createPipelineTexture} prepends), and a source with its own
   * `#version` line throws (see {@link HeaderOption}). The header declares those names rather than only
   * filling them, so a source compiled with `header: true` must not declare
   * them again: `uniform vec3 iResolution;` carried over from a ported shader
   * is the usual mistake and fails as a redefinition (under the header
   * iResolution is vec2; only a complete source may declare it vec3 and get
   * `(w, h, 1.0)`). Everything else - samplers, app-driven uniforms,
   * varyings (no `vUV` here) - is the source's own declaration.
   * Returns a shader (stage) id in its own id space;
   * compile errors throw here, synchronously, at a call site the app chose.
   * Free with {@link destroyShader}.
   *
   * A vertex stage writes into a y-down clip space: `gl_Position` y = -1 is
   * the top row of the target and +1 the bottom, so camera-up geometry must
   * negate y (or fold the flip into its projection) to display up.
   */
  export function compileShader(stage: "vertex" | "fragment", source: string, opts?: HeaderOption): ShaderStageId
  /**
   * The async twin of {@link compileShader}: the stage and header checks
   * throw at the call; the compile runs as a job and the promise resolves
   * the stage id at the start of a later frame, or rejects with the sync
   * form's compile error (see "Async twins" at the top of this module).
   */
  export function compileShaderAsync(stage: "vertex" | "fragment", source: string, opts?: HeaderOption): Promise<ShaderStageId>
  /**
   * Link a compiled vertex and fragment stage into a program, returning a
   * program id (its own id space, like buffers - not a texture id). Link
   * errors throw here. The stages remain usable for further links (mix one
   * vertex stage with many fragment stages and vice versa), and may be
   * destroyed right after: a linked program keeps its own compiled copies.
   * Creating targets from the returned handle compiles nothing. Free with
   * {@link destroyProgram}.
   */
  export function linkProgram(vertexShader: ShaderStageId, fragmentShader: ShaderStageId, opts?: LabelOption): ProgramId
  /**
   * The async twin of {@link linkProgram}: an unknown stage or a stage of
   * the wrong kind throws at the call; the link resolves the program id at
   * the start of a later frame, or rejects with the sync form's link error.
   */
  export function linkProgramAsync(vertexShader: ShaderStageId, fragmentShader: ShaderStageId, opts?: LabelOption): Promise<ProgramId>
  /**
   * Compile a fragment body under the fragment contract and link it with the
   * runtime's covering-triangle vertex stage, returning an ordinary
   * {@link ProgramId}: {@link createRenderPipeline} (attributeless, no
   * `buffers`), `<window shader>` and `<view shader>` all take it, the
   * inventory lists it, {@link destroyProgram} frees it. Compile and link
   * errors throw here. `vUV` is 0..1 with a top-left origin over the output
   * at every use, the window included (the runtime's vertex stage reads an
   * internal orientation uniform only the window pass sets). The same body
   * runs unchanged in {@link createShaderTexture} and
   * {@link createPaintShader}: one fragment contract, three uses. `header`
   * defaults to true: the fragment contract header is prepended (see
   * {@link createShaderTexture} for its text and {@link HeaderOption} for
   * the rule).
   *
   * A shared fullscreen pass is this plus one pipeline: compile once, then
   * `createShaderTarget(createRenderPipeline(program), w, h, params, opts)`
   * per target, with no `vertexCount` (an attributeless draw defaults to
   * the covering triangle).
   */
  export function compileFragmentProgram(fragmentSrc: string, opts?: HeaderOption & LabelOption): ProgramId
  /**
   * The async twin of {@link compileFragmentProgram}: the header check
   * throws at the call; the compile and link resolve the program id at the
   * start of a later frame, or reject with the sync form's error. The
   * program a live-coded `<window shader>` or `<view shader>` swaps to.
   */
  export function compileFragmentProgramAsync(fragmentSrc: string, opts?: HeaderOption & LabelOption): Promise<ProgramId>
  /**
   * Destroy a compiled stage by id. Programs linked from it are unaffected.
   */
  export function destroyShader(id: ShaderStageId): void
  /**
   * Pair a linked program with draw state, returning a render pipeline id
   * (its own id space, like programs and buffers - not a texture id): the
   * pipeline state object of every modern GPU API. The pipeline owns HOW its
   * targets draw - `buffers` (the layouts of the buffers its vertex stage
   * reads, see {@link VertexBufferLayout}; omit for attributeless rendering
   * via gl_VertexID), `topology`, `blend`, `cull`, `depth`, `depthWrite`
   * (`false` requires `depth: true`) - while each target brings its own
   * size, buffers, uniforms, and clear. Every attribute name across the
   * layouts is one `in` of the vertex stage, so a name twice throws, and
   * every `in` the program reads must appear in some layout with a format
   * of its component count. Creating a pipeline compiles nothing, and many
   * pipelines may share one program. The vocabulary is validated here, so a
   * bad word throws at this call site. Free with
   * {@link destroyRenderPipeline}; the program is yours and outlives it.
   */
  export function createRenderPipeline(program: ProgramId, opts?: RenderPipelineOptions & LabelOption): RenderPipelineId
  /**
   * Destroy a render pipeline by id. Targets created from it are unaffected:
   * each holds the pipeline until it is itself destroyed, so either
   * destruction order is safe. The id stops being usable for new targets
   * immediately.
   */
  export function destroyRenderPipeline(id: RenderPipelineId): void
  /**
   * Create a render target over a {@link createRenderPipeline} pipeline and
   * render it once: the target half of {@link createPipelineTexture}. Returns
   * a texture id exactly like the fused creates do (drive uniforms
   * via the `params` prop or {@link setTargetParams}, resize with
   * {@link setTargetSize}, destroy with {@link destroyTexture}). Many targets
   * may share one pipeline, and creating a target compiles nothing.
   * `buffers` supplies the concrete buffers the pipeline's layouts
   * describe, one id per layout in declaration order (required exactly for
   * the declared layouts); the {@link DrawRange} keys pick what is drawn
   * from them - `vertexCount` defaults to the rest of the tightest
   * vertex-step buffer from `firstVertex` on, `instanceCount` to one
   * instance per record of the tightest instance-step buffer (1 without
   * one) - and a fetch past any buffer's end throws here. With no
   * vertex-step buffer (an attributeless pipeline) `vertexCount` defaults
   * to 3, the covering triangle, so a fullscreen pass over a
   * {@link compileFragmentProgram} program needs no range; the inventory's
   * `drawCount` shows it. Draw-state keys (`topology`, `blend`,
   * `depth`, `depthWrite`) belong to the pipeline and throw here, and so
   * does a layout object where a buffer id belongs. `params` and `textures` are validated against
   * the pipeline's program (see {@link ShaderParams}).
   *
   * `render: "manual"` opts the target out of runtime-driven rendering (see
   * the render contract above): it starts cleared to `clearColor` and its
   * pass runs only when {@link renderTarget} is called.
   *
   * `loadOp` chooses what each render finds in the target: `"clear"` (the
   * default) clears to `clearColor` first, `"load"` keeps the previous
   * contents and draws over them - single-target accumulation (with the
   * pipeline's `blend: "add"`, an additive trail; without blending, draws
   * simply land over old pixels). `"load"` requires `render: "manual"` and
   * throws otherwise: on a runtime-rendered target the output would depend
   * on how often the runtime happened to render. Depth (when the pipeline
   * has it) is per-render scratch and always clears; creation, resize, and
   * nothing else reset the color to `clearColor`. State that needs a
   * read-modify-write of its own pixels (decay, blur, simulation) still
   * ping-pongs across two manual targets - a pass can never sample the
   * texture it writes.
   *
   * `samples` (1, 2, 4 or 8; default 1) multisamples the target's storage:
   * edges of filled geometry get coverage-weighted AA instead of binary
   * jaggies. Storage only - the texture id still names a single-sample
   * image, so display, sampling, `readTexture` and `copyTexture` are
   * unaffected. The count is clamped to the device maximum and a
   * configuration the driver refuses falls back to single-sample with a
   * warning (read the effective value off the resource inventory). Cannot
   * combine with `loadOp: "load"` (throws): multisampled storage cannot
   * load the previous contents. Tiled mobile GPUs resolve in-tile
   * (EXT_multisampled_render_to_texture); everywhere else a resolve blit
   * follows each pass.
   */
  export function createShaderTarget(
    pipeline: RenderPipelineId,
    width: number,
    height: number,
    params?: ShaderParams | null,
    opts?: ShaderTargetOptions & LabelOption,
  ): TextureId
  /**
   * Destroy a linked program by id. Pipelines created from it are unaffected:
   * each holds the program until it is itself destroyed, so either
   * destruction order is safe. The id stops being usable for new pipelines
   * immediately.
   */
  export function destroyProgram(id: ProgramId): void
  /**
   * The vertex attributes a linked program actually reads, as the compiler
   * left them: an `in` the vertex stage never uses is not listed, and a
   * type no layout can feed (a matrix) is rejected at linkProgram. The
   * format is the 32-bit form of the family the shader declares
   * (`float32`..`float32x4` for `float`/`vec*`, `uint32`.. for `uint`/
   * `uvec*`, `sint32`.. for `int`/`ivec*`); a layout feeds it with any
   * format of the same kind and component count. This is the list a
   * pipeline over the program must cover across its buffer layouts.
   * Answered locally, no GPU round trip.
   */
  export function programAttributes(program: ProgramId): VertexAttribute[]
  /**
   * Link a paint shader: a fragment program that a `<shader>` element draws
   * as a quad straight into the frame, under the frame's transform and
   * clips, with no offscreen texture. Returns a paint shader id (its own id
   * space, not a texture id): the `<shader src>` value. Link errors throw
   * here, synchronously. Free with {@link destroyPaintShader}.
   *
   * The fragment contract is {@link createShaderTexture}'s, so a source
   * written for a shader texture works unchanged: `vUV` is 0..1 over the
   * element's box with a top-left origin, `iResolution` (vec2) is the box
   * in device pixels, and `fragColor` is premultiplied, composited
   * source-over. Params and sampler inputs go by name, through the
   * element's `params` and `textures` props (see {@link ShaderParams} and
   * {@link TextureBindings}); an input is a `sampler2D` over a 2D color
   * texture. The source has no `#version` line: the runtime supplies the
   * header (`#version 300 es`, precision, `vUV`, `iResolution`,
   * `fragColor`), and a source with its own `#version` line throws. Take
   * the position from `vUV` (or `vUV * iResolution`), never from
   * `gl_FragCoord`: offscreen that is the texel, in the frame it is the
   * window pixel.
   *
   * Which programs it is for: a generator, whose output depends on
   * position, time, uniforms and the textures it samples, and only fills
   * the one box. A program whose output something else samples, that
   * samples its own output (`uSource`, `uPrevious`, a feedback pass), a
   * multi-pass chain, a mesh pipeline or a target rendered once and drawn
   * many times stays a shader texture ({@link createShaderTexture} and
   * `<texture>`). A paint shader saves the render pass and the texture a
   * shader texture costs per panel, and draws at the box's own resolution
   * with no resampling.
   *
   * The resource inventory (`/gpu`) lists each paint shader under
   * `paintShaders` as `{ id, label? }`.
   */
  export function createPaintShader(fragmentSrc: string, opts?: LabelOption): PaintShaderId
  /**
   * The async twin of {@link createPaintShader}: a source with a `#version`
   * line throws at the call; the link runs as a job and the promise
   * resolves the paint shader id at the start of a later frame, or rejects
   * with the sync form's error. The shader a live-coded `<shader>` swaps
   * to.
   */
  export function createPaintShaderAsync(fragmentSrc: string, opts?: LabelOption): Promise<PaintShaderId>
  /**
   * Destroy a paint shader by id. A `<shader>` naming it draws nothing
   * from its next recording on; a recording made before (a repaint
   * boundary's retained picture) keeps drawing it, and the GL program is
   * deleted once the last such recording is gone. The id stops being
   * usable for `<shader>` params and textures writes immediately.
   */
  export function destroyPaintShader(id: PaintShaderId): void
  export type Topology = "points" | "lines" | "line-strip" | "triangles" | "triangle-strip"
  /**
   * Blending for a pipeline's own draw. "none" (default) overwrites:
   * overlapping geometry resolves by depth or draw order. "add" accumulates
   * (glBlendFunc(ONE, ONE)): order-independent, so geometry needs no sorting
   * - the additive half of translucency (point splats, glow passes). A
   * depth-tested additive pass usually pairs with `depthWrite: false`; with
   * writes on, unsorted geometry depth-rejects its own later fragments and
   * accumulation becomes draw-order-dependent. That pairing is the app's to
   * state - neither option implies the other. "multiply" scales
   * (glBlendFunc(DST_COLOR, ZERO)): each fragment multiplies what is already
   * in the target, all four channels, so it darkens where "add" brightens -
   * a projected shadow, a dust pass. Order-independent like "add", same
   * `depthWrite: false` pairing. On the premultiplied target a uniform factor
   * across rgb and alpha fades the existing pixels; alpha 1 with rgb below 1
   * darkens color only - so a strength-weighted shadow is
   * `vec4(mix(vec3(1.0), shadowColor, strength), 1.0)`, not alpha =
   * strength (that fades instead). "alpha" composites OVER
   * (glBlendFunc(ONE, ONE_MINUS_SRC_ALPHA)): classic translucency, with the
   * fragment written premultiplied like every target pixel -
   * `vec4(color * a, a)`, never straight rgb with a loose alpha. It is the
   * one order-DEPENDENT mode: the result follows draw-list order, so
   * translucent geometry must land back-to-front - by draw-list ordering
   * (`before`, `setDrawOrder`) or a sorting layer above - and normally after
   * the opaque draws with `depthWrite: false`, so it depth-tests against them
   * without occluding what it only tints. Nothing sorts for you here.
   */
  export type BlendMode = "none" | "add" | "multiply" | "alpha"
  /**
   * Face culling for a pipeline's draws. "none" (default) rasters both faces
   * - the two-sided fallback open surfaces need. "back" discards faces wound
   * away from the camera, halving a closed mesh's fragment work; "front"
   * discards the other set (shadow and inside-out tricks). The winding rule
   * is WebGPU's, fixed: counter-clockwise AS DISPLAYED (screen coordinates,
   * y down) = front. Measured after every flip, so it just works: a mesh
   * exported counter-clockwise-front for a y-up world, drawn through a
   * standard right-handed camera (looking down -z) with the usual y
   * negation for display, culls correctly with "back". If "back" shows you
   * the mesh's inside anyway, the winding reaching the screen is mirrored -
   * either the exporter winds clockwise, or the hand-rolled projection is
   * left-handed (the classic: camera looking toward +z without mirroring
   * x). Fix the rig, flip the exporter, or use "front".
   */
  export type CullMode = "none" | "back" | "front"
  /**
   * The byte format of one vertex attribute: WebGPU's spelling of the
   * (component type, count, normalized) triple. Every format is a multiple
   * of 4 bytes, so offsets and strides are 4-aligned by construction. A
   * format feeds the shader `in` of its kind and component count, WebGPU's
   * rule: the float and normalized formats feed a float `in` (`vec4`; the
   * fetch converts, mapping `unorm`/`snorm` integers onto 0..1 / -1..1),
   * the `uint*` formats an unsigned integer `in` (`uvec4`) and the `sint*`
   * formats a signed one (`ivec4`), each exact at every width. A pipeline
   * whose layout crosses kinds is refused at creation.
   */
  export type VertexFormat =
    | "float32" | "float32x2" | "float32x3" | "float32x4"
    | "float16x2" | "float16x4"
    | "unorm8x4" | "snorm8x4"
    | "unorm16x2" | "unorm16x4" | "snorm16x2" | "snorm16x4"
    | "uint8x4" | "uint16x2" | "uint16x4"
    | "uint32" | "uint32x2" | "uint32x3" | "uint32x4"
    | "sint8x4" | "sint16x2" | "sint16x4"
    | "sint32" | "sint32x2" | "sint32x3" | "sint32x4"
  /**
   * One attribute of a buffer layout: the vertex-stage `in` it feeds (by
   * name), its byte format, and its byte offset within the record
   * (`offset`, default: right after the previous attribute in list order,
   * 0 for the first). Locations are resolved by name against the vertex
   * shader's `in` declarations.
   */
  export type VertexAttribute = { name: string; format: VertexFormat; offset?: number }
  /**
   * The layout of one buffer a pipeline reads, WebGPU's
   * `GPUVertexBufferLayout`: a record of `arrayStride` bytes (default: the
   * attributes' byte sum, so a plain list is tightly interleaved in list
   * order) fetched once per vertex (`stepMode: "vertex"`, the default) or
   * once per INSTANCE (`"instance"`: every vertex of instance N reads
   * record N - real per-instance state, offsets, colors, a packed
   * transform, with no `gl_InstanceID` arithmetic; a mat4 per instance is
   * its four vec4 columns, reassembled in the shader). An explicit
   * `arrayStride` wider than the attributes lets a layout name only some
   * fields of a record - a depth pass reading positions alone out of a
   * full vertex record - and attributes the shader does not read are
   * skipped over the stride. Strides and offsets are multiples of 4, an
   * attribute stays inside its record, a pipeline declares at most 8
   * layouts, and the entry binds exactly one buffer per layout, in the
   * same order. Instance N always reads record N (ES 3.0 has no base
   * instance), so several independently culled groups cannot share one
   * instance buffer as sub-ranges: give each group its own buffer and
   * entry, and cull it by `instanceCount`. Two instance-step buffers on
   * one entry are how two writers own instance data independently (a
   * core-written pose buffer beside an app-written style buffer).
   */
  export type VertexBufferLayout = { stepMode?: "vertex" | "instance"; arrayStride?: number; attributes: VertexAttribute[] }
  /**
   * A pipeline target's draw as data, WebGPU-style: `firstVertex` +
   * `vertexCount` pick the vertex range `[firstVertex, firstVertex +
   * vertexCount)` of the buffer, `instanceCount` draws that range as N
   * instances (`glDrawArraysInstanced`) told apart by `gl_InstanceID` (and
   * by their instance-step records, when the pipeline declares any).
   * All keys optional: at create, `firstVertex` defaults to 0, `vertexCount`
   * to the rest of the tightest vertex-step buffer (3, the covering
   * triangle, when the pipeline fetches none; the inventory's `drawCount`
   * shows it), and `instanceCount` to
   * one instance per record of the tightest instance-step buffer - 1
   * without one, the plain draw;
   * in {@link setDraw}, absent keys keep their current value.
   * `instanceCount: 0` draws nothing - a cheap off switch. With an instance
   * buffer bound, `instanceCount` is bounds-checked against it like every
   * fetch (instances 0..N-1 each read one record). Two GL facts worth
   * knowing: `gl_VertexID` includes `firstVertex` (as in WebGPU), and
   * `gl_InstanceID` always counts from 0 - ES 3.0 has no base instance, so
   * instance N reads record N of every instance-step buffer and a group
   * that is culled independently needs its own buffer and entry.
   */
  export type DrawRange = { firstVertex?: number; vertexCount?: number; instanceCount?: number }
  /**
   * The element type of an index buffer: "uint16" halves index bandwidth and
   * addresses meshes up to 65535 vertices, "uint32" covers the rest -
   * WebGPU's two formats exactly.
   */
  export type IndexFormat = "uint16" | "uint32"
  /**
   * An entry's index binding: any {@link createBuffer} buffer plus its
   * element type (the buffer is typeless bytes, so the format must be
   * declared - as WebGPU does at setIndexBuffer). One buffer kind serves
   * both roles; there is no separate index-buffer create. With a binding
   * present the draw is `glDrawElements`: vertices are fetched through the
   * index VALUES, so shared vertices are stored (and shaded) once, and the
   * range speaks {@link IndexRange} instead of {@link DrawRange}. The
   * index-buffer fetch is bounds-checked like every range; the index values
   * themselves are not checked against the vertex buffer (that would mean
   * reading them back) - an out-of-range index is the same undefined fetch
   * raw GL gives you.
   */
  export type IndexBinding = { indexBuffer: BufferId; indexFormat: IndexFormat }
  /**
   * The index-counted spelling of a draw range, for indexed entries
   * (WebGPU's drawIndexed vocabulary): `firstIndex` + `indexCount` pick the
   * range of the INDEX buffer, `instanceCount` as in {@link DrawRange}.
   * Same defaults and merge rules; the vertex-named keys throw on an
   * indexed entry (and these throw on a plain one), so a range never
   * silently counts the wrong thing. `gl_VertexID` reads the index value;
   * there is no base vertex (ES 3.0, like ES 3.0's missing base instance).
   */
  export type IndexRange = { firstIndex?: number; indexCount?: number; instanceCount?: number }
  /**
   * The draw state a pipeline fixes ({@link createRenderPipeline}): how its
   * targets draw. The keys {@link createPipelineTexture} shares with it.
   */
  export type RenderPipelineState = {
    topology?: Topology
    blend?: BlendMode
    cull?: CullMode
    depth?: boolean
    depthWrite?: boolean
  }
  /**
   * The options of {@link createRenderPipeline}: the draw state plus the
   * buffer layouts its vertex stage reads (omit them for attributeless
   * rendering via gl_VertexID).
   */
  export type RenderPipelineOptions = RenderPipelineState & { buffers?: VertexBufferLayout[] }
  /**
   * The per-target half ({@link createShaderTarget}), size and buffers
   * apart: inputs, instance order and cells, clear, render mode, load op,
   * samples, the draw range and sampling. The keys
   * {@link createPipelineTexture} shares with it. (A separate type from
   * {@link ShaderTargetOptions} because `Omit` over the draw-range union
   * would collapse it: `buffers` is the one key that differs.)
   */
  export type ShaderTargetState = {
    textures?: TextureBindings
    /** Draw the instance records in key order (see {@link InstanceOrder}). */
    instanceOrder?: InstanceOrder
    /** How the instance records are cut into cells, where their cull
     * boxes come from, and whether the entry culls by them (see
     * {@link InstanceCells}). */
    cells?: InstanceCells
    clearColor?: [number, number, number, number]
    render?: "auto" | "manual"
    loadOp?: "clear" | "load"
    samples?: 1 | 2 | 4 | 8
  } & (DrawRange | (IndexBinding & IndexRange)) &
    SamplerOptions
  /**
   * The options of {@link createShaderTarget}: the target state plus the
   * concrete buffers the pipeline's layouts describe.
   */
  export type ShaderTargetOptions = ShaderTargetState & {
    /** One buffer id per layout of the pipeline, in declaration order. */
    buffers?: BufferId[]
  }
  /**
   * A draw entry's buffer swap: `buffers` re-points every declared layout
   * at another {@link createBuffer} buffer (one id per layout, the full
   * list, as at create), an `indexBuffer` + `indexFormat` pair re-points
   * the index binding; absent keys keep their current buffers.
   * Replace-only - which buffers an entry binds is pipeline layout state
   * and indexing is its draw vocabulary, so a list that adds or drops a
   * layout throws, as does an index pair on an unindexed entry. The
   * entry's current range is kept and rechecked against the new buffers'
   * sizes: a swap to a buffer too small for the live range throws (shrink
   * the range first); a larger buffer never does. This is the growth
   * primitive: a population outgrowing its instance buffer creates a
   * larger one, writes it, swaps, and destroys the old (the entry holds
   * the old buffer alive until the swap lands, so either order is safe).
   */
  export type BufferUpdate = { buffers?: BufferId[] } & ({} | IndexBinding)
  /**
   * A draw entry's instance ORDER, declared at creation via the
   * `instanceOrder` option: the entry draws the records of its instance
   * buffer in KEY order instead of buffer order, while the writer keeps
   * addressing stable slots - raise and y-sort without record churn, and
   * back-to-front over a large population without per-record JS. (This
   * orders one entry's RECORDS; {@link setDrawOrder} orders a target's
   * ENTRIES - different granularity, unrelated verbs.) Beside it the
   * entry may declare `cells` (see {@link InstanceCells}).
   *
   * The key, one of two modes fixed at creation, both offsets counted in
   * FLOATS into one instance record: `field` reads the single f32 at that
   * offset (a y coordinate, an age, an explicit sort field); `position`
   * reads the vec3 at that offset and keys on dot(position, `direction`) -
   * view depth along a direction you update per camera move with
   * `orderDirection` (see {@link OrderUpdate}). Ascending by default
   * (smallest key draws first); `descending: true` for back-to-front when
   * larger keys are nearer. The sort is stable - equal keys keep slot
   * order, so untouched populations draw exactly as without an order - and
   * NaN keys sort last (ascending).
   *
   * An order over records the app writes draws from a DRAW LIST per
   * entry: the engine keeps the records in slot order, every write
   * ({@link writeBuffer}, a {@link beginBufferWrite}/{@link endBufferWrite}
   * publish, a spatial record sink) lands there as a dirty range, and
   * once per frame each entry whose view, key or instance count changed,
   * or whose visible records a write touched, takes the records it draws -
   * culled by its view under `cull`, sorted by the key when there is one
   * - into buffers of its own and draws them. The cost of a frame follows
   * what the entry draws, not the population; a frame with no change does
   * nothing. The buffers' own GPU copy is written only while some entry
   * draws them without an order (a shadow pass), and a buffer only draw
   * lists read reads back its records in slot order. `instanceCount` is
   * the population: the first N slots.
   *
   * An entry with SEVERAL instance-step buffers draws them all in one
   * order: the key read from the key buffer's records (`buffer`, default
   * the first instance-step layout), the cull boxes from the first
   * instance-step buffer's (see InstanceCells), and every other
   * instance-step buffer's records follow, so split records (a
   * core-written pose buffer plus an app-written style buffer) always
   * describe the same draw. An ordered buffer must be bound once on the
   * entry (not as another layout's buffer nor as its index buffer); any
   * number of entries may order the same buffers, each its own way. A
   * buffer swap ({@link BufferUpdate}) carries the order to the new
   * buffers, every swapped instance-step buffer at once.
   */
  export type InstanceOrder = ({ field: number } | { position: number; direction: [number, number, number] }) & {
    descending?: boolean
    /**
     * The pipeline buffer index (into its `buffers` layouts) whose
     * records hold the key; default the first instance-step layout. With
     * several instance-step buffers the key may live in any one of them -
     * a core-written pose buffer keyed by position, or an app-written
     * style buffer keyed by an explicit sort field - and every other one
     * draws in its order.
     */
    buffer?: number
    /**
     * The INDEX materialization, for a population whose records live in a
     * data texture the shader fetches by record index: the records are
     * handed off with {@link transferRecords} at `stride` bytes each
     * under a {@link RecordKey} naming this stride and the key's offset,
     * and the engine keeps their key column only (12 bytes per record
     * for a position, 4 for a field: the sort reads nothing else, and a
     * re-sort writes ids, never records). The ordered instance buffer
     * holds the sorted record indices as u32 - `arrayStride / 4` ids per
     * instance record, so one drawn instance covers K records - written
     * whole on every re-sort (the sorted ids, then 0xFFFFFFFF to the end
     * of the buffer, which the shader culls before fetching). A re-sort
     * then uploads 4 bytes per record instead of the record. Takes
     * exactly one instance-step buffer, over a handed-off key column only
     * (publishing that buffer throws, and attaching over whole handed-off
     * records or a different column throws naming both), and
     * `instanceCount` picks the first count x K records of the mirror.
     * Above about 16k records the re-sort runs on the engine's sort
     * thread: the ids land a sort later (the order lags the camera by one
     * sort, tens of milliseconds at a million records on a phone), a
     * frame never waits for it, and a `settle` does; a smaller population
     * sorts in the flush, exact for the frame. No `cells` beside it: a
     * packed population culls by its runs.
     */
    indices?: { stride: number }
    /**
     * The level of detail of a PACKED indexed population (a
     * {@link RecordKey} with `packed`, whose records come in runs):
     * `threshold` is the contribution in pixels - a record's importance
     * from the run ramp times the pixel scale at the run's box under the
     * entry's `view` - below which a run's tail is not drawn. 0 (the
     * default) thins nothing and the instance count alone budgets. On an
     * order without `indices` it throws.
     */
    lod?: { threshold: number }
  }
  /**
   * An entry's CELLS, the facts view culling works from, declared beside
   * the `instanceOrder` at creation: each instance record has a cull box
   * and sits in the lattice cell of its box center. `size` is one number
   * (square cells in x and y) or [x, y, z] (0 = not cut along that axis),
   * `origin` the corner of cell [0, 0, 0] (default the record frame's
   * zero), in record units. The cull boxes come from the first
   * instance-step buffer, whatever buffer holds the key: from its
   * records' own fields (`extent`), or without one from the spatial
   * record sink that writes it (flux:spatial setInstanceBoxes).
   *
   * With `cull: true` the entry culls by them: it draws only the
   * records whose boxes its view meets, in the order it would draw them
   * unculled - culling never changes what draws over what. Records whose
   * box is empty (zero size, hidden, freed) draw nothing. The view is the
   * one its draw sink feeds (flux:spatial bindDraw `viewFeed: "cull"`);
   * before its first view the entry draws every record. Without a key the
   * records draw in slot order; without a key and without `cull`, the
   * entry draws its buffers as they are. Cells beside an indexed order
   * throw. The culling is draw-only: the records, their slots and every
   * query are unchanged.
   */
  export type InstanceCells = {
    size: number | [number, number, number]
    origin?: [number, number, number]
    extent?: CellExtent
    /** Cull by the cells under the entry's view; absent or false draws
     * every record. */
    cull?: boolean
    /** Record units every cull box grows by on every side: what the
     * vertex stage may draw beyond a record's box (Godot's
     * `extra_cull_margin`). A finite, non-negative number; default 0. */
    margin?: number
  }
  /** Where a culled population's record boxes are read from: float
   * offsets of record fields. A record is a rectangle in the record
   * frame's xy plane - its center (`position`, 2 floats), its full size
   * (`size`, 2 floats; a zero axis draws nothing), its rotation about z
   * in radians (`rotation`, absent = axis-aligned) and its screen-size
   * floor (`minScreenPx`: the smaller drawn axis held at no fewer screen
   * pixels, the stage's screenSizeScale), whose reach widens its box at
   * every view's zoom. */
  export type CellExtent = { position: number; size: number; rotation?: number; minScreenPx?: number }
  /**
   * The order half of a draw-entry update, the per-camera-move update of
   * an ordered or culled entry. `view` is the entry's model-to-clip matrix
   * (column-major, 16 numbers - what its vertex stage projects with), the
   * fed form the spatial core's `viewFeed` writes: a position key takes
   * its depth direction from it (the w row; the z row of an orthographic
   * matrix), an entry whose cells cull culls under it, and a packed population
   * takes the frustum and pixel scale its runs are culled and thinned by.
   * `orderDirection` replaces a position key's direction by hand.
   * `viewport` is the [width, height] in pixels a culled entry measures
   * screen reach (CellExtent's `minScreenPx`) in: the view's own pixels
   * where its target renders at an oversample (default the target's
   * size); on an entry that does not cull it is ignored. `orderLod`
   * replaces a packed population's LOD threshold (`lod`). A draw list
   * follows at the next frame; an indexed order re-sorts right away and,
   * when the order changed, writes its ids - no publish from the app.
   * `orderDirection` on an entry without a position key throws, and
   * `view` on an entry without an instance order.
   */
  export type OrderUpdate = {
    view?: ArrayLike<number>
    viewport?: [number, number]
    orderDirection?: [number, number, number]
    orderLod?: { threshold: number }
  }

  /**
   * Compile a GLSL ES vertex+fragment pipeline into an offscreen texture of
   * the given size and render it once: exactly {@link compileShader} x2 +
   * {@link linkProgram} + {@link createRenderPipeline} +
   * {@link createShaderTarget} in one engine call, the program and pipeline
   * owned by the target. `header` (default true, one flag for both stages)
   * prepends the 300 es stage header declaring `iResolution` (no vUV:
   * varyings are the pipeline's own; app-driven uniforms are the source's
   * own declarations); `header: false` compiles complete sources as written
   * (see {@link HeaderOption}).
   * Clip space is y-down: `gl_Position` y = -1 is the top
   * row of the target and +1 the bottom, so camera-up geometry must negate y
   * (or fold the flip into its projection) to display up. `buffers` lists
   * the layouts the vertex stage reads (see {@link VertexBufferLayout}),
   * each naming the {@link createBuffer} id it reads as `buffer` - the
   * fused create's spelling of what the split API declares on the pipeline
   * and binds on the entry; omit it for attributeless rendering via
   * gl_VertexID. The {@link DrawRange} keys pick what is drawn:
   * `vertexCount` defaults to the rest of the tightest vertex-step buffer
   * from `firstVertex` on (3, the covering triangle, when the pipeline
   * fetches none), `instanceCount` draws the range as N instances
   * told apart by `gl_InstanceID` and defaults to one per record of the
   * tightest instance-step buffer; a fetch past any buffer's end throws. With
   * `depth: true` the pipeline gets a private depth buffer, cleared and tested
   * on every render; `depthWrite: false` (requires `depth: true`) keeps the
   * test but stops the draw from writing depth. `blend` sets the draw's own blending (see
   * {@link BlendMode}); an additive pass over a depth buffer is
   * `{ depth: true, blend: "add", depthWrite: false }`, stated explicitly.
   * The target is cleared to `clearColor` (default transparent black) before
   * each draw. `render: "manual"` and `loadOp` behave exactly as on
   * {@link createShaderTarget}: no runtime-driven renders, step with
   * {@link renderTarget}, and `loadOp: "load"` (manual-only) keeps the
   * previous contents under each draw.
   * Returns a texture id: display it with `<texture src>`, drive uniforms via
   * the `params` prop or {@link setTargetParams}, destroy with
   * {@link destroyTexture}.
   */
  export function createPipelineTexture(
    vertexSrc: string,
    fragmentSrc: string,
    width: number,
    height: number,
    params?: ShaderParams | null,
    opts?: RenderPipelineState &
      ShaderTargetState & {
        /** The pipeline's layouts, each with the buffer it reads. */
        buffers?: (VertexBufferLayout & { buffer: BufferId })[]
      } & HeaderOption &
      LabelOption,
  ): TextureId
  /**
   * The async twin of {@link createPipelineTexture}: the same arguments,
   * and what the call can check (the header rule, the vocabulary, the
   * buffers and draw range, the limits) throws at the call. The compile
   * runs as a job; the promise resolves the texture id at the start of a
   * later frame, or rejects with the sync form's error. The buffers and
   * bound textures are held from the call on, so one destroyed during the
   * compile still feeds the new target.
   */
  export function createPipelineTextureAsync(
    vertexSrc: string,
    fragmentSrc: string,
    width: number,
    height: number,
    params?: ShaderParams | null,
    opts?: RenderPipelineState &
      ShaderTargetState & {
        /** The pipeline's layouts, each with the buffer it reads. */
        buffers?: (VertexBufferLayout & { buffer: BufferId })[]
      } & HeaderOption &
      LabelOption,
  ): Promise<TextureId>

  /**
   * Create a vertex buffer from raw bytes (interleave attribute data to match
   * the pipeline's attribute list), or from a byte length alone - a zeroed
   * buffer, the natural create when the contents arrive through the write
   * lease ({@link beginBufferWrite}). Buffer ids are their own space,
   * separate from texture ids. Size is fixed for the id's lifetime: reserve
   * the maximum up front and publish a prefix.
   */
  export function createBuffer(data: Uint8Array | number, opts?: LabelOption): BufferId
  /**
   * Open a zero-copy write into a vertex buffer: returns an ArrayBuffer over
   * runtime-owned memory exactly the buffer's size. Write into it in place
   * (wrap it in a Float32Array or any view), then publish with
   * {@link endBufferWrite} - no copy happens anywhere on the CPU path.
   *
   * Contents are UNSPECIFIED at begin: a recycled block holds what was
   * published the time before last, so fill everything you publish. One open
   * write per buffer id at a time (a second begin throws). The view is
   * detached at end/destroy - a retained reference becomes zero-length, and
   * writes through it are inert, never a race.
   */
  export function beginBufferWrite(id: BufferId): ArrayBuffer
  /**
   * Publish the open write's first `byteLength` bytes at offset 0 (default:
   * the whole buffer) and close the lease. `byteLength` 0 cancels: the lease
   * closes and nothing is published. Always closes the lease, error or not;
   * throws when no write is open or `byteLength` exceeds the buffer size.
   * Pipelines drawing from the buffer re-render, like {@link writeBuffer}.
   * On an ordered instance buffer ({@link InstanceOrder}) the records land
   * in the engine's slot-order copy and every entry ordering them draws
   * them from the next frame. Publishing an indexed order's id buffer
   * throws.
   */
  export function endBufferWrite(id: BufferId, byteLength?: number): void
  /**
   * Overwrite part of a vertex buffer at `byteOffset` (default 0), within the
   * size it was created with. Pipelines drawing from the buffer re-render
   * with their last-applied params. On an ordered instance buffer
   * ({@link InstanceOrder}) the bytes land in the engine's slot-order copy
   * and the entries whose drawn records they touch draw them from the
   * next frame: writing the few records that changed costs those records.
   * Writing an indexed order's id buffer throws.
   */
  export function writeBuffer(id: BufferId, data: Uint8Array, byteOffset?: number): void
  /**
   * A position handed off packed ({@link RecordKey}'s `packed`): unorms
   * over the box of the record's RUN - `format` names the packing
   * (`"unorm16x3"`: 16 bits per axis in two u32, x in the low half of the
   * first, y in its high half, z in the low half of the second, the rest
   * the record's own) - and the runs: `runs` each run's first record
   * (ascending from 0, the last run ending at the count), `bounds` each
   * run's box, six floats (min xyz, max xyz), `ramp` each run's 16
   * importance samples, sample i the importance at rank floor(i x run
   * length / 16) of the run, non-increasing - the records of a run are
   * stored by importance descending, so a prefix of a run is its most
   * important records. What a splat bake stores. The engine decodes the
   * depth key from the words and the box, keeps the words alone per
   * record, and under the entry's `view` skips a run whose box is
   * out of view and cuts a visible one where its ramp falls under the
   * LOD threshold at the run's projected scale; the instance count is a
   * budget the threshold rises to meet, and without a view the budget
   * alone thins, by importance across the population.
   */
  export type PackedPosition = { format: "unorm16x3"; bounds: Float32Array; runs: Uint32Array; ramp: Float32Array }
  /**
   * The key column of handed-off records, {@link transferRecords}' key
   * argument for the index materialization ({@link InstanceOrder}'s
   * `indices`): the record's byte stride and the key's float offset into
   * it, exactly what the entry's `instanceOrder` will declare (`position`
   * with `indices: { stride }`, or `field`). A packed position adds its
   * {@link PackedPosition}, the runs the engine selects by.
   */
  export type RecordKey = { stride: number } & ({ position: number; packed: PackedPosition } | { position: number } | { field: number })
  /**
   * Hand a buffer's full record set to the engine - the write-once form of
   * an ordered instance buffer ({@link InstanceOrder}): the engine's order
   * mirror takes ownership of a copy, so the app keeps none, and the
   * ordered entry draws from the mirror on its own - from when the entry
   * attaches (nothing draws before that), re-sorting on `orderDirection`
   * and `view` changes, and taking the first n records as the
   * population when the entry's `instanceCount` changes (on a packed
   * hand-off the count is a budget over the runs the view keeps). With a {@link RecordKey} the
   * mirror keeps the records' key column only - the index
   * materialization, where the engine sorts the column and writes ids,
   * so a 1M-record cloud is resident as 12 MB of positions (8 packed),
   * not its record block; without one it keeps the whole records a draw
   * list draws from. Hand off before the entry attaches; a second call
   * replaces the records wholesale. By the time an entry attaches over the
   * buffer the hand-off must match the order's form: whole records of the
   * order's stride for a draw list, the order's own key column for an
   * indexed one (whose buffer holds their ids instead). The mirror is
   * freed with the buffer.
   */
  export function transferRecords(id: BufferId, records: Uint8Array, key?: RecordKey): void
  /**
   * Destroy a vertex buffer. Pipeline textures drawing from it hold their own
   * reference, so destruction order does not matter; further writes to the id
   * throw.
   */
  export function destroyBuffer(id: BufferId): void
  /**
   * Update a pipeline texture's draw range and re-render it: `vertexCount`
   * after writing a variable amount of dynamic geometry into its buffer,
   * `firstVertex` to draw a different window of a shared buffer,
   * `instanceCount` to grow or shrink an instanced population. Keys absent
   * from `draw` keep their current value, like params. Throws if a value is
   * negative or the merged range's vertex fetch would run past the end of
   * the target's buffer ((firstVertex + vertexCount) x vertex stride >
   * buffer size) - the out-of-bounds draw GL itself never checks; a target
   * without vertex fetch (attributeless) accepts any non-negative range.
   * (On a manual target nothing renders here; the range applies at its next
   * {@link renderTarget}.) An indexed target takes the {@link IndexRange}
   * spelling instead, bounds-checked against its index buffer; the pair
   * that does not match the target's mode throws. Buffer keys
   * ({@link BufferUpdate}) swap the target's buffers in the same call: the
   * merged range is checked against the swapped buffers, so one call grows a
   * buffer and extends the range into it, and a call that throws changes
   * nothing (range and buffers commit together or not at all).
   */
  export function setDraw(id: TextureId, draw: (DrawRange | IndexRange) & BufferUpdate & OrderUpdate): void
  /**
   * Create a draw target: a render target whose contents are an ordered,
   * mutable LIST of draws - one render clears once, then executes every
   * entry in list order into the same storage. The multi-pass shape of every
   * 3D API (N meshes, N pipelines, one shared depth buffer), retained: where
   * WebGPU re-encodes a render pass every frame, this target holds the pass
   * as state and re-renders on demand. Entries are added and removed at any
   * time ({@link addDraw}/{@link removeDraw}) and updated per entry
   * ({@link setDrawParams}, {@link setDrawTextures}, {@link setDrawRange}).
   *
   * `depth: true` gives the target its own depth storage, shared by every
   * entry and cleared once per render - this is what makes cross-entry
   * occlusion work. It is the storage half of the depth story; whether an
   * entry tests/writes depth is its pipeline's `depth`/`depthWrite` state,
   * and adding a depth-testing pipeline to a target without storage throws.
   * `depth: "texture"` is the same storage as a SAMPLEABLE depth texture
   * with an id of its own - {@link depthTexture} - for shadow maps,
   * depth-of-field, SSAO; it cannot combine with `samples` (a multisampled
   * depth texture is not sampleable; the create throws).
   *
   * `params` seeds the target's SHARED params - the target-level values
   * every entry reads, the same live channel {@link setTargetParams} drives
   * later (positional like every create's params; see there for the
   * precedence and validation contract). `opts.textures` seeds the shared
   * sampler bindings the same way, the channel {@link setTargetTextures}
   * drives (in opts like every create's textures). At creation there are no
   * entries to validate against, so names are accepted as-is and simply
   * apply to whichever later entries' programs declare them.
   *
   * The render contract is unchanged: the list is input data like params, so
   * "render twice = render once" still holds and the default `render:
   * "auto"` target re-renders exactly when its entries or their inputs
   * change - a static scene costs zero passes, however many entries it
   * holds, and one render is ONE pass however many entries it draws. A
   * record write to a culled entry (`cells` with `cull`) under a view that
   * held still re-renders only the rectangles its records' cull boxes
   * covered before and after, and keeps every other pixel (a multisampled
   * target renders in full). That asks the entry's view to be exactly the
   * matrix its vertex stage projects with (clip y down, the pixel
   * contract) and its records to draw inside their cull boxes plus the
   * cells' `margin`: a stage drawing past them leaves stale pixels, which
   * the dev tools' force-full switch (`/force-full-renders`) tells apart.
   * `render: "manual"`, `loadOp: "load"` and `samples` compose exactly as
   * on {@link createShaderTarget}. With no entries a render is the clear
   * alone.
   * Returns a texture id (display, resize, destroy like any target; entries
   * die with it).
   *
   * `format` is the color storage: "rgba8" (default), "rgba8-srgb" (the
   * target encodes what a pass writes and decodes on sample, like an
   * uploaded sRGB texture) or "rgba16f" (half float: the range a pass
   * writes survives - an HDR view or bake; renderable where
   * `limits.halfFloatRenderable`, throws elsewhere). Other formats throw
   * (not color-renderable). A target of either non-default format draws
   * and binds like any 2D texture (a `sampler2D`, a `<texture>` leaf), but
   * {@link readTexture} and {@link copyTexture} refuse it - render it
   * through a pass into an rgba8 target for those. Multisampling and
   * resize work at the format.
   *
   * `into` makes a SUB-TARGET: a draw target that renders into the `width`
   * x `height` rectangle at `x`/`y` (top-left origin, the texture leaf's
   * `srcX`/`srcY` space; default 0) of draw target `into`'s storage instead
   * of owning any. It is a draw target to every verb - entries, shared
   * params and bindings, order, `setTargetSize` - with dirty state of its
   * own, and the parent renders ALL its tiles in ONE pass: a changed tile
   * redraws over its own rectangle (the rest keeps its pixels), a changed
   * parent redraws everything. That is what makes N views or N shadow maps
   * cost one pass instead of N. The returned id is not a texture: sample,
   * display (`<d-texture src={parent} srcX srcY srcW srcH>`), read back and
   * copy the PARENT; `depthTexture(parent)` is the tile's depth too. Depth,
   * `samples`, `format`, `render` and `loadOp` are the parent's (passing
   * them throws), `clearColor` is the tile's own. A rectangle partly outside the
   * parent is clipped; {@link setTargetRect} moves it. Tiles do not nest.
   * Destroying the parent destroys its tiles.
   */
  export function createDrawTarget(
    width: number,
    height: number,
    params?: ShaderParams | null,
    opts?: {
      depth?: boolean | "texture"
      format?: "rgba8" | "rgba8-srgb" | "rgba16f"
      textures?: TextureBindings
      clearColor?: [number, number, number, number]
      render?: "auto" | "manual"
      loadOp?: "clear" | "load"
      samples?: 1 | 2 | 4 | 8
      into?: TextureId
      x?: number
      y?: number
    } & SamplerOptions &
      LabelOption,
  ): TextureId
  /**
   * Create a cube draw target: a draw target whose output is a `size` x
   * `size` CUBE MAP, rendered one face at a time with `renderTarget(id,
   * face)` (GL order: 0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z, 5 -Z) - the
   * reflection-probe and sky-bake primitive. One entry list, shared params
   * and bindings as on {@link createDrawTarget}; the app writes the face's
   * camera into the shared params and renders, six times. Manual by
   * contract (`render` defaults to "manual"; "auto" throws), one private
   * depth renderbuffer for all faces (`depth: true`; "texture" throws), no
   * `samples`, no `into`; `format` rgba8, rgba8-srgb or rgba16f. `mipmap:
   * true` allocates the whole chain: a face
   * render without a level regenerates it from level 0 (as every content
   * write on a mipmapped target), a render into an explicit `level`
   * writes that level alone at its own edge - how a prefiltered
   * environment chain is rendered level by level. The id is a cube map to
   * every consumer: bind it to a `samplerCube`, never display, read back,
   * copy or resize it. Each face pass inverts the front-face rule: a GL cube
   * face is seen from outside, the x mirror of a 2D target's image, so
   * render every face through an x-mirrored projection and the pipelines'
   * cull modes keep their meaning (derivative-built tangent frames flip
   * with the mirror - a known artifact of mirrored views).
   */
  export function createCubeDrawTarget(
    size: number,
    params?: ShaderParams | null,
    opts?: {
      depth?: boolean
      /** rgba8 (default); rgba8-srgb: the cube encodes what a pass writes
       * and decodes on sample, like an uploaded sRGB cube; rgba16f: half
       * float, the range a pass writes survives (HDR probes), renderable
       * where `limits.halfFloatRenderable` (throws elsewhere - fall back to
       * rgba8). Other formats throw: not color-renderable. */
      format?: "rgba8" | "rgba8-srgb" | "rgba16f"
      textures?: TextureBindings
      clearColor?: [number, number, number, number]
      render?: "manual"
      loadOp?: "clear" | "load"
    } & SamplerOptions &
      LabelOption,
  ): TextureId
  /**
   * The depth texture of a draw target created with `depth: "texture"`: a
   * texture id of its own, stable for the target's life (a
   * {@link setTargetSize} follows the color), holding the target's depth
   * after every render - 24-bit window depth in 0..1, read as `.r` from a
   * `sampler2D`. Bind it anywhere a texture binds ({@link setTargetTextures}
   * for a whole scene target, an entry's `textures`, a shader texture's
   * inputs); the dependency graph treats a binding to it as a binding to its
   * target, so the depth pass renders first and a target sampling its own
   * depth throws. SAMPLER-ONLY: it is not an upload texture and not a
   * readback source (`readTexture`/`copyTexture` throw - render it through a
   * pass to read it), its sampling is fixed at `nearest`/`clamp` (a depth
   * texture is only complete at nearest without a comparison mode), and it
   * dies with its target (`destroyTexture` on it throws). A pipeline
   * program may instead declare the uniform as `sampler2DShadow`: the
   * engine then binds a COMPARISON sampler for it - `texture(map,
   * vec3(uv, ref))` returns the hardware LEQUAL compare of `ref` against
   * the map, LINEAR-weighted over the 2x2 footprint (one-tap PCF). Only a
   * depth texture may back a sampler2DShadow uniform (anything else is
   * refused at bind); a plain `sampler2D` keeps the raw nearest reads.
   * Displaying it via `<texture src>`
   * shows the depth in the red channel. Throws for a target without texture
   * depth.
   */
  export function depthTexture(target: TextureId): TextureId
  /**
   * Append a draw entry to a draw target: `pipeline` draws `opts.buffer`
   * (required when the pipeline declares attributes) with its own `params`
   * and `textures`, last in list order - the same per-entry shape
   * {@link createShaderTarget} takes, addressed to one entry of the list.
   * Returns the entry's {@link DrawId}, the handle every per-entry update
   * takes. Everything validates here at the call site: unknown ids, depth
   * compatibility (see {@link createDrawTarget}), uniform names and arities,
   * the vertex-fetch bound, per-entry texture-unit count, and sampling
   * cycles. List order is draw order - later entries land over earlier ones
   * where depth does not decide - so painter-style layering is append order,
   * and per-entry `params` is where per-object state (a model matrix) lives.
   * `before` inserts the entry immediately before an existing one instead
   * of appending (it must name a live entry); for wholesale reordering use
   * {@link setDrawOrder}. An {@link IndexBinding} makes the entry draw
   * indexed - real meshes share most vertices, and indexing stores and
   * shades each one once - with the range in {@link IndexRange} spelling.
   * `buffers` binds one buffer per layout the pipeline declares, in
   * declaration order (required exactly for the declared layouts); with an
   * instance-step layout bound, `instanceCount` defaults to one instance
   * per record.
   *
   * Seed every uniform the entry's program declares - here, via the
   * target's shared params, or with a later write. GL uniform state lives
   * on the program object, so a declared name nothing writes holds
   * whatever the last draw through that program applied, from any entry
   * or target sharing it - not zero (only a freshly linked program reads
   * the link-time zero). Coverage is deliberately not validated here:
   * adding entries first and setting shared values after is legal.
   */
  export function addDraw(
    target: TextureId,
    pipeline: RenderPipelineId,
    params?: ShaderParams | null,
    opts?: {
      textures?: TextureBindings
      /** One buffer id per layout of the pipeline, in declaration order. */
      buffers?: BufferId[]
      /** Draw the instance records in key order (see {@link InstanceOrder}). */
      instanceOrder?: InstanceOrder
      /** How the instance records are cut into cells, where their cull
       * boxes come from, and whether the entry culls by them (see
       * {@link InstanceCells}). */
      cells?: InstanceCells
      before?: DrawId
      /** Make the entry a STAND-IN: it draws in place of record `record`
       * of entry `draw` (its host, on the same target), at that record's
       * place in the host's instance order (slot order, the
       * `instanceOrder` key, a culled list), once, with the host's
       * instance-step buffers bound at that record and one instance. The
       * host skips its own vertices for that record; a record the host
       * does not draw (culled, past its instance count) draws no
       * stand-in. The pipeline declares the host pipeline's instance-step
       * layouts at the same buffer indices with the same strides (leave
       * those indices of `buffers` unbound: they read the host's records)
       * and vertex-step layouts of its own. The entry keeps its own
       * params, textures and range, set by the update verbs; a buffer
       * update names its own vertex-step indices only (the instance-step
       * ones stay the host's, followed when the host swaps them). It is
       * not part of {@link setDrawOrder}'s permutation and takes no
       * `before`. A write to it damages what a write to its host record
       * damages: the record's box in each list that draws it, nothing in
       * a list that culls it, the full target for a host drawn without a
       * list. Removing it gives the record back to the host; removing the
       * host removes its stand-ins. A host that is itself a stand-in, a
       * record that already has one, a negative record and a layout
       * mismatch throw, and so do a host whose vertex stage names
       * `gl_InstanceID` (each run of the cut host restarts it at 0; told
       * by the token in the stage's source outside comments, so a stage
       * that names it only in dead code or in an unused helper of a
       * prepended library is refused too) and a
       * host drawn through an index stream (an indexed or packed instance
       * order): neither takes a stand-in. The draw is cut by attribute
       * offsets, never by a base instance or a first vertex: one more
       * draw call per stand-in, two for one inside the host's drawn
       * order. */
      standIn?: { draw: DrawId; record: number }
      /** Debug name reported beside the entry in the resource inventory
       * (`/gpu`, `get_gpu_resources`), so a draw is found by what it draws
       * (a mesh's geometry label, a model part's name) rather than by
       * matching counts. Free-form; the GPU never sees it. */
      label?: string
    } & (DrawRange | (IndexBinding & IndexRange)),
  ): DrawId
  /**
   * Remove a draw entry from a draw target. Remaining entries keep their
   * order and ids; the removed id errors from then on (ids are never
   * reused). The entry's pipeline and buffer are yours and unaffected.
   */
  export function removeDraw(target: TextureId, draw: DrawId): void
  /**
   * Update one draw entry's uniforms by name: {@link setTargetParams}
   * addressed to a single entry, same merge and validation contract. The
   * per-object hot path - a moved mesh is one setDrawParams with its new
   * model matrix.
   */
  export function setDrawParams(target: TextureId, draw: DrawId, params: ShaderParams): void
  /**
   * Update a target's target-level uniforms by name, on any target kind,
   * with the usual merge-by-name (see {@link ShaderParams} for value shapes;
   * a bad name or a mismatched length throws here, on the line that wrote
   * it). On a single-program target (a fragment texture or a pipeline
   * target) the target level IS its one pass: every name validates against
   * that program and the target re-renders. On a manual target nothing
   * renders here; the values apply at its next {@link renderTarget}.
   *
   * On a draw target these are the SHARED params: values every entry reads
   * - a camera's view-projection above all - written once per target
   * instead of once per entry. Shared values apply at render before each
   * entry's own params, so an entry naming the same uniform overrides the
   * shared value (specific beats general), and they are target state: entry
   * add/remove/rebuild cannot lose them. A draw target legitimately mixes
   * material classes, so coverage may be partial: a name only some entries'
   * programs declare is applied where declared and skipped elsewhere - down
   * to zero coverage: a name no current entry declares is stored and skips
   * everywhere until a declaring entry arrives, so shared state does not
   * depend on write order (a seed before entries and a write after are the
   * same state). Validation is arity where declared: a name must match the
   * declared component count in every entry program that declares it; an
   * entry added later whose program lacks an already-set name is never a
   * retroactive error, the value just skips it.
   */
  export function setTargetParams(target: TextureId, params: ShaderParams): void
  /**
   * {@link setTargetParams} for values that belong with another target's
   * program: those of a source still compiling, written to the target shown
   * until it lands. `target` gets the values it takes. A name its program
   * does not declare, and a value of another size, is skipped without a
   * report; so is every value when `target` is no render target. A value
   * that is no number and no list of numbers still throws. To write a
   * target its own params, use {@link setTargetParams}, which reports a
   * wrong name.
   */
  export function carryTargetParams(target: TextureId, params: ShaderParams): void
  /**
   * Rebind a target's target-level sampler2D inputs by uniform name, on any
   * target kind - {@link setTargetParams}'s sampler analog. Bindings not
   * named keep their current source, so a single input can be retargeted
   * (post-process source swap, ping-pong between two data textures) without
   * recompiling anything. Bound sources are live dependencies: the target
   * re-renders when one changes. Every path throws if the target or a
   * source texture id is unknown, if a binding names the target's own
   * texture (same-pass feedback), or if it would close a sampling cycle
   * among runtime-rendered targets; a cycle through a `render: "manual"`
   * target is legal - the runtime never renders one, so the loop only steps
   * when the app calls {@link renderTarget}. On a single-program target each
   * name must be an active `sampler2D` of its one program.
   *
   * On a draw target these are the SHARED bindings: sources every entry
   * reads - an environment map, a shadow map, a LUT - bound once per
   * target, with the shared-params rules throughout: an entry's own binding
   * for the same name wins; a name only some entries' programs declare
   * binds where declared and is skipped elsewhere, down to zero coverage
   * (an undeclared name is stored, joins the sampler graph, and binds when
   * a declaring entry arrives); shared bindings are target state that entry
   * add/remove/rebuild cannot lose. Each name must be a sampler2D
   * everywhere it is declared, and each entry's effective inputs (its own
   * plus the applicable shared ones) must fit the device's texture units.
   */
  export function setTargetTextures(target: TextureId, textures: TextureBindings): void
  /**
   * Resize a render target of any kind in place and re-render it: the id,
   * compiled programs, last-applied params, sampler bindings, and draw
   * state all carry over; only the output size changes. The setDraw analog
   * for output size. (Pixel textures resize with {@link resizeTexture},
   * which carries seed pixels instead.)
   */
  export function setTargetSize(id: TextureId, width: number, height: number): void
  /**
   * Give a mesh target (a draw target, shader target, shader texture or
   * pipeline texture)
   * new multisample storage at `samples` (1, 2, 4 or 8) in place: the
   * {@link setTargetSize} path with the count changed, so the id, programs,
   * params, bindings and draw state all carry over and the target
   * re-renders. Clamped and falling back like the create's `samples`.
   * Throws for a cube draw target, a sub-target (its storage is the
   * parent's), or a `depth: "texture"` target above 1.
   */
  export function setTargetSamples(id: TextureId, samples: 1 | 2 | 4 | 8): void
  /**
   * Change a texture's declared sampling in place ({@link SamplerUpdate}):
   * every consumer follows - shader sampling, the `<texture>` display
   * draw's filter, the base level - and the targets sampling the id
   * re-render. The same format rules as creation (a float texture stays
   * nearest-only), the mip chain fixed as created, a depth texture's
   * sampling fixed, and `baseLevel` above 0 refused on a render target.
   * The live form of the create options; a quality tier re-samples the
   * textures it created through it.
   */
  export function setTextureSampling(id: TextureId, update: SamplerUpdate): void
  /**
   * Move and resize a sub-target's rectangle in its parent (top-left
   * origin; every key required). The parent re-renders in full at the next
   * flush. Throws for anything but a sub-target (see `into` on
   * {@link createDrawTarget}); `setTargetSize` on a tile is this with the
   * origin kept.
   */
  export function setTargetRect(id: TextureId, rect: { x: number; y: number; width: number; height: number }): void
  /**
   * Rebind one draw entry's sampler2D inputs by uniform name:
   * {@link setTargetTextures} addressed to a single entry, same merge,
   * validation, and cycle rules. Entries bind independently - two entries
   * may bind the same uniform name to different sources.
   */
  export function setDrawTextures(target: TextureId, draw: DrawId, textures: TextureBindings): void
  /**
   * Update one draw entry's draw range: {@link setDraw} addressed to a
   * single entry, same partial merge, bounds validation, and vocabulary
   * rule (an indexed entry speaks {@link IndexRange}).
   */
  export function setDrawRange(target: TextureId, draw: DrawId, update: (DrawRange | IndexRange) & OrderUpdate): void
  /**
   * Swap one draw entry's buffers: the {@link BufferUpdate} half of
   * {@link setDraw} addressed to a single entry, same replace-only rule and
   * range recheck.
   */
  export function setDrawBuffers(target: TextureId, draw: DrawId, update: BufferUpdate): void
  /**
   * Reorder a draw target's list. `order` must name every current entry
   * exactly once - a full permutation of the live {@link DrawId}s; a
   * missing, duplicate, or unknown id throws, naming the problem. List
   * order is draw order, which makes this the sorting verb: sort opaque
   * entries front-to-back (early depth rejection) and transparent ones
   * back-to-front, and re-issue the order when the camera moves. Entry
   * state (params, textures, ranges) rides along untouched; ids are
   * unaffected. Like every draw-list write it re-renders an auto target
   * once at the next flush, and folds silently on a manual one. (This
   * orders a target's ENTRIES; ordering the instance RECORDS within one
   * entry is {@link InstanceOrder}.)
   */
  export function setDrawOrder(target: TextureId, order: DrawId[]): void
  /**
   * Render a `render: "manual"` target once, now. Renders land in call order
   * relative to every other GPU call: a `setTargetParams`/`writeBuffer`
   * issued before is visible to the pass, a {@link readTexture} issued after
   * observes it, and two renders run the pass twice in order. Inputs are
   * fresh: pending runtime-driven renders of sampled targets resolve first.
   * Targets sampling this one update after the render. Throws if the id is
   * not a manual target - the runtime owns rendering the others, and a pass
   * that depends on how often it runs is only well-defined when the app is
   * the one counting. Ping-pong feedback is two manual targets sampling
   * each other, stepped alternately from `onFrame`; binding a target to
   * ITSELF still throws (same-pass GL feedback, undefined pixels regardless
   * of who schedules it). `face` (0..5) names the face of a cube draw
   * target ({@link createCubeDrawTarget}) and is required there; a 2D
   * target takes none. `level` names the mip level of that face to render
   * into, on a `mipmap: true` cube target (0 up to the chain's last; the
   * pass runs at the level's edge and regenerates nothing); without it the
   * face's level 0 renders and the chain regenerates. Throws for a level
   * on a 2D target or beyond the chain (a cube target without `mipmap`
   * has level 0 only).
   */
  export function renderTarget(id: TextureId, face?: number, level?: number): void
  /**
   * Overwrite a `render: "manual"` target with another texture's current
   * pixels, GPU-side: the seed/history analog of {@link uploadTexture}
   * (seed a `loadOp: "load"` accumulator, snapshot one ping-pong buffer
   * into another, reset state to a known image). Exact and same-size only -
   * content and row order are preserved, and a size mismatch throws (a
   * scaling copy is an ordinary pass). Copies land in call order like
   * renders: a copy after a render sees that render, a readback after a
   * copy sees the copy, and targets sampling `dst` update afterwards.
   * Throws if either id is unknown, `dst` is not a manual target (the
   * runtime owns those contents), or `src === dst`. `src` may be any
   * texture: uploaded, mutable, a camera frame, or another target's output -
   * except a float-format texture (the copy would quantize its values to the
   * target's rgba8; float textures are sample-only, so it throws).
   */
  export function copyTexture(src: TextureId, dst: TextureId): void
  /**
   * Capture a render-tree node's subtree as RGBA8 pixels (tightly packed,
   * top-to-bottom rows - the {@link readTexture} result shape), resolving once
   * it has been rendered on the next paint pass. The node must be attached to
   * the live tree (an unmounted node is never painted, so its capture rejects)
   * and paint a non-zero box. A laid-out node captures its layout box. A `d-*`
   * node has no layout box - that is what detached means - so it captures its
   * painted box instead: its own `w`/`h` when set, else the nearest laid-out
   * ancestor's box (the same box the render tree reports for it), with its
   * `x`/`y` paint offset mapped to the texture origin.
   * Rendered at the current display scale, so `width`/`height` are actual
   * pixel dimensions (ceil(logicalSize * displayScale)), not logical points.
   * No texture is created and there is nothing to free; to display or sample
   * the result, upload it with {@link createTexture}.
   *
   * Intended for one-shot bakes and inspection: turning something the engine
   * can draw but the app cannot compute - shaped text, an SVG, a themed view -
   * into pixels the app processes on the CPU. Tests and freeze-frames are the
   * same shape. For glyphs, do not capture: `flux:font` mask cells are the
   * rasterizer (cells at the exact pixel size, hinting control, cells made
   * off the frame into an atlas texture a shader samples).
   *
   * Not a rendering primitive. Every call rasterizes the subtree into a fresh
   * offscreen MSAA target and reads the pixels back to the CPU: a GPU -> CPU
   * readback stall plus a paint pass of latency, per call, with nothing
   * incremental about it. Batch what you capture (many nodes captured together
   * are serviced by one paint pass), and do not drive it per frame or reach
   * for it to feed live content into a shader - an effect over what is beneath
   * it, a backdrop filter. Content that must stay current has to come from a
   * source that updates in place: another pipeline's render target, a camera
   * texture, a mutable texture.
   */
  export function captureSnapshot(nodeId: number): Promise<{ width: number; height: number; data: Uint8Array }>
  /**
   * Read back a registered texture's current pixels as RGBA8 (tightly packed,
   * top-to-bottom rows), for any texture id whatever created it (createTexture,
   * createShaderTexture, a render target). Synchronous: the call waits for
   * the GPU to finish everything before it, the bake path. For a live read
   * while the app animates (picking, a histogram, per-frame analysis) use
   * {@link readTextureAsync}. Throws if the id is
   * unknown, or names a float-format texture (upload-and-sample only: float
   * is not color-renderable in core GLES 3.0, so no readback path exists).
   */
  export function readTexture(id: TextureId): { width: number; height: number; data: Uint8Array }
  /**
   * The async twin of {@link readTexture}: the same checks throw at the
   * call; the pixels are those as of the call (a renderTarget, copyTexture
   * or upload issued before it is included, one issued after it is not),
   * read without waiting for the GPU, and the promise resolves the same
   * `{ width, height, data }` at the start of a later frame. It rejects
   * only when the GPU context is lost before the read finished.
   */
  export function readTextureAsync(id: TextureId): Promise<{ width: number; height: number; data: Uint8Array }>
}