// The `standIn` option of flux:gpu addDraw, marshalled (alloy checks the
// host and the layouts): its shape and its errors, through the plugin's
// own reader on a real engine context.

use rquickjs::{CatchResultExt, Context, Ctx, Object, Runtime};

use crate::alloy_plugins::gpu::collect_stand_in;

// Run `f` on the options object `source` evaluates to.
fn with_opts(source: &str, f: impl FnOnce(&Ctx<'_>, Option<Object<'_>>)) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let opts: Option<Object> = ctx.eval(source).expect("options evaluate");
    f(&ctx, opts);
  });
}

// The message a throwing read leaves on the context.
fn thrown(ctx: &Ctx<'_>, result: rquickjs::Result<Option<alloy::StandIn>>) -> String {
  let err = result.catch(ctx).expect_err("the read throws");
  err.to_string()
}

#[test]
fn a_stand_in_reads_its_host_and_record() {
  with_opts("({ standIn: { draw: 3, record: 7 } })", |ctx, opts| {
    let read = collect_stand_in(ctx, &opts, "addDraw").expect("reads");
    assert_eq!(read, Some(alloy::StandIn { draw: 3, record: 7 }));
  });
  for absent in ["({})", "({ standIn: undefined })", "({ standIn: null })", "undefined"] {
    with_opts(absent, |ctx, opts| {
      assert_eq!(collect_stand_in(ctx, &opts, "addDraw").expect("reads"), None, "{absent}");
    });
  }
}

#[test]
fn a_bad_stand_in_names_the_problem() {
  let cases = [
    ("({ standIn: 4 })", "standIn must be { draw, record }"),
    ("({ standIn: { draw: 1, record: -1 } })", "standIn.record must be an integer >= 0"),
    ("({ standIn: { draw: 1, record: 1.5 } })", "standIn.record must be an integer >= 0"),
    ("({ standIn: { record: 0 } })", "standIn.draw must be an integer >= 0"),
  ];
  for (source, needle) in cases {
    with_opts(source, |ctx, opts| {
      let message = thrown(ctx, collect_stand_in(ctx, &opts, "addDraw"));
      assert!(message.contains(needle), "{source}: {message}");
    });
  }
  // Only addDraw takes it: the single-draw creates have no host.
  with_opts("({ standIn: { draw: 1, record: 0 } })", |ctx, opts| {
    let message = thrown(ctx, collect_stand_in(ctx, &opts, "createShaderTarget"));
    assert!(message.contains("'standIn' is an addDraw option"), "{message}");
  });
}
