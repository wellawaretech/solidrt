//! Stage compilation and program linking: the header rule,
//! `ShaderProgram` (a linked GL program with its reflected uniforms), and
//! `RenderPipeline` (a pipeline-kind program paired with shared draw state).

use glow::HasContext;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::gpu::vocab::{PipelineDesc, ShaderStage};

/// The runtime vertex stage's orientation uniform: 0 draws vUV = p (a
/// texture FBO, where row 0 is the displayed top), 1 flips v (FBO 0 and the
/// headless window target are y-up). Only the window shader pass sets 1
/// (`render_program_to_window`); every other pass writes 0. Hidden from the
/// uniform table, so no params write reaches it.
pub(crate) const FLIP_Y_UNIFORM: &str = "iFlipY";

/// Uniforms the runtime owns and writes itself: left out of the uniform
/// table and refused as params, but still reflected (the pass needs their
/// locations).
const HIDDEN_UNIFORMS: &[&str] = &[FLIP_Y_UNIFORM];

// The runtime vertex stage: an attributeless fullscreen triangle. GLES 3.0
// exposes gl_VertexID, so the three covering vertices are computed in the
// shader with no vertex buffer. vUV is the 0..1 output coordinate with origin
// at the displayed top-left: in a texture FBO a fragment at the bottom of the
// framebuffer (clip y = -1) lands in texture memory row 0, which the renderer
// samples as the top, so vUV = p needs no flip there. The window (FBO 0) is
// y-up, so the window pass sets iFlipY to 1 and the same fragment body reads
// vUV top-left over the window too.
pub(crate) const VERTEX_SRC: &str = r"#version 300 es
uniform float iFlipY;
out vec2 vUV;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  vUV = vec2(p.x, mix(p.y, 1.0 - p.y, iFlipY));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

// The fragment contract header, prepended to a fragment body compiled with
// `header: true` (the call states it, the source is never sniffed), so the
// body can reference vUV/fragColor/iResolution directly.
// The header declares exactly what the runtime provides: anything the app
// drives (a time uniform, say) is the app's own declaration, like any other
// uniform, so forgetting to drive it is a compile error rather than a value
// silently stuck at 0. sampler2DShadow gets a default precision because ES
// 3.0 gives it NONE (unlike sampler2D's lowp), so a comparison-sampler
// uniform would otherwise fail to compile without a per-declaration
// qualifier - a trap, not a choice the app should have to make. The same
// holds for sampler3D and sampler2DArray (ES 3.0 defaults only sampler2D
// and samplerCube), so a volume binding compiles without a qualifier; the
// integer samplers stay the source's own, qualified at the declaration
// (`uniform highp usampler2D u`), as every integer-sampling source here
// already does.
const FRAGMENT_PREAMBLE: &str = r"#version 300 es
precision highp float;
precision highp sampler2DShadow;
precision highp sampler3D;
precision highp sampler2DArray;
in vec2 vUV;
out vec4 fragColor;
uniform vec2 iResolution;
";

// The stage headers, prepended under `header: true` like the one above. A
// pipeline's varyings are the user's own (the vertex shader declares `out`s
// matching the fragment's `in`s), so the pipeline fragment header declares
// no vUV. Attributes (`in` at vertex stage) are also the user's own; their
// locations are resolved by name against the declared attribute list.
const PIPELINE_VERTEX_PREAMBLE: &str = r"#version 300 es
precision highp float;
precision highp sampler2DShadow;
precision highp sampler3D;
precision highp sampler2DArray;
uniform vec2 iResolution;
";

const PIPELINE_FRAGMENT_PREAMBLE: &str = r"#version 300 es
precision highp float;
precision highp sampler2DShadow;
precision highp sampler3D;
precision highp sampler2DArray;
out vec4 fragColor;
uniform vec2 iResolution;
";

/// The two header mismatch messages, one wording on every compile entry
/// (flux prefixes the API name, the callers below the stage).
pub(crate) const HAS_VERSION_MESSAGE: &str = "this source has its own #version line: pass header: false";
pub(crate) const NEEDS_VERSION_MESSAGE: &str = "a complete source starts with #version 300 es, or pass header: true";

/// Whether the first directive of `src` is `#version`: the GLSL rule.
/// Leading whitespace, blank lines and comments (`//` to end of line, `/* */`)
/// are skipped; a `#` may be followed by spaces or tabs before the word.
/// Anything else first (a `#define`, a declaration, text, the end) is false,
/// and so is `#version` inside a comment or after another directive.
pub(crate) fn first_directive_is_version(src: &str) -> bool {
  let mut rest = src;
  loop {
    rest = rest.trim_start();
    if let Some(tail) = rest.strip_prefix("//") {
      rest = tail.find('\n').map(|i| &tail[i..]).unwrap_or("");
    } else if let Some(tail) = rest.strip_prefix("/*") {
      match tail.find("*/") {
        Some(i) => rest = &tail[i + "*/".len()..],
        None => return false,
      }
    } else {
      break;
    }
  }
  rest.strip_prefix('#').is_some_and(|tail| tail.trim_start_matches([' ', '\t']).starts_with("version"))
}

