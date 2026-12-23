use rquickjs::function::MutFn;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promised;
use rquickjs::{Ctx, Exception, Function, Object, TypedArray, Value};
use std::rc::Rc;

use crate::pending::PendingOps;
use crate::plugins::marshal::{define_field, or_null, with_in_flight, with_standing, CopyBytes, OptArg};
use crate::plugins::value::Neutral;
use crate::standards_plugins::body::byte_stream_readable;
use crate::standards_plugins::streams::writable_to;
use forge::stream::ByteStream;
use forge::subprocess::{self, Child, CommandSpec, Spawned};

// flux:subprocess - spawn child processes and collect their output.
//
//   import { command } from "flux:subprocess"
//   let c = command("nmap", ["-sn", "192.168.1.0/24"])
//   let { code, success, stdout, stderr } = await c.output()
//
// Marshalling only: decode JS args into the engine-free `forge::subprocess`
// types, drive `CommandSpec`/`Child` methods, and encode results back to JS. The
// process machinery (buffered run, the spawn supervisor, stdin serialization)
// lives in `forge::subprocess`.
//
// The shape mirrors flux:fs: a lowercase `command(cmd, args?, opts?)` factory
// returns a reusable reference object, and async work hangs off it as methods.
// `output()` runs the child to completion and buffers stdout/stderr; `spawn()`
// returns a live child handle (stdout/stderr ReadableStreams, a stdin
// WritableStream, kill, status).
//
// Arguments are always passed as an array and never through a shell, so there is
// no per-platform shell or quoting to reason about (and no shell injection).
//
// opts: { cwd, env, stdin, timeoutMs, encoding, detached, group }
//   cwd       working directory for the child
//   env       object of extra env vars, added to / overriding the inherited env
//   stdin     string | Uint8Array written to the child's stdin, then closed
//   timeoutMs kill the child if it has not exited within this many ms
//   encoding  "buffer" -> stdout/stderr as Uint8Array; default utf8 strings
//   detached  spawn() only: the child outlives this engine and process (null
//             stdio, own process group, never killed on drop); its supervisor
//             runs on the process runtime so it is still reaped. stdin and
//             detached together is an error: there is no pipe to write, and
//             the first write to the spawned child's stdin stream errors.
//   group     the child heads a group of every process it starts (a process
//             group on Unix, a job object on Windows): kill(), timeoutMs and
//             the drop at a teardown end the group, and the exit ends what is
//             left (`leftover` on the status). Not with detached.

fn parse_spec<'js>(
  ctx: &Ctx<'js>,
  cmd: String,
  args: Option<Vec<String>>,
  opts: Option<Object<'js>>,
) -> rquickjs::Result<CommandSpec> {
  let mut spec = CommandSpec {
    cmd,
    args: args.unwrap_or_default(),
    cwd: None,
    env: Vec::new(),
    stdin: None,
    timeout_ms: None,
    as_bytes: false,
    detached: false,
    group: false,
  };
  if let Some(opts) = opts {
    if let Some(cwd) = opts.get::<_, Option<String>>("cwd")? {
      spec.cwd = Some(cwd);
    }
    if let Some(env) = opts.get::<_, Option<Object>>("env")? {
      for entry in env.props::<String, String>() {
        let (k, v) = entry?;
        spec.env.push((k, v));
      }
    }
    if let Some(stdin) = opts.get::<_, Option<Value>>("stdin")? {
      spec.stdin = Some(value_to_bytes(ctx, &stdin)?);
    }
    if let Some(ms) = opts.get::<_, Option<f64>>("timeoutMs")? {
      spec.timeout_ms = Some(ms.max(0.0) as u64);
    }
    if let Some(enc) = opts.get::<_, Option<String>>("encoding")? {
      spec.as_bytes = enc == "buffer";
    }
    if let Some(detached) = opts.get::<_, Option<bool>>("detached")? {
      spec.detached = detached;
    }
    if let Some(group) = opts.get::<_, Option<bool>>("group")? {
      spec.group = group;
    }
  }
  spec.check().map_err(|message| Exception::throw_message(ctx, message))?;
  Ok(spec)
}

fn value_to_bytes(ctx: &Ctx<'_>, value: &Value<'_>) -> rquickjs::Result<Vec<u8>> {
  if let Some(s) = value.as_string() {
    Ok(s.to_string()?.into_bytes())
  } else if let Ok(ta) = TypedArray::<u8>::from_value(value.clone()) {
    Ok(ta.copy_bytes())
  } else {
    Err(Exception::throw_message(ctx, "stdin must be a string or Uint8Array"))
  }
}

fn build_command<'js>(
  ctx: Ctx<'js>,
  cmd: String,
  args: OptArg<Vec<String>>,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Object<'js>> {
  let spec = Rc::new(parse_spec(&ctx, cmd, args.0, opts.0)?);

  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "cmd", spec.cmd.clone())?;
  define_field(&obj, "args", spec.args.clone())?;

  let output_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let spec = spec.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        let spec = spec.clone();
        Ok(with_in_flight(&ctx, "subprocess", async move { spec.run_output().await.map(|o| Neutral(o.into())) }))
      }
    }),
  )?;
  define_field(&obj, "output", output_fn)?;

  let spawn_fn = Function::new(
    ctx.clone(),
    object_builder({
      let spec = spec.clone();
      move |ctx| build_child(ctx, &spec)
    }),
  )?;
  define_field(&obj, "spawn", spawn_fn)?;

  Ok(obj)
}

