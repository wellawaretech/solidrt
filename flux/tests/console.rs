#![cfg(feature = "compile")]

mod common;

use common::{run_source, LogSink};
use flux::{FluxEngine, LogKind, LogLevel, Timeline};
use std::sync::{Arc, Mutex};

// What the console prints, as the log sees it: the Console Standard's
// methods, its Formatter, and the printer's text form (Node's, which Deno
// follows), one row per case of (source, expected lines at the log level).

/// The lines `source` logged at `level`.
async fn lines(source: &str, level: LogLevel) -> Vec<String> {
  run_source(source).await.lines_at(level).into_iter().map(str::to_string).collect()
}

/// Each case's source logs one line at "log"; the line is the expected one.
const PRINTED: &[(&str, &str)] = &[
  ("console.log('hello')", "hello"),
  ("console.log('a', 'b', 'c')", "a b c"),
  ("console.log('count:', 42, true, null, undefined)", "count: 42 true null undefined"),
  ("console.log()", ""),
  ("console.log({ a: 1, b: 'x' })", "{ a: 1, b: \"x\" }"),
  ("console.log([1, 2, 3])", "[ 1, 2, 3 ]"),
  ("console.log([])", "[]"),
  ("console.log({})", "{}"),
  ("console.log(new Map([['a', 1]]))", "Map(1) { \"a\" => 1 }"),
  ("console.log(new Set([1, 'b']))", "Set(2) { 1, \"b\" }"),
  ("console.log(new Map())", "Map(0) {}"),
  ("let o = { name: 'o' }; o.self = o; console.log(o)", "<ref *1> { name: \"o\", self: [Circular *1] }"),
  ("console.log(NaN, Infinity, -Infinity, -0, 0)", "NaN Infinity -Infinity -0 0"),
  ("console.log(10n, [10n])", "10n [ 10n ]"),
  ("console.log(Symbol('s'), [Symbol()])", "Symbol(s) [ Symbol() ]"),
  (
    "console.log(function foo() {}, () => {}, async function bar() {})",
    "[Function: foo] [Function (anonymous)] [AsyncFunction: bar]",
  ),
  ("console.log(class A {}, class B extends Array {})", "[class A] [class B extends Array]"),
  // Classes of the per-engine sources: their bytecode keeps the source text
  // `Function.prototype.toString` returns.
  ("console.log(AbortController, EventTarget)", "[class AbortController] [class EventTarget]"),
  ("class P { constructor() { this.x = 1 } }; console.log(new P())", "P { x: 1 }"),
  ("class Q {}; console.log(new Q())", "Q {}"),
  ("let n = 0; console.log({ get g() { n++; return 1 }, set s(v) {} }, n)", "{ g: [Getter], s: [Setter] } 0"),
  ("console.log({ a: { b: { c: { d: { e: { f: 1 } } } } } })", "{ a: { b: { c: { d: { e: [Object] } } } } }"),
  ("console.log([[[[[[1]]]]]])", "[ [ [ [ [ [Array] ] ] ] ] ]"),
  ("console.log([, 1, , , 2])", "[ <1 empty item>, 1, <2 empty items>, 2 ]"),
  ("console.log(new Uint8Array([1, 2]))", "Uint8Array(2) [ 1, 2 ]"),
  ("console.log(new Date(0))", "1970-01-01T00:00:00.000Z"),
  ("console.log(/a+/g)", "/a+/g"),
  ("console.log(Object.create(null))", "[Object: null prototype] {}"),
  ("console.log({ 'a-b': 1, [Symbol('k')]: 2 })", "{ \"a-b\": 1, [Symbol(k)]: 2 }"),
  ("console.log(new WeakMap())", "WeakMap { <items unknown> }"),
  ("console.log(new Number(3), new String('s'))", "[Number: 3] [String: \"s\"]"),
  ("console.log(['nested'], 'top')", "[ \"nested\" ] top"),
  // The Formatter.
  ("console.log('%s is %d years', 'Ann', 42.9)", "Ann is 42 years"),
  ("console.log('%i|%f|%s', '7.5x', '2.5', 10n)", "7|2.5|10n"),
  ("console.log('%o and %O', 'str', { a: 1 })", "\"str\" and { a: 1 }"),
  ("console.log('%c styled', 'color: red')", " styled"),
  ("console.log('100%% %s', 'sure')", "100% sure"),
  ("console.log('%s', 'a', 'b', { c: 1 })", "a b { c: 1 }"),
  ("console.log('%d')", "%d"),
  ("console.log('%s', { toString() { return 'custom' } })", "custom"),
  ("console.log('%x', 1)", "%x 1"),
  // count, the label only of a timer.
  (
    "console.count(); console.count(); console.count('x'); console.countReset(); console.count()",
    "default: 1\ndefault: 2\nx: 1\ndefault: 1",
  ),
  ("console.dir({ s: 'x' }, { depth: 0 }); console.dir('q')", "{ s: \"x\" }\n\"q\""),
];