/// The source as compiled under the one header rule: with `header`,
/// `preamble` is prepended and a source whose first directive is `#version`
/// is refused (HAS_VERSION_MESSAGE); without it the source compiles as
/// written and one whose first directive is not `#version` is refused
/// (NEEDS_VERSION_MESSAGE). Never sniffed: the call states it.
pub(crate) fn apply_header(src: &str, preamble: &str, header: bool) -> Result<String, String> {
  check_header(src, header).map_err(str::to_string)?;
  Ok(if header { format!("{preamble}{src}") } else { src.to_string() })
}

/// The header rule alone (`apply_header` without the assembly): a pure text
/// check, which the async twins run on the UI thread so a mismatch throws
/// at the call like every other check the UI side can make.
pub(crate) fn check_header(src: &str, header: bool) -> Result<(), &'static str> {
  match (header, first_directive_is_version(src)) {
    (true, true) => Err(HAS_VERSION_MESSAGE),
    (false, false) => Err(NEEDS_VERSION_MESSAGE),
    _ => Ok(()),
  }
}

/// The stage header `compile_stage` prepends under `header: true`.
fn preamble_for(stage: ShaderStage) -> &'static str {
  match stage {
    ShaderStage::Vertex => PIPELINE_VERTEX_PREAMBLE,
    ShaderStage::Fragment => PIPELINE_FRAGMENT_PREAMBLE,
  }
}

// Issue a compile and read nothing: with GL_KHR_parallel_shader_compile
// the driver compiles off this thread, and any status read would wait for
// it, so the reads are the finish's (`read_shader`).
fn issue_shader(gl: &glow::Context, kind: u32, src: &str) -> Result<glow::Shader, String> {
  unsafe {
    let shader = gl.create_shader(kind).map_err(|e| format!("glCreateShader failed: {e}"))?;
    gl.shader_source(shader, src);
    gl.compile_shader(shader);
    Ok(shader)
  }
}

// An issued compile's outcome: the shader, or its log (the shader deleted).
// Blocks until the compile is done.
fn read_shader(gl: &glow::Context, shader: glow::Shader) -> Result<glow::Shader, String> {
  unsafe {
    if !gl.get_shader_compile_status(shader) {
      let log = gl.get_shader_info_log(shader);
      gl.delete_shader(shader);
      return Err(log);
    }
    Ok(shader)
  }
}

fn compile_shader(gl: &glow::Context, kind: u32, src: &str) -> Result<glow::Shader, String> {
  read_shader(gl, issue_shader(gl, kind, src)?)
}

// The compile error message: stage, the driver's log, an optional hint, then
// the compiled source numbered from 1. The driver locates an error by line
// into the string it compiled, which is the assembled one: preamble plus
// body, or a source composed from fragments that exists nowhere the author
// can read. Numbering that exact string, preamble included, makes the
// driver's line directly usable.
fn compile_failure(stage: &str, log: &str, hint: &str, src: &str) -> String {
  let width = src.lines().count().to_string().len();
  let numbered =
    src.lines().enumerate().map(|(i, line)| format!("{:>width$} | {line}", i + 1)).collect::<Vec<_>>().join("\n");
  format!("{stage} shader compile failed: {}{hint}\n{numbered}", log.trim_end())
}

/// Compile a single stage: the raw primitive under
/// `ShaderProgram::begin_from_stages`, under the header rule
/// (`apply_header`). Without `header` the source is complete
/// GLSL ES, declaring its own `#version`, precision, varyings and uniforms.
/// With `header` the stage-appropriate standard header is prepended -
/// explicitly, on request: `#version 300 es`, highp float precision, the
/// `iResolution` uniform, and for a fragment stage `out vec4 fragColor`. A
/// mismatch (a `#version` source with the header, or one without both) is
/// refused before GL sees it.
pub fn compile_stage(gl: &glow::Context, stage: ShaderStage, src: &str, header: bool) -> Result<CompiledStage, String> {
  finish_compile_stage(gl, begin_compile_stage(gl, stage, src, header)?)
}

/// A stage compile issued and not yet read (`begin_compile_stage`): the
/// shader, and what `finish_compile_stage` builds its message and its
/// `CompiledStage` from. Plain names: a pending stage dropped with its
/// context (a loss) leaves nothing to delete.
pub struct PendingStage {
  shader: glow::Shader,
  stage: ShaderStage,
  header: bool,
  /// The source as compiled, header included.
  source: String,
}

