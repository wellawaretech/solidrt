// Optional arguments: bindings take `marshal::OptArg<T>` for optional params.
// JS wrappers forward their own optional parameter verbatim, so an explicit
// `undefined` (or `null`) must behave like an absent argument instead of
// failing conversion with "Error converting from js 'undefined' into type
// ..." (okf/done/binding-optional-arg-undefined.md).

use rquickjs::{CatchResultExt, Context, Ctx, Function, Object, Runtime};

use crate::plugins::marshal::OptArg;

fn with_probe_ctx(f: impl FnOnce(&Ctx<'_>)) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let obj_probe = Function::new(ctx.clone(), |opts: OptArg<Object<'_>>| -> String {
      match opts.0 {
        Some(o) => format!("object:{}", o.get::<_, i32>("n").unwrap_or(-1)),
        None => String::from("none"),
      }
    })
    .expect("object probe");
    let num_probe = Function::new(ctx.clone(), |code: OptArg<u16>| -> String {
      match code.0 {
        Some(n) => format!("num:{n}"),
        None => String::from("none"),
      }
    })
    .expect("number probe");
    let globals = ctx.globals();
    globals.set("objProbe", obj_probe).expect("set objProbe");
    globals.set("numProbe", num_probe).expect("set numProbe");
    f(&ctx);
  });
}

#[test]
fn optional_arg_accepts_absent_undefined_and_null() {
  with_probe_ctx(|ctx| {
    let objects: String = ctx
      .eval(r#"[objProbe(), objProbe(undefined), objProbe(null), objProbe({n: 7})].join(",")"#)
      .expect("object probe calls");
    assert_eq!(objects, "none,none,none,object:7");
    let numbers: String = ctx
      .eval(r#"[numProbe(), numProbe(undefined), numProbe(null), numProbe(1000)].join(",")"#)
      .expect("number probe calls");
    assert_eq!(numbers, "none,none,none,num:1000");
  });
}

#[test]
fn optional_arg_still_rejects_wrong_types() {
  with_probe_ctx(|ctx| {
    let err = ctx.eval::<String, _>("objProbe(5)").catch(ctx);
    assert!(err.is_err(), "a non-object argument must fail conversion");
    let err = ctx.eval::<String, _>("numProbe({})").catch(ctx);
    assert!(err.is_err(), "a non-number argument must fail conversion");
  });
}

// The buffer questions leave no exception pending: rquickjs answers `None`
// after QuickJS threw for the miss, and a stale exception is what the next
// dynamic import rejects with
// (okf/upstream/rquickjs-buffer-accessors-leave-exception.md).
#[test]
fn buffer_questions_leave_no_exception_pending() {
  use crate::plugins::marshal::{array_buffer_of, bytes, CopyBytes};
  use rquickjs::{TypedArray, Value};
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let eval = |source: &str| -> Value<'_> { ctx.eval(source).expect("eval") };
    for source in ["({})", "[1, 2]", "new Uint8Array(2)", "'text'", "42"] {
      assert!(array_buffer_of(&eval(source)).is_none(), "{source} is no ArrayBuffer");
      assert!(!ctx.has_exception(), "array_buffer_of({source}) left an exception pending");
    }
    assert!(array_buffer_of(&eval("new ArrayBuffer(2)")).is_some());
    let detached = eval("let b = new ArrayBuffer(4); b.transfer(); b");
    assert!(array_buffer_of(&detached).is_none(), "a detached buffer reads as none");
    assert!(!ctx.has_exception(), "array_buffer_of(detached) left an exception pending");
    // A detached buffer's bytes, through each read helper.
    let buffer = array_buffer_of(&eval("new ArrayBuffer(4)")).expect("an ArrayBuffer");
    let view = TypedArray::<u8>::from_value(eval("let w = new ArrayBuffer(4); let v = new Uint8Array(w, 1); v"))
      .expect("a view");
    let _: Value = ctx.eval("w.transfer()").expect("detach the view's buffer");
    assert!(bytes(&view).is_none(), "a view of a detached buffer has no bytes");
    assert!(!ctx.has_exception(), "bytes(view of detached) left an exception pending");
    assert!(view.copy_bytes().is_empty());
    assert!(!ctx.has_exception(), "copy_bytes(view of detached) left an exception pending");
    let detach: rquickjs::Function = ctx.eval("(b) => { b.transfer() }").expect("detach");
    detach.call::<_, ()>((buffer.clone(),)).expect("detach the buffer");
    assert!(bytes(&buffer).is_none(), "a detached buffer has no bytes");
    assert!(!ctx.has_exception(), "bytes(detached) left an exception pending");
    assert!(crate::plugins::marshal::bytes_of(&ctx, &buffer, "probe").catch(&ctx).is_err());
    assert!(!ctx.has_exception(), "bytes_of(detached) left an exception pending beyond its own throw");
  });
}

// `quiet` reads a failure as `None` and takes the exception it left.
#[test]
fn quiet_takes_the_exception_a_failure_left() {
  use crate::plugins::marshal::quiet;
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let object: Object = ctx.eval("({ get boom() { throw new Error('getter') }, fine: 3 })").expect("eval");
    assert_eq!(quiet(&ctx, object.get::<_, i32>("boom")), None);
    assert!(!ctx.has_exception(), "quiet left the getter's exception pending");
    assert_eq!(quiet(&ctx, object.get::<_, i32>("fine")), Some(3));
  });
}