// Coerces a capturing closure to the `for<'js>` HRTB that rquickjs needs to
// return a `'js`-bound Object. A capturing closure does not infer this on its
// own (Object is invariant over `'js`); a plain fn item like build_file does.
fn object_builder<F>(f: F) -> F
where
  F: for<'js> Fn(Ctx<'js>) -> rquickjs::Result<Object<'js>>,
{
  f
}

// Spawn the child (via the forge core) and build its JS handle: live
// stdout/stderr ReadableStreams, a stdin WritableStream, kill(), and status().
// spawn() is synchronous (the process is launched here); a failure to launch
// throws a clean Error. The supervisor and initial-stdin tasks are spawned here
// because spawning is host-specific.
// A read of a running child's output waits on the child: standing.
fn output_hold(pending: &PendingOps) -> impl Fn() -> crate::pending::Hold + 'static {
  let pending = pending.clone();
  move || pending.standing("subprocess output")
}

fn build_child<'js>(ctx: Ctx<'js>, spec: &Rc<CommandSpec>) -> rquickjs::Result<Object<'js>> {
  let Spawned { child, stdout, stderr, supervisor, initial_stdin } =
    spec.spawn().map_err(|m| Exception::throw_message(&ctx, &m))?;
  let pending = PendingOps::of(&ctx);

  // The handle is built before anything is started, so a failure building it
  // (an engine at its memory limit) starts nothing the script cannot stop:
  // the unstarted supervisor drops and kill-on-drop ends the child. A
  // detached child is never killed on drop, so its supervisor (which holds
  // nothing) is started either way below.
  let handle = child_handle(&ctx, &child, stdout, stderr, &pending);
  if handle.is_err() && !spec.detached {
    return handle;
  }

  // opts.stdin (if given) is written first; the pipe then stays open for further
  // writes. Work in flight until the write completes.
  if let Some(bytes) = initial_stdin {
    let child = child.clone();
    let hold = pending.in_flight("subprocess write");
    ctx.spawn(async move {
      let _ = child.write_stdin(bytes).await;
      drop(hold);
    });
  }

  // The supervisor owns the child and waits for exit (or a kill request),
  // publishing the status. A standing hold for the child's lifetime, so the
  // engine stays alive until it exits. A detached child is the opposite on
  // both counts: its supervisor runs on the process runtime, which outlives
  // this context (an engine rebuild drops every ctx.spawn task, and with it
  // a kill-on-drop child), and it holds nothing, so the engine may idle or
  // exit with the child still running.
  if spec.detached {
    tokio::spawn(supervisor.run());
  } else {
    let hold = pending.standing("subprocess");
    ctx.spawn(async move {
      supervisor.run().await;
      drop(hold);
    });
  }

  handle
}

// The child's JS handle over its pipes and status (see build_child).
fn child_handle<'js>(
  ctx: &Ctx<'js>,
  child: &Child,
  stdout: ByteStream,
  stderr: ByteStream,
  pending: &PendingOps,
) -> rquickjs::Result<Object<'js>> {
  // A detached child has null stdio; forge hands back empty streams for it, so
  // they iterate to nothing.
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "pid", child.pid())?;
  define_field(&obj, "group", or_null(ctx, child.group_kind())?)?;
  define_field(&obj, "stdout", byte_stream_readable(ctx, stdout, output_hold(pending))?)?;
  define_field(&obj, "stderr", byte_stream_readable(ctx, stderr, output_hold(pending))?)?;

  // stdin: a WritableStream over the child's stdin pipe. Writes serialize
  // behind the stdin lock (after the initial stdin, see build_child) and resolve once the
  // pipe took the bytes, so a pipe into a slow child sees backpressure;
  // closing or aborting the stream closes the pipe, so the child sees EOF.
  define_field(
    &obj,
    "stdin",
    writable_to(
      ctx,
      "Child.stdin",
      "subprocess write",
      {
        let child = child.clone();
        move |bytes| {
          let child = child.clone();
          Box::pin(async move { child.write_stdin(bytes).await })
        }
      },
      {
        let child = child.clone();
        move || {
          let child = child.clone();
          Box::pin(async move {
            child.end_stdin().await;
            Ok(())
          })
        }
      },
      {
        let child = child.clone();
        move |_reason| {
          let child = child.clone();
          Box::pin(async move {
            child.end_stdin().await;
            Ok(())
          })
        }
      },
    )?,
  )?;

  // kill(): request termination (portable; SIGKILL / TerminateProcess), of
  // the whole group for a grouped child.
  let kill_fn = Function::new(ctx.clone(), {
    let child = child.clone();
    move || {
      child.kill();
    }
  })?;
  define_field(&obj, "kill", kill_fn)?;

  // status() -> Promise<{ code, signal, success, leftover }>, resolves when
  // the child exits.
  let status_fn = Function::new(
    ctx.clone(),
    MutFn::from({
      let child = child.clone();
      move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
        let child = child.clone();
        Ok(with_standing(
          &ctx,
          "subprocess",
          async move { Ok::<Neutral, String>(Neutral(child.status().await.into())) },
        ))
      }
    }),
  )?;
  define_field(&obj, "status", status_fn)?;

  Ok(obj)
}

/// `which(cmd)`: the absolute path of `cmd` on PATH, or `null` when it is
/// not there (`forge::subprocess::which`).
fn which_impl(ctx: Ctx<'_>, cmd: String) -> rquickjs::Result<Value<'_>> {
  or_null(&ctx, subprocess::which(cmd))
}

pub struct SubprocessModule;

impl ModuleDef for SubprocessModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("command")?;
    decl.declare("which")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    let command_fn = Function::new(ctx.clone(), build_command)?;
    exports.export("command", command_fn)?;
    exports.export("which", Function::new(ctx.clone(), which_impl)?)?;
    Ok(())
  }
}