/// The issuing half of `compile_stage`: the header rule, then the compile,
/// with nothing read back. A header mismatch is the only error besides
/// GL refusing a shader object.
pub fn begin_compile_stage(
  gl: &glow::Context,
  stage: ShaderStage,
  src: &str,
  header: bool,
) -> Result<PendingStage, String> {
  let full = apply_header(src, preamble_for(stage), header).map_err(|e| format!("{} shader: {e}", stage.name()))?;
  let shader = issue_shader(gl, stage.gl_kind(), &full)?;
  Ok(PendingStage { shader, stage, header, source: full })
}

/// Whether a pending stage's compile is done, without waiting. Only where
/// the context lists GL_KHR_parallel_shader_compile
/// (`GpuLimits::parallel_shader_compile`); elsewhere the finish blocks.
pub fn stage_ready(gl: &glow::Context, pending: &PendingStage) -> bool {
  unsafe { gl.get_shader_completion_status(pending.shader) }
}

/// The reading half of `compile_stage`: the status, the log and the
/// declared names. Blocks until the compile is done.
pub fn finish_compile_stage(gl: &glow::Context, pending: PendingStage) -> Result<CompiledStage, String> {
  let PendingStage { shader, stage, header, source } = pending;
  let shader = read_shader(gl, shader).map_err(|log| {
    // A redefinition under the header is the source declaring a name the
    // header already declared (iResolution from a ported shader, mostly);
    // the GL log names the symbol but not where the other declaration is.
    // ANGLE says "redefinition", Mesa says "redeclared".
    let hint = if header && (log.contains("redefinition") || log.contains("redeclared")) {
      " (declared by the standard header: remove your declaration, or drop header: true)"
    } else {
      ""
    };
    compile_failure(stage.name(), &log, hint, &source)
  })?;
  Ok(CompiledStage { shader, declared: declared_uniform_names(&source), stage, source })
}

impl PendingStage {
  /// The same compile issued again on the current context: a context loss
  /// while the job was parked (okf/done/gpu-context-loss.md).
  pub fn restart(&self, gl: &glow::Context) -> Result<PendingStage, String> {
    let shader = issue_shader(gl, self.stage.gl_kind(), &self.source)?;
    Ok(PendingStage { shader, stage: self.stage, header: self.header, source: self.source.clone() })
  }
}

/// A compiled stage with the uniform names its source declares, kept so a
/// program linked from raw stages can tell declared-but-inactive uniforms
/// from never-declared ones (`linkProgram` no longer sees sources), and the
/// source as compiled (header included), so the stage can be compiled again
/// on a new context after a context loss (see `recompile`).
pub struct CompiledStage {
  pub shader: glow::Shader,
  pub declared: Vec<String>,
  pub stage: ShaderStage,
  pub source: String,
}

impl CompiledStage {
  /// The same stage compiled on the current context: the context-loss
  /// rebuild (okf/done/gpu-context-loss.md). The source compiled once, so a
  /// failure here is the new context refusing what the old one took.
  pub fn recompile(&self, gl: &glow::Context) -> Result<CompiledStage, String> {
    let shader = compile_shader(gl, self.stage.gl_kind(), &self.source)
      .map_err(|log| compile_failure(self.stage.name(), &log, "", &self.source))?;
    Ok(CompiledStage { shader, declared: self.declared.clone(), stage: self.stage, source: self.source.clone() })
  }
}

/// The uniform names a GLSL source declares, by text scan: comments are
/// stripped, then every `uniform <type> a, b[N];` statement contributes its
/// declarator names (array suffix dropped). GL reflection only reports
/// ACTIVE uniforms, so this is the second tier that lets a declared uniform
/// the compiler optimized out warn instead of throw when written. Accepted
/// misses - names behind macros or `#if`, block members - only matter when
/// the uniform is also inactive, where a warn-level miss is tolerable.
pub fn declared_uniform_names(src: &str) -> Vec<String> {
  let text = strip_comments(src);
  let mut names = Vec::new();
  for stmt in text.split(';') {
    let mut words = stmt.split_whitespace();
    // Skip qualifiers ahead of `uniform` (layout(...), precision), then the
    // type; everything after is the declarator list.
    let Some(_) = words.by_ref().find(|w| *w == "uniform") else { continue };
    let Some(ty) = words.next() else { continue };
    // An interface block (`uniform Block { ... }`) declares members, not a
    // named uniform; skip it.
    if ty == "{" || ty.contains('{') || stmt.contains('{') {
      continue;
    }
    let rest: String = words.collect::<Vec<_>>().join(" ");
    for decl in rest.split(',') {
      let name: String = decl.trim().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
      if !name.is_empty() && !names.contains(&name) {
        names.push(name);
      }
    }
  }
  names
}