#[tokio::test]
async fn each_case_prints_its_line() {
  for (source, expected) in PRINTED {
    let got = lines(source, LogLevel::Log).await.join("\n");
    assert_eq!(&got, expected, "source: {source}");
  }
}

#[tokio::test]
async fn levels_of_the_methods() {
  let out = run_source(
    "console.info('i'); console.debug('d'); console.warn('w'); console.error('e'); console.trace('t'); console.assert(true, 'quiet'); console.assert(false, 'loud %s', 'x')",
  )
  .await;
  let log = out.lines_at(LogLevel::Log);
  assert_eq!(log[0], "i");
  assert!(log[1].starts_with("Trace: t\n"), "trace has its stack: {:?}", log[1]);
  assert!(!log[1].contains("flux:console"), "no frame of the console itself: {:?}", log[1]);
  assert_eq!(out.lines_at(LogLevel::Debug), vec!["d"]);
  assert_eq!(out.lines_at(LogLevel::Warn), vec!["w"]);
  assert_eq!(out.lines_at(LogLevel::Error), vec!["e", "Assertion failed: loud x"]);
}

// A trace is filed at "log" and carries its kind, so a host can print it
// apart (the flux binary on stderr); every other line is of the plain kind.
#[tokio::test]
async fn a_trace_carries_its_kind() {
  let lines: Arc<Mutex<Vec<(LogLevel, LogKind, String)>>> = Arc::default();
  let sink = lines.clone();
  let engine = FluxEngine::builder()
    .logger_with_kind(move |level, kind, msg| sink.lock().expect("log lock").push((level, kind, msg.to_string())))
    .build();
  engine.eval_source("console.log('l'); console.trace('t'); console.error('e')").await;
  let lines = lines.lock().expect("log lock");
  let kinds: Vec<(LogLevel, LogKind)> = lines.iter().map(|(level, kind, _)| (*level, *kind)).collect();
  assert_eq!(
    kinds,
    [(LogLevel::Log, LogKind::Line), (LogLevel::Log, LogKind::Trace), (LogLevel::Error, LogKind::Line)]
  );
  assert!(lines[1].2.starts_with("Trace: t\n"), "the trace's text: {:?}", lines[1].2);
}

#[tokio::test]
async fn an_error_prints_its_name_message_stack_and_cause() {
  let errors = lines("console.error(new TypeError('bad'))", LogLevel::Error).await;
  assert!(errors[0].starts_with("TypeError: bad\n    at "), "{}", errors[0]);
  let nested = lines(
    "let e = new Error('outer', { cause: new RangeError('inner') }); e.code = 3; console.log({ e })",
    LogLevel::Log,
  )
  .await;
  let text = &nested[0];
  assert!(text.starts_with("{\n  e: Error: outer\n      at "), "{text}");
  assert!(text.contains("[cause]: RangeError: inner"), "{text}");
  assert!(text.contains("code: 3"), "{text}");
}

#[tokio::test]
async fn groups_indent_every_line() {
  let log = lines(
    "console.group('g'); console.log('a\\nb'); console.group(); console.log('c'); console.groupEnd(); console.groupEnd(); console.log('d')",
    LogLevel::Log,
  )
  .await;
  assert_eq!(log, vec!["g", "  a\n  b", "    c", "d"]);
}

