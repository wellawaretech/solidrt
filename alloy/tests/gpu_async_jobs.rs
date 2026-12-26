//! The async twins of the compiling calls (the fused creates among them)
//! and of the texture read on the
//! real GL path (okf/done/gpu-async-compile-readback.md), under both job
//! paths: the
//! device's own (`GpuJobMode::Auto`, parked and polled where the driver
//! compiles in parallel) and the inline one (`GpuJobMode::Inline`, what a
//! driver without the extension takes), so CI covers both whatever Mesa
//! lists.
//!
//! Verified here, per path:
//!   - an async stage compile, link and fragment program resolve ids that
//!     feed a pipeline and a target, which draws what the sync spelling
//!     draws;
//!   - a fused shader texture and pipeline texture resolve targets that
//!     draw what the sync creates draw, and a paint shader resolves an id
//!     the registry holds;
//!   - a bad source, a failed link, a bad fragment body, a fused create
//!     with an unknown param and a bad paint shader complete with the sync
//!     form's message, word for word;
//!   - a header mismatch is refused at the call, before any job;
//!   - a read issued before a manual target's render does not see it, one
//!     issued after does and equals the sync read;
//!   - the completion requests a frame (the latch), and every job lands
//!     once;
//!   - every compile job takes the path its mode names, read off the
//!     raster thread's counts: parked on the Auto path where the driver
//!     compiles in parallel, finished at its command otherwise.
//!
//! And under `GpuJobMode::Held`: nothing completes while the jobs are
//! held, a stage, program, fused texture or paint shader destroyed while
//! its job is held is freed on completion, never registered (the raster
//! thread counts each result it freed), and a held read completes once
//! released.
//!
//! Run: cargo test -p alloy --test gpu_async_jobs

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alloy::renderer::ISize;
use alloy::{
  Context, DrawSpec, GpuJobDone, GpuJobLanded, GpuJobMode, ParamValue, PipelineDesc, PipelineSpec, SamplerState,
  ShaderStage, TargetSpec,
};

const W: u32 = 16;
const H: u32 = 16;

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

// How long a job may take to complete before the test fails: far past any
// compile, short enough that a job that never lands fails promptly.
const JOB_DEADLINE: Duration = Duration::from_secs(10);

// The wait between two deliveries while a job is outstanding.
const POLL: Duration = Duration::from_millis(2);

// The held jobs whose destroy is a raster command (a stage, two programs,
// a paint shader), each freed by the job itself.
const RASTER_MARKED_JOBS: u64 = 4;

// How long held jobs are watched for a completion that must not come: a
// few of the raster loop's bounded waits (16 ms each).
const HELD_WATCH: Duration = Duration::from_millis(100);

// A covering-triangle vertex stage under the stage header, writing vUV.
const COVER_VERTEX: &str = "out vec2 vUV;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  vUV = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

// A pipeline fragment stage under the stage header: asymmetric in both
// axes, so a flip shows.
const COVER_FRAGMENT: &str = "in vec2 vUV;
void main() { fragColor = vec4(vUV, 0.25, 1.0); }
";

// The same picture as a fragment body under the fragment contract.
const BODY: &str = "void main() { fragColor = vec4(vUV, 0.25, 1.0); }";

// A fragment stage that does not compile (an undeclared name).
const BAD_FRAGMENT: &str = "void main() { fragColor = vec4(missing, 1.0); }";

// A fragment stage that compiles but cannot link against COVER_VERTEX: it
// reads a varying the vertex stage never writes.
const UNLINKED_FRAGMENT: &str = "in vec2 vNowhere;
void main() { fragColor = vec4(vNowhere, 0.0, 1.0); }
";

// A complete source, refused under `header: true`.
const COMPLETE: &str = "#version 300 es
precision highp float;
out vec4 fragColor;
void main() { fragColor = vec4(1.0); }
";

// The header rule's message (gl::program), the contract the JS surface
// documents.
const HAS_VERSION: &str = "this source has its own #version line: pass header: false";

type Slot<T> = Rc<RefCell<Option<Result<T, String>>>>;