/// Whether `src` (a vertex stage) reads `gl_InstanceID`: the token as a
/// whole identifier, outside comments. Decides the slicing axis of the
/// draws over the program (gl::slicing); a mention in a comment does not
/// count, a read inside dead code does (conservative: vertex slicing).
pub fn reads_instance_id(src: &str) -> bool {
  let text = strip_comments(src);
  let token = "gl_InstanceID";
  let bytes = text.as_bytes();
  let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
  text.match_indices(token).any(|(i, _)| {
    let before = i.checked_sub(1).map(|j| bytes[j]);
    let after = bytes.get(i + token.len()).copied();
    !before.is_some_and(ident) && !after.is_some_and(ident)
  })
}

fn strip_comments(src: &str) -> String {
  let mut out = String::with_capacity(src.len());
  let mut rest = src;
  while !rest.is_empty() {
    if let Some(tail) = rest.strip_prefix("//") {
      rest = tail.find('\n').map(|i| &tail[i..]).unwrap_or("");
    } else if let Some(tail) = rest.strip_prefix("/*") {
      rest = tail.find("*/").map(|i| &tail[i + 2..]).unwrap_or("");
      out.push(' ');
    } else {
      let mut chars = rest.chars();
      out.push(chars.next().expect("rest is non-empty"));
      rest = chars.as_str();
    }
  }
  out
}

/// Delete a compiled stage. Safe right after linking: a linked program keeps
/// its own compiled copies, per GL semantics.
pub fn delete_stage(gl: &glow::Context, shader: glow::Shader) {
  unsafe { gl.delete_shader(shader) };
}

/// A program link issued and not yet read (`ShaderProgram::begin_*`): the
/// program, its two stages (see `LinkStages`), and what the finish builds
/// the `ShaderProgram` from. Plain names: a pending program dropped with its
/// context (a loss) leaves nothing to delete.
pub struct PendingProgram {
  program: glow::Program,
  stages: LinkStages,
  sources: ProgramSources,
  declared: Vec<String>,
  runtime_vertex: bool,
}

/// The two stages (vertex, fragment) attached to a pending program, as the
/// finish treats them.
enum LinkStages {
  /// Compiled for this program from its sources: their statuses are read
  /// at the finish, then they are deleted.
  Own(glow::Shader, glow::Shader),
  /// Registered stages (`begin_from_stages`), their caller's: detached at
  /// the finish, after the link status is read. Detaching any earlier
  /// waits for the link on some drivers (ANGLE resolves the link first),
  /// which would block the issuing thread for the whole link.
  Registered(glow::Shader, glow::Shader),
}

impl PendingProgram {
  // Issue both compiles and the link back to back from complete sources,
  // reading nothing: GL_KHR_parallel_shader_compile lets the program be
  // polled alone while its stages still compile.
  fn issue(gl: &glow::Context, sources: ProgramSources, runtime_vertex: bool) -> Result<PendingProgram, String> {
    let vs = issue_shader(gl, glow::VERTEX_SHADER, &sources.vertex)?;
    let fs = match issue_shader(gl, glow::FRAGMENT_SHADER, &sources.fragment) {
      Ok(fs) => fs,
      Err(e) => {
        unsafe { gl.delete_shader(vs) };
        return Err(e);
      }
    };
    let program = unsafe {
      match gl.create_program() {
        Ok(program) => program,
        Err(e) => {
          gl.delete_shader(vs);
          gl.delete_shader(fs);
          return Err(format!("glCreateProgram failed: {e}"));
        }
      }
    };
    unsafe {
      gl.attach_shader(program, vs);
      gl.attach_shader(program, fs);
      gl.link_program(program);
    }
    let mut declared = declared_uniform_names(&sources.vertex);
    declared.extend(declared_uniform_names(&sources.fragment));
    Ok(PendingProgram { program, stages: LinkStages::Own(vs, fs), sources, declared, runtime_vertex })
  }

  /// The same link issued again on the current context from its sources: a
  /// context loss while the job was parked. A link from compiled stages is
  /// issued again from their sources, as a recovered program is
  /// (`ShaderProgram::relink`).
  pub fn restart(&self, gl: &glow::Context) -> Result<PendingProgram, String> {
    PendingProgram::issue(gl, self.sources.clone(), self.runtime_vertex)
  }
}

