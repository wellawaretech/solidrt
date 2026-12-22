// The Console Standard's `console` global. The methods, the Formatter and
// the text of each line are plain JS (console.js), a per-engine source
// (plugins/js_source.rs) built here over the printer (inspect.js) and the
// natives over `forge::console`: one sink, `emit(level, text)`, which
// indents a finished line by the open groups and hands it to the engine's
// logger; the groups themselves; the counts and timers by label; and
// `console.table`'s columns and box.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::function::MutFn;
use rquickjs::{Array, CatchResultExt, Ctx, Exception, Function, Object, Value};

use crate::logger::CtxLogger;
use crate::plugins::js_source::{self, include_source, JsSource};
use crate::plugins::marshal::{define_field, usv_string, OptArg};
use forge::console::{TableData, TableRow};

/// Stack frames inside the implementation cite `flux:console`.
const SOURCE: JsSource = include_source!("console");

/// The open groups of one console, shared by its natives.
type Groups = Rc<RefCell<forge::console::Groups>>;

/// `emit(level, text)` for the source: one finished line, indented by the
/// open groups, to the logger. The level "trace" is a trace: at "log", of
/// the trace kind (`LogKind::Trace`). The text is taken as a USVString (a lone
/// surrogate as U+FFFD), so a printed value that holds one never makes the
/// console throw.
fn emit<'js>(ctx: Ctx<'js>, groups: &Groups, level: String, text: Value<'js>) -> rquickjs::Result<()> {
  let text = groups.borrow().apply(&usv_string(&ctx, text)?);
  let logger = ctx.logger();
  match level.as_str() {
    "log" => logger.log(&text),
    "trace" => logger.trace(&text),
    "debug" => logger.debug(&text),
    "warn" => logger.warn(&text),
    "error" => logger.error(&text),
    _ => return Err(Exception::throw_type(&ctx, &format!("console: no log level {level}"))),
  }
  Ok(())
}

/// The clock of the source's timers: `performance.now()`, elapsed real time
/// since the time origin in ms, as the Console Standard's timers measure
/// (not the frame timeline, which a host can pace or step).
fn now() -> f64 {
  crate::standards_plugins::time::perf_now()
}

/// A printed cell: its USVString, or empty for `undefined`.
fn cell_text<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<String> {
  match value.is_undefined() {
    true => Ok(String::new()),
    false => usv_string(ctx, value),
  }
}

/// One row from console.js: `[index, cells]`, the cells `[column, text]`
/// pairs, or `[index, null, value]`.
fn table_row<'js>(ctx: &Ctx<'js>, row: Array<'js>) -> rquickjs::Result<TableRow> {
  let index = cell_text(ctx, row.get(0)?)?;
  let cells: Value<'js> = row.get(1)?;
  let data = match cells.into_array() {
    Some(cells) => {
      let mut pairs = Vec::with_capacity(cells.len());
      for pair in cells.iter::<Array<'js>>() {
        let pair = pair?;
        pairs.push((cell_text(ctx, pair.get(0)?)?, cell_text(ctx, pair.get(1)?)?));
      }
      TableData::Cells(pairs)
    }
    None => TableData::Value(cell_text(ctx, row.get(2)?)?),
  };
  Ok(TableRow { index, data })
}