/// A job's callback writing its outcome into a slot the test reads.
fn slot<T: 'static>() -> (Slot<T>, GpuJobDone<T>) {
  let slot: Slot<T> = Rc::new(RefCell::new(None));
  let written = slot.clone();
  (slot, Box::new(move |result| *written.borrow_mut() = Some(result)))
}

/// The test's view of the jobs: the context and how many jobs landed.
struct Jobs {
  ctx: Arc<Context>,
  landed: Arc<AtomicUsize>,
  issued: usize,
}

impl Jobs {
  /// A job's `landed`, counted; called once per job the context accepted.
  fn landed(&mut self) -> GpuJobLanded {
    let landed = self.landed.clone();
    Box::new(move || {
      landed.fetch_add(1, Ordering::SeqCst);
    })
  }

  /// Note a job the context accepted (its `landed` must run once).
  fn issued<T>(&mut self, result: Result<T, String>, what: &str) -> T {
    let value = result.unwrap_or_else(|e| panic!("{what}: refused at the call: {e}"));
    self.issued += 1;
    value
  }

  /// Where the counts stand: the jobs the raster thread parked, and the
  /// jobs issued here.
  fn mark(&self) -> (u64, usize) {
    (self.ctx.test_gpu_job_counts().0, self.issued)
  }

  /// Every compile job issued (and delivered) since `mark` took the path
  /// `mode` names: parked on the Auto path where the driver compiles in
  /// parallel, finished at its command on the Inline path or without the
  /// extension.
  fn assert_path(&self, mode: GpuJobMode, mark: (u64, usize), what: &str) {
    let parked = self.ctx.test_gpu_job_counts().0 - mark.0;
    let issued = (self.issued - mark.1) as u64;
    let parks = mode == GpuJobMode::Auto && self.ctx.gpu_limits().parallel_shader_compile;
    assert_eq!(parked, if parks { issued } else { 0 }, "{mode:?}: {what} jobs parked");
  }

  /// Deliver until `slot` holds the job's outcome.
  fn wait<T>(&self, slot: &Slot<T>, what: &str) -> Result<T, String> {
    let start = Instant::now();
    loop {
      self.ctx.deliver_gpu_jobs();
      if let Some(result) = slot.borrow_mut().take() {
        return result;
      }
      assert!(start.elapsed() < JOB_DEADLINE, "{what}: no outcome within {JOB_DEADLINE:?}");
      std::thread::sleep(POLL);
    }
  }

  fn compile(&mut self, stage: ShaderStage, source: &str, header: bool, what: &str) -> Result<u64, String> {
    let (out, done) = slot();
    let landed = self.landed();
    let id = self.ctx.compile_shader_stage_async(stage, source, header, landed, done);
    let id = self.issued(id, what);
    let result = self.wait(&out, what);
    if let Ok(resolved) = &result {
      assert_eq!(*resolved, id, "{what}: the outcome names the reserved id");
    }
    result
  }

  fn link(&mut self, vertex: u64, fragment: u64, what: &str) -> Result<u64, String> {
    let (out, done) = slot();
    let landed = self.landed();
    let id = self.ctx.link_shader_program_async(vertex, fragment, None, landed, done);
    self.issued(id, what);
    self.wait(&out, what)
  }

  fn fragment_program(&mut self, source: &str, what: &str) -> Result<u64, String> {
    let (out, done) = slot();
    let landed = self.landed();
    let id = self.ctx.compile_fragment_program_async(source, true, None, landed, done);
    self.issued(id, what);
    self.wait(&out, what)
  }

  fn shader_texture(&mut self, source: &str, params: &[(String, ParamValue)], what: &str) -> Result<u64, String> {
    let (out, done) = slot();
    let landed = self.landed();
    let issued = self.ctx.create_shader_texture_async(
      W,
      H,
      source,
      true,
      params,
      &[],
      SamplerState::default(),
      None,
      landed,
      done,
    );
    self.issued(issued, what);
    self.wait(&out, what)
  }

  fn pipeline_texture(&mut self, fragment: &str, what: &str) -> Result<u64, String> {
    let (out, done) = slot();
    let landed = self.landed();
    let issued = self.ctx.create_pipeline_texture_async(cover_spec(fragment), landed, done);
    self.issued(issued, what);
    self.wait(&out, what)
  }