/// A compiled and linked GL program with its reflected uniform locations: the
/// compile half of what used to be fused into ShaderTexture. One program can
/// back many targets (the ordinary GL shape); targets hold it by Rc, so it
/// stays alive - and its GL name stays valid - until the last user is gone,
/// whichever destruction order the app picks. Owned by the raster thread:
/// registered programs live in its registry, a fused createShaderTexture's
/// program is held only by its target.
pub struct ShaderProgram {
  pub(super) program: glow::Program,
  /// Active uniform name -> (location, typed slot), reflected once at link
  /// time. JS params are matched to locations by name and dispatched by the
  /// slot (element kind + array size); iResolution is filled from the target
  /// size at render. Array uniforms are keyed by their bare name (GL's
  /// reported `[0]` suffix is stripped).
  uniforms: HashMap<String, (glow::UniformLocation, crate::gpu::vocab::UniformSlot)>,
  /// Uniform names declared in the sources but absent from `uniforms`: the
  /// compiler optimized them out. Writes to these are accepted and skipped
  /// (warned at the call site) rather than rejected as unknown names.
  inactive: HashSet<String>,
  /// Active vertex attributes (name, format), reflected at link time. Empty
  /// for a program over the runtime vertex stage (it reads gl_VertexID).
  attributes: crate::gpu::vocab::AttributeTable,
  /// Whether the vertex stage is the runtime's covering triangle
  /// (`new_fragment`): such a program reads the hidden orientation uniform
  /// (FLIP_Y_UNIFORM), which every fullscreen pass writes. Otherwise an
  /// ordinary program in every respect: attributeless, pipeline-kind.
  runtime_vertex: bool,
  /// Free-form debug name from the create (WebGPU's label), for the resource
  /// inventory. None on the fused paths, whose anonymous program is covered
  /// by its target's label.
  label: Option<String>,
  /// The two sources as compiled (header included), so the
  /// program can be linked again on a new context after a context loss
  /// (`relink`). Text only: the cost is the source, never a second copy of
  /// anything GL holds.
  sources: ProgramSources,
  /// Whether the vertex stage reads `gl_InstanceID` (a token scan of the
  /// source with its comments stripped): such a stage cannot be issued in
  /// instance slices, since the id restarts at 0 in each (gl::slicing).
  reads_instance_id: bool,
}

/// A program's sources as compiled: what `ShaderProgram::relink` compiles
/// again on a new context.
#[derive(Clone)]
pub struct ProgramSources {
  pub vertex: String,
  pub fragment: String,
}

impl ShaderProgram {
  /// Compile a fragment body under the fragment contract and link it with
  /// the runtime vertex stage (the covering triangle): an ordinary,
  /// attributeless program. `header` prepends the fragment contract header
  /// (`apply_header`).
  pub fn new_fragment(gl: &glow::Context, fragment_src: &str, header: bool) -> Result<Self, String> {
    Self::finish(gl, Self::begin_fragment(gl, fragment_src, header)?)
  }

  /// The issuing half of `new_fragment`: the header rule, then both
  /// compiles and the link, with nothing read back.
  pub fn begin_fragment(gl: &glow::Context, fragment_src: &str, header: bool) -> Result<PendingProgram, String> {
    let fragment_full =
      apply_header(fragment_src, FRAGMENT_PREAMBLE, header).map_err(|e| format!("fragment shader: {e}"))?;
    PendingProgram::issue(gl, ProgramSources { vertex: VERTEX_SRC.to_string(), fragment: fragment_full }, true)
  }

  /// Compile a vertex+fragment pipeline program, one `header` flag for both
  /// stages (`apply_header`). Attribute locations are resolved by name
  /// later, when a target's VAO is built against a concrete buffer layout.
  pub fn new_pipeline(gl: &glow::Context, vertex_src: &str, fragment_src: &str, header: bool) -> Result<Self, String> {
    Self::finish(gl, Self::begin_pipeline(gl, vertex_src, fragment_src, header)?)
  }

  /// The issuing half of `new_pipeline`.
  pub fn begin_pipeline(
    gl: &glow::Context,
    vertex_src: &str,
    fragment_src: &str,
    header: bool,
  ) -> Result<PendingProgram, String> {
    let vertex_full =
      apply_header(vertex_src, PIPELINE_VERTEX_PREAMBLE, header).map_err(|e| format!("vertex shader: {e}"))?;
    let fragment_full =
      apply_header(fragment_src, PIPELINE_FRAGMENT_PREAMBLE, header).map_err(|e| format!("fragment shader: {e}"))?;
    PendingProgram::issue(gl, ProgramSources { vertex: vertex_full, fragment: fragment_full }, false)
  }

  /// Link two already-compiled stages into a program (`finish` reads it):
  /// the raw path, no preamble anywhere. The stages stay owned by the
  /// caller (attach, link, and the detach at the finish), so they can back
  /// further links or be deleted independently. Nothing is read back here,
  /// and nothing detached: on some drivers a detach waits for the link.
  pub fn begin_from_stages(
    gl: &glow::Context,
    vertex: &CompiledStage,
    fragment: &CompiledStage,
  ) -> Result<PendingProgram, String> {
    let mut declared = vertex.declared.clone();
    declared.extend(fragment.declared.iter().cloned());
    let sources = ProgramSources { vertex: vertex.source.clone(), fragment: fragment.source.clone() };
    let (vertex, fragment) = (vertex.shader, fragment.shader);
    unsafe {
      let program = gl.create_program().map_err(|e| format!("glCreateProgram failed: {e}"))?;
      gl.attach_shader(program, vertex);
      gl.attach_shader(program, fragment);
      gl.link_program(program);
      Ok(PendingProgram {
        program,
        stages: LinkStages::Registered(vertex, fragment),
        sources,
        declared,
        runtime_vertex: false,
      })
    }
  }

