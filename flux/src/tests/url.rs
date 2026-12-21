// standards_plugins/url.rs: the globals install over a bare context, and
// `search_params_text` reads a URLSearchParams by its private brand, not by
// its shape.

use rquickjs::{CatchResultExt, Context, Ctx, Runtime, Value};

use crate::standards_plugins::url::{init_url, search_params_text};

fn with_url(f: impl FnOnce(&Ctx<'_>)) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    crate::standards_plugins::webidl::init_webidl(&ctx);
    init_url(&ctx);
    f(&ctx)
  });
}

fn text_of(ctx: &Ctx<'_>, source: &str) -> Option<String> {
  let value: Value = ctx.eval(source).catch(ctx).expect("evaluate the probe");
  search_params_text(ctx, &value).catch(ctx).expect("read the params text")
}

#[test]
fn a_url_search_params_gives_its_serialized_form() {
  with_url(|ctx| {
    assert_eq!(text_of(ctx, "new URLSearchParams({ q: 'a b', n: '1' })").as_deref(), Some("q=a+b&n=1"));
    assert_eq!(
      text_of(ctx, "let u = new URL('http://h/?x=1'); u.searchParams.append('y', '2'); u.searchParams").as_deref(),
      Some("x=1&y=2")
    );
  });
}

#[test]
fn anything_else_is_none() {
  with_url(|ctx| {
    assert_eq!(text_of(ctx, "'q=1'"), None, "a string");
    assert_eq!(text_of(ctx, "null"), None, "null");
    assert_eq!(text_of(ctx, "new URL('http://h/?q=1')"), None, "a URL");
    let look_alike = "Object.create(URLSearchParams.prototype, { toString: { value: () => 'q=1' } })";
    assert_eq!(text_of(ctx, look_alike), None, "an object with the prototype but no brand");
  });
}

#[test]
fn without_the_globals_it_is_an_error() {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let value = Value::new_null(ctx.clone());
    assert!(search_params_text(&ctx, &value).is_err());
  });
}