  fn paint_shader(&mut self, source: &str, what: &str) -> Result<u64, String> {
    let (out, done) = slot();
    let landed = self.landed();
    let issued = self.ctx.create_paint_shader_async(source, None, landed, done);
    self.issued(issued, what);
    self.wait(&out, what)
  }

  /// Issue a read of texture `id`; its outcome lands in the slot.
  fn read(&mut self, id: u64, what: &str) -> Slot<(u32, u32, Vec<u8>)> {
    let (out, done) = slot();
    let landed = self.landed();
    let issued = self.ctx.read_texture_async(id, landed, done);
    self.issued(issued, what);
    out
  }
}

fn target_spec() -> TargetSpec {
  TargetSpec {
    width: W,
    height: H,
    clear_color: [0.0; 4],
    sampler: SamplerState::default(),
    manual: false,
    load: false,
    samples: 1,
    label: None,
  }
}

/// What a program draws into a fresh target over an attributeless
/// pipeline (the covering triangle).
fn draw(ctx: &Context, program: u64) -> Vec<u8> {
  let pipeline = ctx.create_render_pipeline(program, PipelineDesc::default(), None).expect("pipeline over the program");
  let target =
    ctx.create_shader_target(pipeline, target_spec(), DrawSpec::default()).expect("target over the pipeline");
  ctx.read_texture_by_id(target).expect("target readback").2
}

/// An attributeless pipeline texture over the covering-triangle vertex
/// stage and `fragment`.
fn cover_spec(fragment: &str) -> PipelineSpec {
  PipelineSpec {
    vertex_src: COVER_VERTEX.to_string(),
    fragment_src: fragment.to_string(),
    header: true,
    pipeline: PipelineDesc::default(),
    target: target_spec(),
    entry: DrawSpec::default(),
  }
}

/// The fused twins on `mode`'s path.
fn fused_path(jobs: &mut Jobs, mode: GpuJobMode, reference: &[u8]) {
  let ctx = jobs.ctx.clone();
  ctx.test_gpu_job_mode(mode);
  let mark = jobs.mark();
  let texture = jobs.shader_texture(BODY, &[], "shader texture").expect("the shader texture compiles");
  assert_eq!(ctx.read_texture_by_id(texture).expect("readback").2, reference, "{mode:?}: the shader texture draws");
  let texture = jobs.pipeline_texture(COVER_FRAGMENT, "pipeline texture").expect("the pipeline texture compiles");
  assert_eq!(ctx.read_texture_by_id(texture).expect("readback").2, reference, "{mode:?}: the pipeline texture draws");
  println!("ok ({mode:?}): the fused twins resolve targets that draw");

  let unknown = [("uNope".to_string(), ParamValue::Scalar(1.0))];
  let sync = ctx
    .create_shader_texture(W, H, BODY, true, &unknown, &[], SamplerState::default(), None)
    .expect_err("an unknown param fails");
  let failed = jobs.shader_texture(BODY, &unknown, "unknown param").expect_err("an unknown param fails");
  assert_eq!(failed, sync, "{mode:?}: an unknown param completes with the sync message");
  let sync = ctx.create_pipeline_texture(cover_spec(BAD_FRAGMENT)).expect_err("the bad stage fails");
  let failed = jobs.pipeline_texture(BAD_FRAGMENT, "bad pipeline stage").expect_err("the bad stage fails");
  assert_eq!(failed, sync, "{mode:?}: a bad pipeline stage completes with the sync message");
  let (_, done) = slot::<u64>();
  let refused = ctx
    .create_shader_texture_async(W, H, COMPLETE, true, &[], &[], SamplerState::default(), None, jobs.landed(), done)
    .expect_err("a #version source under the header is refused");
  assert!(refused.contains("fragment shader:") && refused.contains(HAS_VERSION), "{refused}");
  jobs.assert_path(mode, mark, "fused create");
  println!("ok ({mode:?}): fused failures complete with the sync messages ({sync:.60}...)");
}