  /// Whether a pending program's link (and the compiles it issued) is
  /// done, without waiting. Only where the context lists
  /// GL_KHR_parallel_shader_compile (`GpuLimits::parallel_shader_compile`);
  /// elsewhere the finish blocks.
  pub fn ready(gl: &glow::Context, pending: &PendingProgram) -> bool {
    unsafe { gl.get_program_completion_status(pending.program) }
  }

  /// The reading half of every create: the stages' statuses first, when
  /// the program compiled them, so a bad stage gets its own message (the
  /// vertex stage's before the fragment's), then the link status, then the
  /// reflection. Blocks until the link is done.
  pub fn finish(gl: &glow::Context, pending: PendingProgram) -> Result<Self, String> {
    let PendingProgram { program, stages, sources, declared, runtime_vertex } = pending;
    unsafe {
      let linked = match stages {
        LinkStages::Own(vs, fs) => {
          let failed = if !gl.get_shader_compile_status(vs) {
            Some(compile_failure("vertex", &gl.get_shader_info_log(vs), "", &sources.vertex))
          } else if !gl.get_shader_compile_status(fs) {
            Some(compile_failure("fragment", &gl.get_shader_info_log(fs), "", &sources.fragment))
          } else {
            None
          };
          // Once linked the program holds its own compiled copies; the
          // shaders can go.
          gl.delete_shader(vs);
          gl.delete_shader(fs);
          if let Some(message) = failed {
            gl.delete_program(program);
            return Err(message);
          }
          gl.get_program_link_status(program)
        }
        LinkStages::Registered(vs, fs) => {
          let linked = gl.get_program_link_status(program);
          gl.detach_shader(program, vs);
          gl.detach_shader(program, fs);
          linked
        }
      };
      if !linked {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(format!("program link failed: {log}"));
      }
    }
    let uniforms = reflect_uniforms(gl, program);
    let inactive = inactive_names(&uniforms, declared);
    // Attribute reflection skips the nameless entries a driver reports for
    // emulated gl_VertexID (gpu-driver-faults.md, ours: "Attribute
    // reflection lists two nameless FLOAT attributes"), so a program over
    // the runtime vertex stage has none.
    let attributes = match reflect_attributes(gl, program) {
      Ok(attributes) => attributes,
      Err(e) => {
        unsafe { gl.delete_program(program) };
        return Err(e);
      }
    };
    let reads_instance_id = reads_instance_id(&sources.vertex);
    Ok(ShaderProgram {
      program,
      uniforms,
      inactive,
      attributes,
      runtime_vertex,
      label: None,
      sources,
      reads_instance_id,
    })
  }

  /// The same program linked on the current context, from the sources as
  /// they compiled the first time: the context-loss rebuild
  /// (okf/done/gpu-context-loss.md). Uniform locations are reflected
  /// afresh (they are the new program's); the names, the inactive set, the
  /// kind and the label carry over. Every target that held the old program
  /// by Rc is rebuilt over the new one by the same pass.
  pub fn relink(&self, gl: &glow::Context) -> Result<ShaderProgram, String> {
    let pending = PendingProgram::issue(gl, self.sources.clone(), self.runtime_vertex)?;
    Ok(Self::finish(gl, pending)?.with_label(self.label.clone()))
  }

  /// Set the debug label (builder-style, right after construction).
  pub fn with_label(mut self, label: Option<String>) -> Self {
    self.label = label;
    self
  }

  pub fn label(&self) -> Option<&str> {
    self.label.as_deref()
  }

  /// Whether the vertex stage reads `gl_InstanceID` (see the field).
  pub fn reads_instance_id(&self) -> bool {
    self.reads_instance_id
  }

  /// Whether the vertex stage is the runtime's (see the field).
  pub fn runtime_vertex(&self) -> bool {
    self.runtime_vertex
  }

  /// The active vertex attributes (name, format) in GL's reported order.
  pub fn attribute_table(&self) -> crate::gpu::vocab::AttributeTable {
    self.attributes.clone()
  }

  /// The active uniforms as a plain-data table (name -> slot), for the
  /// UI-side mirror and call-site validation (see `vocab::UniformTable`),
  /// plus an `Inactive` slot per declared-but-optimized-out name. The
  /// runtime's own uniforms (HIDDEN_UNIFORMS) are left out.
  pub fn uniform_table(&self) -> crate::gpu::vocab::UniformTable {
    let inactive = self.inactive.iter().map(|name| {
      (name.clone(), crate::gpu::vocab::UniformSlot { kind: crate::gpu::vocab::UniformKind::Inactive, count: 1 })
    });
    self
      .uniforms
      .iter()
      .map(|(name, (_, slot))| (name.clone(), *slot))
      .chain(inactive)
      .filter(|(name, _)| !HIDDEN_UNIFORMS.contains(&name.as_str()))
      .collect()
  }