/// `table(header, rows, columns)` for the source: the text of
/// `console.table` (`forge::console::table`); `columns` the names the call
/// gave, or undefined.
fn table<'js>(
  ctx: Ctx<'js>,
  header: Value<'js>,
  rows: Array<'js>,
  columns: OptArg<Array<'js>>,
) -> rquickjs::Result<String> {
  let header = usv_string(&ctx, header)?;
  let rows = rows.iter::<Array<'js>>().map(|row| table_row(&ctx, row?)).collect::<rquickjs::Result<Vec<_>>>()?;
  let columns = match columns.0 {
    Some(columns) => {
      Some(columns.iter::<Value<'js>>().map(|c| usv_string(&ctx, c?)).collect::<rquickjs::Result<Vec<_>>>()?)
    }
    None => None,
  };
  Ok(forge::console::table(&header, &rows, columns.as_deref()))
}

/// The console's counts and timers, shared by its natives.
type Counters = Rc<RefCell<forge::console::Counters>>;

/// A label as the engine holds it, WTF-8: labels that differ only in their
/// lone surrogates stay apart.
fn label_bytes(label: rquickjs::String<'_>) -> rquickjs::Result<Vec<u8>> {
  Ok(label.to_cstring()?.as_bytes().to_vec())
}

/// `counters` for the source: `count`, `countReset`, `time`, `timeElapsed`
/// and `timeEnd`, each over a label (a string).
fn counters_object<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  let counters: Counters = Rc::default();
  let object = Object::new(ctx.clone())?;
  let c = counters.clone();
  define_field(
    &object,
    "count",
    Function::new(
      ctx.clone(),
      MutFn::from(move |label: rquickjs::String<'_>| -> rquickjs::Result<f64> {
        Ok(c.borrow_mut().count(&label_bytes(label)?) as f64)
      }),
    )?,
  )?;
  let c = counters.clone();
  define_field(
    &object,
    "countReset",
    Function::new(
      ctx.clone(),
      MutFn::from(move |label: rquickjs::String<'_>| -> rquickjs::Result<bool> {
        Ok(c.borrow_mut().count_reset(&label_bytes(label)?))
      }),
    )?,
  )?;
  let c = counters.clone();
  define_field(
    &object,
    "time",
    Function::new(
      ctx.clone(),
      MutFn::from(move |label: rquickjs::String<'_>| -> rquickjs::Result<bool> {
        Ok(c.borrow_mut().time(&label_bytes(label)?, now()))
      }),
    )?,
  )?;
  let c = counters.clone();
  define_field(
    &object,
    "timeElapsed",
    Function::new(
      ctx.clone(),
      MutFn::from(move |label: rquickjs::String<'_>| -> rquickjs::Result<Option<f64>> {
        Ok(c.borrow().time_elapsed(&label_bytes(label)?, now()))
      }),
    )?,
  )?;
  define_field(
    &object,
    "timeEnd",
    Function::new(
      ctx.clone(),
      MutFn::from(move |label: rquickjs::String<'_>| -> rquickjs::Result<Option<f64>> {
        Ok(counters.borrow_mut().time_end(&label_bytes(label)?, now()))
      }),
    )?,
  )?;
  Ok(object)
}

/// `headers` for the source: the header names of a table.
fn headers_object<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  let object = Object::new(ctx.clone())?;
  define_field(&object, "INDEX_HEADER", forge::console::INDEX_HEADER)?;
  define_field(&object, "ITERATION_HEADER", forge::console::ITERATION_HEADER)?;
  define_field(&object, "KEY_HEADER", forge::console::KEY_HEADER)?;
  define_field(&object, "VALUES_HEADER", forge::console::VALUES_HEADER)?;
  Ok(object)
}

/// `groups` for the source: `open()`, `close()` and `clear()`.
fn groups_object<'js>(ctx: &Ctx<'js>, groups: &Groups) -> rquickjs::Result<Object<'js>> {
  let object = Object::new(ctx.clone())?;
  let step = |change: fn(&mut forge::console::Groups)| {
    let groups = groups.clone();
    Function::new(ctx.clone(), MutFn::from(move || change(&mut groups.borrow_mut())))
  };
  define_field(&object, "open", step(forge::console::Groups::open)?)?;
  define_field(&object, "close", step(forge::console::Groups::close)?)?;
  define_field(&object, "clear", step(forge::console::Groups::clear)?)?;
  Ok(object)
}

/// After `init_inspect`.
pub(crate) fn init_console(ctx: &Ctx<'_>) {
  let groups: Groups = Rc::default();
  let deps = Object::new(ctx.clone()).expect("console deps");
  define_field(&deps, "inspect", crate::standards_plugins::inspect::function(ctx).expect("the printer"))
    .expect("console deps");
  let emit_groups = groups.clone();
  let emit_fn = Function::new(
    ctx.clone(),
    MutFn::from(move |level: String, text: Value<'_>| emit(text.ctx().clone(), &emit_groups, level, text)),
  );
  define_field(&deps, "emit", emit_fn).expect("console deps emit");
  define_field(&deps, "groups", groups_object(ctx, &groups).expect("console groups")).expect("console deps groups");
  define_field(&deps, "counters", counters_object(ctx).expect("console counters")).expect("console deps counters");
  define_field(&deps, "table", Function::new(ctx.clone(), table)).expect("console deps table");
  define_field(&deps, "headers", headers_object(ctx).expect("console headers")).expect("console deps headers");
  let exports = js_source::build(ctx, &SOURCE, (deps,)).catch(ctx).expect("build console.js");
  js_source::install_globals(ctx, &exports, &["console"]).catch(ctx).expect("install console");
}