/// The paint shader twin on `mode`'s path.
fn paint_path(jobs: &mut Jobs, mode: GpuJobMode) {
  let ctx = jobs.ctx.clone();
  ctx.test_gpu_job_mode(mode);
  let mark = jobs.mark();
  let shader = jobs.paint_shader(BODY, "paint shader").expect("the paint shader links");
  let entry = ctx.paint_shaders.get(shader).expect("the paint shader is registered");
  let sync = ctx.create_paint_shader(BODY, None).expect("the sync paint shader");
  let sync_entry = ctx.paint_shaders.get(sync).expect("the sync paint shader is registered");
  assert_eq!(*entry.uniforms, *sync_entry.uniforms, "{mode:?}: the same uniform table as the sync form");
  let sync = ctx.create_paint_shader(BAD_FRAGMENT, None).expect_err("the bad paint shader fails");
  let failed = jobs.paint_shader(BAD_FRAGMENT, "bad paint shader").expect_err("the bad paint shader fails");
  assert_eq!(failed, sync, "{mode:?}: a bad paint shader completes with the sync message");
  let (_, done) = slot::<u64>();
  let refused = ctx.create_paint_shader_async(COMPLETE, None, jobs.landed(), done).expect_err("a #version source");
  assert!(refused.contains("#version"), "{refused}");
  jobs.assert_path(mode, mark, "paint shader");
  println!("ok ({mode:?}): the paint shader twin resolves a registered id; failures as the sync form ({sync:.60}...)");
}

/// A manual target over `program` (never rendered by the runtime, cleared
/// to transparent at its create).
fn manual_target(ctx: &Context, program: u64) -> u64 {
  let pipeline = ctx.create_render_pipeline(program, PipelineDesc::default(), None).expect("pipeline over the program");
  let spec = TargetSpec { manual: true, ..target_spec() };
  ctx.create_shader_target(pipeline, spec, DrawSpec::default()).expect("manual target over the pipeline")
}

/// The read's ordering on `mode`'s path: the pixels as of the call.
fn read_path(jobs: &mut Jobs, mode: GpuJobMode, program: u64, reference: &[u8]) {
  let ctx = jobs.ctx.clone();
  ctx.test_gpu_job_mode(mode);
  let target = manual_target(&ctx, program);
  let before = jobs.read(target, "read before the render");
  ctx.render_target(target, None, None).expect("render the manual target");
  let after = jobs.read(target, "read after the render");
  let (width, height, before) = jobs.wait(&before, "read before the render").expect("the read completes");
  assert_eq!((width, height), (W, H), "{mode:?}: the read names the texture's size");
  assert!(before.iter().all(|&b| b == 0), "{mode:?}: a read issued before the render does not see it");
  let (_, _, after) = jobs.wait(&after, "read after the render").expect("the read completes");
  assert_eq!(after, reference, "{mode:?}: a read issued after the render sees it");
  let (_, _, sync) = ctx.read_texture_by_id(target).expect("the sync read");
  assert_eq!(after, sync, "{mode:?}: the async read equals the sync read, rows in the same order");
  println!("ok ({mode:?}): a read sees what was issued before it, not after");
}