  /// Whether `name` may be written: active, or declared but inactive (the
  /// write is then skipped at apply time). The runtime's own uniforms
  /// (HIDDEN_UNIFORMS) never are.
  pub fn accepts_uniform(&self, name: &str) -> bool {
    !HIDDEN_UNIFORMS.contains(&name) && (self.is_active(name) || self.inactive.contains(name))
  }

  /// Whether `name` is an active uniform: one the linked program has a
  /// location for, so a write reaches it (and a sampler binding takes a
  /// texture unit).
  pub fn is_active(&self, name: &str) -> bool {
    self.uniforms.contains_key(name)
  }

  /// An active uniform's location and typed slot, for the apply path.
  pub(super) fn uniform(&self, name: &str) -> Option<&(glow::UniformLocation, crate::gpu::vocab::UniformSlot)> {
    self.uniforms.get(name)
  }

  /// An active uniform's reflected kind - how the binding resolver tells a
  /// comparison sampler (sampler2DShadow) from a plain one.
  pub(crate) fn uniform_kind(&self, name: &str) -> Option<crate::gpu::vocab::UniformKind> {
    self.uniforms.get(name).map(|(_, slot)| slot.kind)
  }

  pub(crate) fn delete(self, gl: &glow::Context) {
    unsafe { gl.delete_program(self.program) };
  }
}

/// Reflect active uniforms so JS params can be matched to locations by name
/// and dispatched by the declared GL type and array size. GL reports an
/// array uniform as `name[0]` with the element type and its size; the entry
/// is keyed by the bare name (suffix stripped), and the location - queried
/// with the reported name, so it is element 0's - takes the whole flat array
/// through the `v` dispatch forms.
fn reflect_uniforms(
  gl: &glow::Context,
  program: glow::Program,
) -> HashMap<String, (glow::UniformLocation, crate::gpu::vocab::UniformSlot)> {
  let mut uniforms = HashMap::new();
  unsafe {
    let count = gl.get_active_uniforms(program);
    for i in 0..count {
      if let Some(u) = gl.get_active_uniform(program, i) {
        if let Some(loc) = gl.get_uniform_location(program, &u.name) {
          let name = u.name.strip_suffix("[0]").unwrap_or(&u.name).to_string();
          let slot = crate::gpu::vocab::UniformSlot {
            kind: crate::gpu::vocab::UniformKind::from_gl(u.utype),
            count: u.size.max(1) as usize,
          };
          uniforms.insert(name, (loc, slot));
        }
      }
    }
  }
  uniforms
}

/// Reflect active vertex attributes. The compiler drops unused `in`s, so
/// this is exactly the set a pipeline layout must feed. Built-in inputs
/// (gl_VertexID, gl_InstanceID) are not reported by GL by the spec, but a
/// driver that emulates them through hidden attributes lists those too:
/// Adreno 610 (OpenGL ES 3.2 V@0502) reports two nameless FLOAT attributes
/// for a program reading gl_VertexID under instancing. Nothing a layout
/// feeds by name can be nameless or `gl_`-prefixed, so both are skipped. A
/// type no layout can express (a matrix attribute) is an error here, at
/// link, rather than a silent mis-bind at draw.
fn reflect_attributes(gl: &glow::Context, program: glow::Program) -> Result<crate::gpu::vocab::AttributeTable, String> {
  let mut attributes = Vec::new();
  unsafe {
    let count = gl.get_active_attributes(program);
    for i in 0..count {
      if let Some(a) = gl.get_active_attribute(program, i) {
        if a.name.is_empty() || a.name.starts_with("gl_") {
          continue;
        }
        let format = crate::gpu::vocab::AttrFormat::from_gl(a.atype).ok_or_else(|| {
          format!(
            "vertex attribute '{}' has type {:#x}, which no pipeline layout can feed (use a float, uint or int scalar or vector)",
            a.name, a.atype
          )
        })?;
        attributes.push((a.name, format));
      }
    }
  }
  Ok(attributes)
}

fn inactive_names(
  uniforms: &HashMap<String, (glow::UniformLocation, crate::gpu::vocab::UniformSlot)>,
  declared: Vec<String>,
) -> HashSet<String> {
  declared.into_iter().filter(|name| !uniforms.contains_key(name)).collect()
}

/// Drop a use of a shared program, deleting the GL program when this was the
/// last one. The raster thread is the only place program Rcs live, so
/// try_unwrap succeeding is exactly "no registry entry and no target still
/// holds it".
pub fn release_program(gl: &glow::Context, program: Rc<ShaderProgram>) {
  if let Ok(program) = Rc::try_unwrap(program) {
    program.delete(gl);
  }
}

