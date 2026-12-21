// plugins/js_error.rs: the error helpers as Rust callers see them, on what a
// script can hand them.

use rquickjs::{Context, Ctx, Runtime, Value};

use crate::plugins::js_error::{error_constructor, is_dom_exception, store_dom_exception, store_error_constructors};

fn with_ctx(f: impl FnOnce(&Ctx<'_>)) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    store_dom_exception(&ctx);
    store_error_constructors(&ctx);
    f(&ctx);
  });
}

#[test]
fn a_dom_exception_check_that_throws_answers_false_and_leaves_nothing_pending() {
  with_ctx(|ctx| {
    let hostile: Value = ctx
      .eval(r#"new Proxy({}, { getPrototypeOf() { throw new Error("trap") } })"#)
      .expect("a proxy whose getPrototypeOf throws");
    assert!(!is_dom_exception(ctx, &hostile));
    assert!(!ctx.has_exception(), "the trap's exception is cleared");
    let dom: Value = ctx.eval(r#"new DOMException("m", "AbortError")"#).expect("a DOMException");
    assert!(is_dom_exception(ctx, &dom));
    let error: Value = ctx.eval(r#"new Error("m")"#).expect("an Error");
    assert!(!is_dom_exception(ctx, &error));
  });
}

#[test]
fn only_the_ecmascript_errors_have_a_constructor_and_a_replaced_global_is_not_one() {
  with_ctx(|ctx| {
    ctx.eval::<(), _>("globalThis.RangeError = class {}").expect("replace a global");
    let range = error_constructor(ctx, "RangeError").expect("RangeError is one");
    let native: bool = ctx
      .eval::<rquickjs::Function, _>("(ctor) => new ctor('m') instanceof Error && ctor !== RangeError")
      .expect("a check")
      .call((range,))
      .expect("the check runs");
    assert!(native, "the constructor captured at setup");
    for name in ["WebSocket", "Object", "Function", "Proxy", "DOMException", "constructor", "__proto__"] {
      assert!(error_constructor(ctx, name).is_none(), "{name} is no ECMAScript error");
    }
  });
}