fn run_path(jobs: &mut Jobs, mode: GpuJobMode, reference: &[u8]) -> (u64, u64) {
  let ctx = jobs.ctx.clone();
  ctx.test_gpu_job_mode(mode);
  let mark = jobs.mark();

  // Stages and a link: the program draws the reference picture.
  let vertex = jobs.compile(ShaderStage::Vertex, COVER_VERTEX, true, "vertex stage").expect("vertex stage compiles");
  let fragment =
    jobs.compile(ShaderStage::Fragment, COVER_FRAGMENT, true, "fragment stage").expect("fragment stage compiles");
  let program = jobs.link(vertex, fragment, "link").expect("the stages link");
  assert_eq!(draw(&ctx, program), reference, "{mode:?}: the linked program draws the sync picture");
  println!("ok ({mode:?}): compile + link resolve a program that draws");

  // The fragment shorthand.
  let shorthand = jobs.fragment_program(BODY, "fragment program").expect("the body compiles");
  assert_eq!(draw(&ctx, shorthand), reference, "{mode:?}: the fragment program draws the sync picture");
  println!("ok ({mode:?}): the fragment program resolves a program that draws");

  // The failures complete with the sync form's message.
  let sync = ctx.compile_shader_stage(ShaderStage::Fragment, BAD_FRAGMENT, true).expect_err("the bad stage fails");
  let failed = jobs.compile(ShaderStage::Fragment, BAD_FRAGMENT, true, "bad stage").expect_err("the bad stage fails");
  assert_eq!(failed, sync, "{mode:?}: a bad stage completes with the sync message");
  let unlinked = ctx.compile_shader_stage(ShaderStage::Fragment, UNLINKED_FRAGMENT, true).expect("compiles alone");
  let sync = ctx.link_shader_program(vertex, unlinked, None).expect_err("the link fails");
  let failed = jobs.link(vertex, unlinked, "bad link").expect_err("the link fails");
  assert_eq!(failed, sync, "{mode:?}: a failed link completes with the sync message");
  let sync = ctx.compile_fragment_program(BAD_FRAGMENT, true, None).expect_err("the bad body fails");
  let failed = jobs.fragment_program(BAD_FRAGMENT, "bad body").expect_err("the bad body fails");
  assert_eq!(failed, sync, "{mode:?}: a bad fragment body completes with the sync message");
  println!("ok ({mode:?}): failures complete with the sync messages ({sync:.60}...)");

  // A header mismatch is refused at the call: no job, no landing.
  let (_, done) = slot::<u64>();
  let refused = ctx.compile_shader_stage_async(ShaderStage::Fragment, COMPLETE, true, jobs.landed(), done);
  let refused = refused.expect_err("a #version source under the header is refused");
  assert!(refused.contains("fragment shader:") && refused.contains(HAS_VERSION), "{refused}");
  println!("ok ({mode:?}): a header mismatch is refused at the call");
  jobs.assert_path(mode, mark, "compile and link");
  println!("ok ({mode:?}): every compile job took the path its mode names");
  (vertex, fragment)
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "gpu async jobs probe",
    ISize::new(W as i64, H as i64),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    println!("parallel shader compile: {}", ctx.gpu_limits().parallel_shader_compile);
    let latch = Arc::new(AtomicBool::new(false));
    ctx.set_frame_request_latch(latch.clone());
    let mut jobs = Jobs { ctx: ctx.clone(), landed: Arc::new(AtomicUsize::new(0)), issued: 0 };

    // The sync spelling's picture, the reference for every path.
    let program = ctx.compile_fragment_program(BODY, true, None).expect("the sync fragment program");
    let reference = draw(&ctx, program);

    let (vertex, fragment) = run_path(&mut jobs, GpuJobMode::Auto, &reference);
    assert!(latch.load(Ordering::Relaxed), "a completed job requests a frame");
    run_path(&mut jobs, GpuJobMode::Inline, &reference);
    read_path(&mut jobs, GpuJobMode::Auto, program, &reference);
    read_path(&mut jobs, GpuJobMode::Inline, program, &reference);
    fused_path(&mut jobs, GpuJobMode::Auto, &reference);
    fused_path(&mut jobs, GpuJobMode::Inline, &reference);
    paint_path(&mut jobs, GpuJobMode::Auto);
    paint_path(&mut jobs, GpuJobMode::Inline);
    let read_refused = ctx.read_texture_async(u64::MAX, jobs.landed(), slot().1).expect_err("an unknown id");
    assert_eq!(read_refused, format!("texture {} not found", u64::MAX));

    // Held: nothing completes; a destroy while held frees the result.
    ctx.test_gpu_job_mode(GpuJobMode::Held);
    let held_mark = jobs.mark();
    let (_, freed_before) = ctx.test_gpu_job_counts();
    let (stage_out, done) = slot();
    let landed = jobs.landed();
    let stage = ctx.compile_shader_stage_async(ShaderStage::Fragment, COVER_FRAGMENT, true, landed, done);
    let stage = jobs.issued(stage, "held stage");
    let (program_out, done) = slot();
    let landed = jobs.landed();
    let linked = jobs.issued(ctx.link_shader_program_async(vertex, fragment, None, landed, done), "held link");
    let (shorthand_out, done) = slot();
    let landed = jobs.landed();
    let shorthand = ctx.compile_fragment_program_async(BODY, true, None, landed, done);
    let shorthand = jobs.issued(shorthand, "held fragment program");
    let held_target = manual_target(&ctx, program);
    ctx.render_target(held_target, None, None).expect("render the manual target");
    let read_out = jobs.read(held_target, "held read");
    let (fused_out, done) = slot();
    let landed = jobs.landed();
    let fused =
      ctx.create_shader_texture_async(W, H, BODY, true, &[], &[], SamplerState::default(), None, landed, done);
    let fused = jobs.issued(fused, "held shader texture");
    let (paint_out, done) = slot();
    let landed = jobs.landed();
    let paint = jobs.issued(ctx.create_paint_shader_async(BODY, None, landed, done), "held paint shader");
    let watch = Instant::now();
    while watch.elapsed() < HELD_WATCH {
      ctx.deliver_gpu_jobs();
      std::thread::sleep(POLL);
    }
    assert!(!ctx.gpu_jobs_ready(), "nothing completes while held");
    assert!(stage_out.borrow().is_none() && program_out.borrow().is_none() && shorthand_out.borrow().is_none());
    assert!(read_out.borrow().is_none() && fused_out.borrow().is_none(), "a held read or create does not complete");
    assert!(ctx.has_pending_gpu_jobs(), "the held jobs are pending");
    ctx.destroy_shader_stage(stage);
    ctx.destroy_shader_program(linked);
    ctx.destroy_shader_program(shorthand);
    ctx.destroy_texture(fused);
    ctx.destroy_paint_shader(paint);
    ctx.test_gpu_job_mode(GpuJobMode::Auto);
    let destroyed = jobs.wait(&stage_out, "held stage").expect_err("a destroyed stage does not resolve");
    assert_eq!(destroyed, format!("shader {stage} was destroyed before its compile finished"));
    let destroyed = jobs.wait(&program_out, "held link").expect_err("a destroyed program does not resolve");
    assert_eq!(destroyed, format!("program {linked} was destroyed before its compile finished"));
    jobs.wait(&shorthand_out, "held fragment program").expect_err("a destroyed program does not resolve");
    let destroyed = jobs.wait(&fused_out, "held shader texture").expect_err("a destroyed texture does not resolve");
    assert_eq!(destroyed, format!("texture {fused} was destroyed before its compile finished"));
    let textures = ctx.gpu_resources().textures;
    assert!(!textures.iter().any(|t| t.id == Some(fused)), "a texture destroyed while held is destroyed on arrival");
    assert!(ctx.textures.get(fused).is_none(), "and never registered UI-side");
    let destroyed = jobs.wait(&paint_out, "held paint shader").expect_err("a destroyed paint shader does not resolve");
    assert_eq!(destroyed, format!("paint shader {paint} was destroyed before its compile finished"));
    assert!(ctx.paint_shaders.get(paint).is_none(), "a paint shader destroyed while held is never registered");
    assert!(!ctx.gpu_resources().paint_shaders.iter().any(|p| p.id == paint), "nor recorded on the raster thread");
    let (_, _, held_pixels) = jobs.wait(&read_out, "held read").expect("a released read completes");
    assert_eq!(held_pixels, reference, "a held read completes with the pixels of its call");
    let programs = ctx.gpu_resources().programs;
    assert!(
      !programs.iter().any(|p| p.id == linked || p.id == shorthand),
      "a program destroyed while held is never registered: {:?}",
      programs.iter().map(|p| p.id).collect::<Vec<_>>()
    );
    let refused = ctx.link_shader_program(stage, fragment, None).expect_err("the destroyed stage is gone");
    assert_eq!(refused, format!("shader {stage} not found"));
    // Raster side: every held job was parked, whatever the driver, and the
    // stage, the two programs and the paint shader were each freed there
    // (deleted, never registered). The texture is freed by the destroy its
    // delivery sends, not by its job.
    let (parked, freed) = ctx.test_gpu_job_counts();
    assert_eq!(parked - held_mark.0, (jobs.issued - held_mark.1) as u64, "every held job is parked");
    assert_eq!(freed - freed_before, RASTER_MARKED_JOBS, "the raster thread freed each destroyed result");
    assert!(!ctx.has_pending_gpu_jobs(), "every job delivered");
    println!("ok (Held): nothing completes while held; a destroy while held frees the result; a held read completes");

    assert_eq!(jobs.landed.load(Ordering::SeqCst), jobs.issued, "every accepted job lands once");
    println!("gpu async jobs: all checks passed ({} jobs)", jobs.issued);
  });
}