#[tokio::test]
async fn timers_name_their_label() {
  let out =
    run_source("console.time('t'); console.timeLog('t', 'mid'); console.timeEnd('t'); console.timeEnd('t')").await;
  let log = out.lines_at(LogLevel::Log);
  assert!(log[0].starts_with("t: ") && log[0].ends_with("ms mid"), "{:?}", log[0]);
  assert!(log[1].starts_with("t: ") && log[1].ends_with("ms"), "{:?}", log[1]);
  assert_eq!(out.lines_at(LogLevel::Warn), vec!["Timer 't' does not exist"]);
}

/// A frame timeline that never moves, as a host that holds its frames
/// (paused, or stepped by a test) gives one.
const FROZEN_TIMELINE_MS: f64 = 1_000_000.0;
/// How long the probe below spins between `time` and `timeEnd`.
const SPIN_MS: f64 = 20.0;

#[tokio::test]
async fn timers_measure_real_time_not_the_frame_timeline() {
  let sink = LogSink::new();
  let engine = FluxEngine::builder().logger(sink.logger()).userdata(Timeline::new(|| FROZEN_TIMELINE_MS)).build();
  engine
    .eval_source(&format!(
      "console.time('t'); let start = performance.now(); while (performance.now() - start < {SPIN_MS}) {{}}; \
       console.timeEnd('t'); console.log(String(new Event('e').timeStamp))"
    ))
    .await;
  let out = sink.captured();
  let log = out.lines_at(LogLevel::Log);
  let elapsed: f64 = log[0]
    .strip_prefix("t: ")
    .and_then(|rest| rest.strip_suffix("ms"))
    .and_then(|ms| ms.parse().ok())
    .expect("a timer line");
  assert!(elapsed >= SPIN_MS, "console.time measures performance.now(): {:?}", log[0]);
  // Event.timeStamp stays on the frame timeline, on purpose.
  assert_eq!(log[1], FROZEN_TIMELINE_MS.to_string());
}

#[tokio::test]
async fn a_table_has_a_row_per_entry() {
  let log = lines("console.table([{ a: 1, b: 'Y' }, { a: 'Z' }])", LogLevel::Log).await;
  let expected = [
    "\u{250c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{252c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{252c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2510}",
    "\u{2502} (index) \u{2502} a   \u{2502} b   \u{2502}",
    "\u{251c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2524}",
    "\u{2502} 0       \u{2502} 1   \u{2502} \"Y\" \u{2502}",
    "\u{2502} 1       \u{2502} \"Z\" \u{2502}     \u{2502}",
    "\u{2514}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2534}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2534}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2518}",
  ];
  assert_eq!(log, vec![expected.join("\n")]);
}

#[tokio::test]
async fn a_long_object_breaks_into_a_line_per_entry() {
  let log = lines("console.log({ alpha: 'a'.repeat(30), beta: 'b'.repeat(30), gamma: 1 })", LogLevel::Log).await;
  let a = "a".repeat(30);
  let b = "b".repeat(30);
  assert_eq!(log, vec![format!("{{\n  alpha: \"{a}\",\n  beta: \"{b}\",\n  gamma: 1\n}}")]);
}

#[tokio::test]
async fn the_item_cap_counts_the_rest() {
  let log = lines("console.log(Array.from({ length: 103 }, () => 0))", LogLevel::Log).await;
  assert!(log[0].ends_with("0,\n  ... 3 more items\n]"), "{}", log[0]);
}

#[tokio::test]
async fn a_value_that_throws_while_read_does_not_throw() {
  let out = run_source(
    "let p = new Proxy({}, { ownKeys() { throw new Error('trap') }, get() { throw new Error('trap') } }); console.log(p); console.log('after')",
  )
  .await;
  // Not even its tag can be read (the trap throws there too): its type.
  assert_eq!(out.lines_at(LogLevel::Log), vec!["[object]", "after"]);
  assert!(!out.has_error(), "{}", out.errors());
}

