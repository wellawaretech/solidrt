// The Console Standard's `console` global, with its whole method set. A
// global script file: these declarations stand in for the ones lib.dom would
// otherwise supply. Left out: the browsers' `timeStamp`, `profile` and
// `profileEnd`, which lib.dom declares and the Console Standard does not.
//
// Printing: arguments joined by spaces; a string as it is, any other value
// in Node's text form (Deno's too): `{ a: 1, b: "x" }`, `[ 1, 2 ]`,
// `Map(1) { "k" => 1 }`, `Set(2) { 1, 2 }`, `[Circular *1]`, `-0`, `10n`,
// `[Function: name]`, an Error with its stack. Nested objects deeper than 4
// levels print as `[Object]`, collections past 100 entries end in
// `... n more items`, an accessor prints as `[Getter]` and is never called,
// and an object breaks into a line per entry when one line would pass 80
// characters. A first argument that is a string is the format of the
// Console Standard's Formatter: `%s` (a string), `%d` and `%i` (an
// integer), `%f` (a number), `%o` and `%O` (the printed form), `%c` (read
// and ignored: there are no colors), `%%` (a percent sign).
//
// Levels: `log`, `info`, `trace`, `dir`, `dirxml`, `table`, `group`,
// `count` and `timeLog` log at "log"; `debug` at "debug"; `warn` and the
// warnings of `countReset`, `time` and `timeLog` at "warn"; `error` and a
// failed `assert` at "error". The flux binary prints "log" and "debug" on
// stdout, and "warn", "error" and a trace on stderr, as Node, Deno and Bun
// do.

/**
 * The method a class prints itself with, under Node's custom inspect key
 * (`Symbol.for("nodejs.util.inspect.custom")`), which Deno and Bun honour
 * too. A class whose state is hidden (private fields) defines it on its
 * prototype; the console calls it as `(depth, options, inspect)`, `depth`
 * the levels left. A string it returns is printed as it is; a plain object
 * of the fields is printed after the class name (`Point { x: 1, y: 2 }`); a
 * throw falls back to the default form.
 *
 *     class Point {
 *       #x = 1
 *       [Symbol.for("nodejs.util.inspect.custom")]() { return { x: this.#x } }
 *     }
 */
type InspectCustom = (
  depth: number,
  options: InspectOptions,
  inspect: (value: any, options?: InspectOptions) => string,
) => string | object

/** The options of `console.dir` and of a custom inspect method. */
interface InspectOptions {
  /** How many nested levels are printed (default 4); `null` or `Infinity` is all. */
  depth?: number | null
  /** How many entries of a collection are printed (default 100). */
  maxItems?: number
  /** How many characters of a nested string are printed (default 10000). */
  maxString?: number
  /** The longest line before an object breaks into a line per entry (default 80). */
  breakLength?: number
  /**
   * Given to a custom inspect method, Node's `stylize(text, styleType)`:
   * there are no colors, so it returns `text` as it is.
   */
  stylize?(text: string, styleType: string): string
}

/** The type of the `console` global. */
interface Console {
  log(...data: any[]): void
  /** As `log`. */
  info(...data: any[]): void
  debug(...data: any[]): void
  warn(...data: any[]): void
  error(...data: any[]): void
  /** `Trace: <data>` and the stack of the call, at "log" (the flux binary
   * prints it on stderr). */
  trace(...data: any[]): void
  /** Nothing when `condition` holds; else `Assertion failed: <data>` at "error". */
  assert(condition?: boolean, ...data: any[]): void
  /**
   * `item` in the printed form, a string quoted; `options` as
   * {@link InspectOptions}, null or absent the defaults.
   */
  dir(item?: any, options?: InspectOptions | null): void
  /** As `dir`, for each item. */
  dirxml(...data: any[]): void
  /**
   * The rows of `data` (an array, an object, a Map or a Set) as a table,
   * one column per property; `properties` picks the columns. A primitive is
   * logged as it is.
   */
  table(tabularData?: any, properties?: string[]): void
  /** Log `label` (if any) and indent what follows by two spaces until `groupEnd`. */
  group(...label: any[]): void
  /** As `group`: there is nothing to collapse in a log. */
  groupCollapsed(...label: any[]): void
  groupEnd(): void
  /** `<label>: <n>`, how often this label was counted (default "default"). */
  count(label?: string): void
  countReset(label?: string): void
  /** Start the timer `label` (default "default"). */
  time(label?: string): void
  /** `<label>: <elapsed>` and `data`, the timer running on. */
  timeLog(label?: string, ...data: any[]): void
  /** `<label>: <elapsed>`, and the timer ends. */
  timeEnd(label?: string): void
  /** Ends every group; there is no screen to clear. */
  clear(): void
}

declare let console: Console