/// A pipeline-kind program paired with the draw state its targets share: the
/// pipeline state object of every modern GPU API, minus anything per-target
/// (a target brings its own size, vertex buffer, clear color, and FBO). One
/// pipeline can back many targets; targets hold it by Rc, like programs, so
/// either destruction order is safe.
pub struct RenderPipeline {
  pub(super) program: Rc<ShaderProgram>,
  /// Registry id of the shared program this pipeline was created from; None
  /// for the fused create path, whose program is anonymous and dies with the
  /// pipeline.
  pub(super) program_id: Option<u64>,
  pub(super) desc: PipelineDesc,
  /// Free-form debug name from the create (WebGPU's label), for the resource
  /// inventory. None on the fused path.
  label: Option<String>,
  /// The attribute location of each attribute of each layout (None: the
  /// program does not read it), looked up once at the first draw that
  /// points the instance-step attributes by offset (a stand-in, a run of
  /// its host, an instance slice), never by name per draw.
  locations: std::cell::OnceCell<Vec<Vec<Option<u32>>>>,
}

impl RenderPipeline {
  /// Pair a linked program with draw state. Every attribute the program
  /// actually reads must have a home in one of the buffer layouts,
  /// with a format of the same component count: an uncovered one would
  /// bind nothing (GL feeds a constant and the draw shows garbage), and a
  /// count mismatch would feed a vec4 `in` from three components. The
  /// byte format itself is free (a unorm8x4 feeds a vec4 like a float32x4
  /// does); the layouts' own consistency (unique names, offsets within
  /// strides) is `validate_buffers`' UI-side check. On error the program Rc
  /// is handed back so the caller decides its fate.
  pub fn new(
    program: Rc<ShaderProgram>,
    program_id: Option<u64>,
    desc: PipelineDesc,
  ) -> Result<Self, (Rc<ShaderProgram>, String)> {
    let uncovered = program.attributes.iter().find_map(|(name, format)| {
      let found = desc.buffers.iter().flat_map(|b| b.attributes.iter()).find(|a| a.name == *name);
      match found {
        None => {
          Some(format!("program reads vertex attribute '{name}' ({}) which no buffer layout declares", format.name()))
        }
        Some(declared) => declared.format.feeds(name, *format).err(),
      }
    });
    if let Some(message) = uncovered {
      return Err((program, message));
    }
    Ok(RenderPipeline { program, program_id, desc, label: None, locations: std::cell::OnceCell::new() })
  }

  /// The attribute locations of the layouts (see `locations`).
  pub(super) fn locations(&self, gl: &glow::Context) -> &[Vec<Option<u32>>] {
    self.locations.get_or_init(|| {
      self
        .desc
        .buffers
        .iter()
        .map(|layout| {
          layout.attributes.iter().map(|a| unsafe { gl.get_attrib_location(self.program.program, &a.name) }).collect()
        })
        .collect()
    })
  }

  /// Set the debug label (builder-style, right after construction).
  pub fn with_label(mut self, label: Option<String>) -> Self {
    self.label = label;
    self
  }

  pub fn label(&self) -> Option<&str> {
    self.label.as_deref()
  }

  pub fn program_id(&self) -> Option<u64> {
    self.program_id
  }

  /// The same pipeline over `program`, linked on the current context: the
  /// context-loss rebuild of a registered pipeline, whose program is the
  /// registry's (rebuilt ahead of it, shared like before).
  pub fn rebuilt_over(&self, program: Rc<ShaderProgram>) -> Result<RenderPipeline, String> {
    RenderPipeline::new(program, self.program_id, self.desc.clone())
      .map(|p| p.with_label(self.label.clone()))
      .map_err(|(_, e)| e)
  }

  /// The same pipeline with its anonymous program linked again on the
  /// current context: the context-loss rebuild of a fused create's
  /// pipeline, which no registry shares.
  pub fn relink(&self, gl: &glow::Context) -> Result<RenderPipeline, String> {
    let program = Rc::new(self.program.relink(gl)?);
    self.rebuilt_over(program)
  }

  pub fn desc(&self) -> &PipelineDesc {
    &self.desc
  }

  /// The shared program's active uniforms (see `ShaderProgram::uniform_table`).
  pub fn uniform_table(&self) -> crate::gpu::vocab::UniformTable {
    self.program.uniform_table()
  }
}

/// Drop a use of a shared render pipeline, releasing its program use when
/// this was the last one (which in turn deletes the GL program once nothing
/// else holds it). The pipeline Rcs all live on the raster thread, like
/// program Rcs.
pub fn release_pipeline(gl: &glow::Context, pipeline: Rc<RenderPipeline>) {
  if let Ok(pipeline) = Rc::try_unwrap(pipeline) {
    release_program(gl, pipeline.program);
  }
}