#[tokio::test]
async fn a_class_prints_what_its_custom_inspect_method_returns() {
  let log = lines(
    r#"
      const KEY = Symbol.for("nodejs.util.inspect.custom")
      class Fields { #secret = 7; [KEY]() { return { secret: this.#secret } } }
      class Text { [KEY](depth, options, inspect) { return "Text<" + inspect([depth]) + ">" } }
      class Broken { visible = 1; [KEY]() { throw new Error("no") } }
      console.log(new Fields(), new Text(), new Broken())
    "#,
    LogLevel::Log,
  )
  .await;
  assert_eq!(log, vec!["Fields { secret: 7 } Text<[ 4 ]> Broken { visible: 1 }"]);
}

// The classes with hidden state print their fields, not `{}`.
#[tokio::test]
async fn the_standard_classes_print_their_fields() {
  let log = lines(
    r#"
      console.log(new Headers([["b", "2"], ["a", "1"]]))
      console.log(new Response("x", { status: 201 }))
      console.log(new URL("http://h.test/p"))
      console.log(new Event("go"))
      console.log(AbortSignal.abort("why"))
      console.log(new DOMException("m", "AbortError"))
      console.log(new TextDecoder("latin1"))
    "#,
    LogLevel::Log,
  )
  .await;
  assert_eq!(log[0], "Headers { a: \"1\", b: \"2\" }");
  assert!(log[1].starts_with("Response {") && log[1].contains("status: 201"), "{}", log[1]);
  assert!(log[1].contains("bodyUsed: false"), "{}", log[1]);
  assert!(log[2].starts_with("URL {") && log[2].contains("href: \"http://h.test/p\""), "{}", log[2]);
  assert!(log[3].starts_with("Event {") && log[3].contains("type: \"go\""), "{}", log[3]);
  assert!(log[4].starts_with("AbortSignal {") && log[4].contains("aborted: true"), "{}", log[4]);
  assert!(log[5].starts_with("AbortError: m"), "{}", log[5]);
  assert!(log[6].contains("encoding: \"windows-1252\""), "{}", log[6]);
}

/// What a console run may take, at most, in a debug build: a printer that
/// loops or walks holes one by one runs far past it.
const PRINT_BOUND: std::time::Duration = std::time::Duration::from_secs(20);

/// The lines `source` logged at "log", failing when the run does not end in
/// time.
async fn bounded(source: &str) -> Vec<String> {
  let run = lines(source, LogLevel::Log);
  tokio::time::timeout(PRINT_BOUND, run).await.expect("the printer ended")
}

#[tokio::test]
async fn a_proxy_with_an_endless_prototype_chain_prints() {
  let log =
    bounded("let p = new Proxy({}, { getPrototypeOf() { return p } }); console.log(p); console.log('after')").await;
  assert_eq!(log.last().map(String::as_str), Some("after"), "{log:?}");
}

#[tokio::test]
async fn holes_are_counted_from_the_index_keys() {
  let log = bounded("let a = []; a[2e8] = 1; console.log(a); console.log(new Array(2 ** 32 - 1))").await;
  assert_eq!(log, vec!["[ <200000000 empty items>, 1 ]", "[ <4294967295 empty items> ]"]);
}

#[tokio::test]
async fn a_custom_inspect_method_gets_stylize() {
  let log = lines(
    r#"
      class S { [Symbol.for("nodejs.util.inspect.custom")](depth, options) { return options.stylize("styled", "special") } }
      console.log(new S())
    "#,
    LogLevel::Log,
  )
  .await;
  assert_eq!(log, vec!["styled"]);
}

#[tokio::test]
async fn a_table_reads_no_getter_and_never_throws() {
  let out = run_source(
    r#"
      let n = 0
      console.table([{ a: 1, get b() { n++; return 2 } }])
      console.log("getters run:", n)
      console.table(new Proxy([1], { ownKeys() { throw new Error("trap") } }))
      console.log("after")
    "#,
  )
  .await;
  let log = out.lines_at(LogLevel::Log);
  assert!(log[0].contains("[Getter]"), "{}", log[0]);
  assert_eq!(log[1], "getters run: 0");
  assert_eq!(log.last(), Some(&"after"), "{log:?}");
  assert!(!out.has_error(), "{}", out.errors());
}

#[tokio::test]
async fn a_table_of_a_set_prints_objects_under_values() {
  let log = lines("console.table(new Set([{ a: 1 }, 2]))", LogLevel::Log).await;
  assert!(log[0].contains("Values"), "{}", log[0]);
  assert!(log[0].contains("{ a: 1 }"), "{}", log[0]);
}

#[tokio::test]
async fn an_aggregate_error_prints_its_errors_and_a_name_once() {
  let log = lines(
    r#"
      console.log(new AggregateError([new Error("one")], "many"))
      class Named extends Error { constructor() { super("m"); this.name = "Named" } }
      console.log(new Named())
    "#,
    LogLevel::Log,
  )
  .await;
  assert!(log[0].starts_with("AggregateError: many"), "{}", log[0]);
  assert!(log[0].contains("[errors]: [") && log[0].contains("Error: one"), "{}", log[0]);
  assert!(log[1].starts_with("Named: m") && !log[1].contains("name: "), "{}", log[1]);
}

// A lone surrogate in what the console prints (a string, a table cell or
// row key, a group label, a count or timer label) is printed as U+FFFD; no
// method throws into the app.
#[tokio::test]
async fn a_lone_surrogate_prints_as_a_replacement_and_never_throws() {
  let out = run_source(
    r#"
      let threw = []
      let calls = {
        log: () => console.log("a\ud800b"),
        format: () => console.log("%s|%o", "\udc00", "\ud800"),
        warn: () => console.warn("\ud800"),
        error: () => console.error("\ud800"),
        table: () => console.table({ "\ud800": { "\udc00": "\ud800" } }),
        group: () => { console.group("\ud800"); console.log("x"); console.groupEnd() },
        count: () => console.count("\ud800"),
        time: () => { console.time("\ud800"); console.timeEnd("\ud800") },
        assert: () => console.assert(false, "\ud800"),
      }
      for (let [name, call] of Object.entries(calls)) {
        try { call() } catch (e) { threw.push(name) }
      }
      console.log("threw:", threw.length)
    "#,
  )
  .await;
  let log = out.lines_at(LogLevel::Log);
  assert_eq!(log.first(), Some(&"a\u{FFFD}b"), "{log:?}");
  assert_eq!(log[1], "\u{FFFD}|\"\\ud800\"");
  assert!(log.iter().any(|line| line.contains("\u{FFFD}") && line.contains('\u{2502}')), "{log:?}");
  assert!(log.contains(&"  x"), "{log:?}");
  assert!(log.contains(&"\u{FFFD}: 1"), "{log:?}");
  assert_eq!(log.last(), Some(&"threw: 0"), "{log:?}");
  assert_eq!(out.lines_at(LogLevel::Warn), vec!["\u{FFFD}"]);
}

// A column named like an `Object.prototype` member is the row's own
// property or an empty cell, never the inherited function.
#[tokio::test]
async fn a_table_reads_only_own_cells() {
  let log = lines(
    "console.table([{ a: 1, constructor: 2 }, { a: 3 }]); console.table([{ a: 1 }], ['toString'])",
    LogLevel::Log,
  )
  .await;
  let text = log.join("\n");
  assert!(!text.contains("native code"), "{text}");
  assert!(text.contains("\u{2502} 1       \u{2502} 3 \u{2502}             \u{2502}"), "{text}");
  assert!(text.contains("\u{2502} 0       \u{2502}          \u{2502}"), "{text}");
}

// Labels that differ only in their lone surrogates count apart.
#[tokio::test]
async fn lone_surrogate_labels_count_apart() {
  let log = lines(r#"for (let l of ["\ud800", "\ud801", "\udc00", "\ud800"]) console.count(l)"#, LogLevel::Log).await;
  assert_eq!(log, ["\u{FFFD}: 1", "\u{FFFD}: 1", "\u{FFFD}: 1", "\u{FFFD}: 2"]);
}
