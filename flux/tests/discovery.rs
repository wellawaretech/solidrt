mod common;

use std::time::Duration;

use common::LogSink;
use flux::discovery::{session, set_declared_types, set_record_only};
use flux::rquickjs::{Ctx, Function};
use flux::FluxEngine;
use ore::discovery::DiscoveryError;

// What the OS does to a service that is already announced: only an embedder
// can cause it in an engine off the network. `flux/tests/discovery.test.ts`
// has the rest of the module.

/// The most a script here takes; one that still runs is held by something.
const END_LIMIT: Duration = Duration::from_secs(10);

/// What the log of `source` holds, run in an engine off the network with
/// the verbs `osRename(from, to)` and `osEnd(why)`.
async fn run(source: &str) -> Vec<String> {
  let sink = LogSink::new();
  let engine = FluxEngine::builder()
    .logger(sink.logger())
    .plugin(|ctx: Ctx<'_>| {
      set_record_only(&ctx);
      set_declared_types(&ctx, vec!["_flux-test._tcp".to_string()]);
      let rename = |ctx: Ctx<'_>, from: String, to: String| {
        session(&ctx).expect("a discovery session").rename_local(&from, &to);
      };
      let end = |ctx: Ctx<'_>, why: String| {
        let error = match why.as_str() {
          "denied" => DiscoveryError::NotAllowed,
          "late" => DiscoveryError::TimedOut,
          "gone" => DiscoveryError::Unavailable,
          _ => DiscoveryError::Failed(why),
        };
        session(&ctx).expect("a discovery session").fail_local(error);
      };
      let globals = ctx.globals();
      globals.set("osRename", Function::new(ctx.clone(), rename).expect("create osRename")).expect("set osRename");
      globals.set("osEnd", Function::new(ctx.clone(), end).expect("create osEnd")).expect("set osEnd");
    })
    .build();
  let source = format!(
    r#"
    import {{ advertise, browse }} from "flux:discovery"
    let type = "_flux-test._tcp"
    let offer = {{ type, port: 4243, name: "Desk" }}
    {source}
    "#
  );
  tokio::time::timeout(END_LIMIT, engine.eval_source(&source)).await.expect("nothing holds the engine");
  let out = sink.captured();
  assert_eq!(out.errors(), "", "the script failed");
  out.lines_at(flux::LogLevel::Log).into_iter().map(str::to_string).collect()
}

#[tokio::test]
async fn a_rename_by_the_os_reaches_the_callback_the_name_and_a_browser() {
  let lines = run(
    r#"
    let advertisement = await advertise(offer)
    let removed = advertisement.onRename(() => console.log("a removed callback"))
    removed()
    let renamed = new Promise((resolve) => advertisement.onRename(resolve))
    osRename("Desk", "Desk (2)")
    console.log(await renamed)
    console.log(advertisement.name)
    console.log((await browse(type)).services.map((service) => service.name).join())
    await advertisement.close()
    "#,
  )
  .await;
  assert_eq!(lines, ["Desk (2)", "Desk (2)", "Desk (2)"]);
}

#[tokio::test]
async fn an_end_by_the_os_rejects_closed_and_throws_from_a_loop() {
  let lines = run(
    r#"
    for (let why of ["denied", "late", "gone", "broken"]) {
      let advertisement = await advertise(offer)
      let browser = await browse(type)
      let looped = (async () => {
        for await (let { kind } of browser) if (kind === "found") osEnd(why)
      })()
      console.log(await looped.catch((error) => error.name))
      console.log(await advertisement.closed.catch((error) => error.name))
      // The end stays the one of the OS.
      await advertisement.close()
      console.log(await advertisement.closed.catch((error) => error.name))
    }
    "#,
  )
  .await;
  let names = ["NotAllowedError", "TimeoutError", "NotSupportedError", "Error"];
  let expected: Vec<&str> = names.into_iter().flat_map(|name| [name; 3]).collect();
  assert_eq!(lines, expected);
}

#[tokio::test]
async fn on_rename_after_the_end_does_not_hold_the_engine() {
  let lines = run(
    r#"
    let advertisement = await advertise(offer)
    advertisement.onRename(() => {})
    await advertisement.close()
    let remove = advertisement.onRename(() => {})
    remove()
    advertisement.onRename(() => {})
    console.log("done")
    "#,
  )
  .await;
  assert_eq!(lines, ["done"]);
}

#[tokio::test]
async fn a_type_the_project_does_not_declare_is_refused() {
  let lines = run(
    r#"
    for (let call of [() => advertise({ ...offer, type: "_other._tcp" }), () => browse("_other._tcp")]) {
      let error = await call().catch((error) => error)
      console.log(error.name, error.message)
    }
    "#,
  )
  .await;
  assert_eq!(lines.len(), 2, "log: {lines:?}");
  for line in lines {
    assert!(line.starts_with("NotSupportedError"), "log: {line}");
    assert!(line.contains("_other._tcp") && line.ends_with("in solidrt.discovery (package.json)"), "log: {line}");
  }
}
