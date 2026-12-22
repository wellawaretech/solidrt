// The Console Standard's `console` namespace: its methods, the Formatter of
// the first argument (`%s %d %i %f %o %O %c`), groups, counts and timers. A
// per-engine source (plugins/js_source.rs), built once per context by
// console.rs over its deps: inspect, the value printer (inspect.js); emit,
// the one native sink, `emit(level, text)` with the level "log", "debug",
// "warn" or "error", or "trace" (a trace: at "log", of the trace kind, which
// a host may print apart), which indents the text by the open groups; groups,
// `open()`, `close()` and `clear()` of those groups; counters, the counts
// and timers by label (`count`, `countReset`, `time`, `timeElapsed`,
// `timeEnd`, the elapsed ms or undefined), on the time origin's clock;
// table(header, rows, columns), `console.table`'s columns and box over the
// printed cells, with its header names (headers). The group, counter and
// table rules are forge::console's; the text of a line stays here.
//
// Levels as Node gives them: `info`, `trace`, `dir`, `table`, `count` and
// `timeLog` log at "log", `assert` at "error". Left out: colors (`%c` is
// read and ignored), `dirxml` as anything but `dir`, `clear` as anything but
// the end of every group.
export default ({ inspect, emit, groups, counters, table: box, headers }) => {
  // The label of a count or timer called without one.
  const DEFAULT_LABEL = "default"
  // How long a timer reads in ms before it is shown in seconds, and the
  // decimals of either.
  const MS_PER_SECOND = 1000
  const TIME_DECIMALS = 3
  // The base of %d and %i.
  const DECIMAL = 10
  // How a value in a table cell is printed: one level, three items, one line.
  const TABLE_CELL = { depth: 0, maxItems: 3, breakLength: Infinity, quoteStrings: true }
  // The column headers of a table (forge::console's).
  const { INDEX_HEADER, ITERATION_HEADER, KEY_HEADER, VALUES_HEADER } = headers

  let functionToString = Function.prototype.toString
  let parseIntIntrinsic = parseInt
  let parseFloatIntrinsic = parseFloat

  function print(level, text) {
    emit(level, text)
  }

  // A value as it stands among the printed arguments: a string as it is,
  // anything else through the printer.
  function show(value) {
    return typeof value === "string" ? value : inspect(value)
  }

  // Whether `value` has a toString of the app's own, not a builtin one.
  function hasOwnToString(value) {
    try {
      let toString = value.toString
      return (
        typeof toString === "function" && !functionToString.call(toString).includes("[native code]")
      )
    } catch {
      return false
    }
  }

  // %s: String() for a primitive (a bigint with its `n`, -0 as "-0") and
  // for an object with a toString of its own, the printer at depth 0 for
  // any other object.
  function asString(value) {
    if (typeof value === "bigint") return `${value}n`
    if (typeof value === "symbol") return String(value)
    if (Object.is(value, -0)) return "-0"
    if (value === null || (typeof value !== "object" && typeof value !== "function"))
      return String(value)
    if (hasOwnToString(value)) return String(value)
    return inspect(value, { depth: 0 })
  }

  // The Console Standard's Formatter: substitutions in a first string
  // argument, then the rest of the arguments after it.
  function format(data) {
    if (data.length === 0) return ""
    let first = data[0]
    if (typeof first !== "string" || data.length === 1) return data.map(show).join(" ")
    let rest = data.slice(1)
    let out = ""
    let i = 0
    while (i < first.length) {
      let c = first[i]
      if (c !== "%" || i + 1 >= first.length) {
        out += c
        i++
        continue
      }
      let spec = first[i + 1]
      if (spec === "%") {
        out += "%"
        i += 2
        continue
      }
      if (!"sdifoOc".includes(spec) || rest.length === 0) {
        out += c
        i++
        continue
      }
      let arg = rest.shift()
      switch (spec) {
        case "s":
          out += asString(arg)
          break
        case "d":
        case "i":
          out += typeof arg === "symbol" ? "NaN" : String(parseIntIntrinsic(arg, DECIMAL))
          break
        case "f":
          out += typeof arg === "symbol" ? "NaN" : String(parseFloatIntrinsic(arg))
          break
        case "o":
        case "O":
          out += inspect(arg, { quoteStrings: true })
          break
        case "c":
          break
      }
      i += 2
    }
    return [out, ...rest.map(show)].join(" ")
  }

  function labelOf(label) {
    return label === undefined ? DEFAULT_LABEL : `${label}`
  }

  // A timer's elapsed ms as text (JS's rounding of `toFixed`).
  function elapsed(ms) {
    return ms >= MS_PER_SECOND
      ? `${(ms / MS_PER_SECOND).toFixed(TIME_DECIMALS)}s`
      : `${ms.toFixed(TIME_DECIMALS)}ms`
  }

  // A table cell of `object`'s own property `key`: the value printed, a
  // getter as "[Getter]" (never called); undefined when there is none.
  function cellOf(object, key) {
    let desc = Object.getOwnPropertyDescriptor(object, key)
    if (desc === undefined) return undefined
    return "value" in desc ? inspect(desc.value, TABLE_CELL) : "[Getter]"
  }

  function enumerableKeys(object) {
    return Object.getOwnPropertyNames(object).filter(
      (key) => Object.getOwnPropertyDescriptor(object, key)?.enumerable,
    )
  }

  // The rows of a table and the header of its index column. A row is
  // [index, cells], its cells [column, printed value] pairs in the row's
  // order (an object's own properties, a Map entry's key and value), or
  // [index, null, value] for the Values column (a primitive, a Set's item).
  // Read through descriptors: no getter of the data runs. The columns,
  // their order and the empty cells are forge::console's.
  function tableRows(data) {
    if (data instanceof Map) {
      let rows = []
      for (let [key, value] of data)
        rows.push([
          String(rows.length),
          [
            [KEY_HEADER, inspect(key, TABLE_CELL)],
            [VALUES_HEADER, inspect(value, TABLE_CELL)],
          ],
        ])
      return { header: ITERATION_HEADER, rows }
    }
    if (data instanceof Set) {
      let rows = []
      for (let value of data) rows.push([String(rows.length), null, inspect(value, TABLE_CELL)])
      return { header: ITERATION_HEADER, rows }
    }
    let rows = enumerableKeys(data).map((key) => {
      let desc = Object.getOwnPropertyDescriptor(data, key)
      if (!("value" in desc)) return [key, null, "[Getter]"]
      let value = desc.value
      if (value === null || typeof value !== "object")
        return [key, null, inspect(value, TABLE_CELL)]
      return [key, enumerableKeys(value).map((column) => [column, cellOf(value, column)])]
    })
    return { header: INDEX_HEADER, rows }
  }

  function tableText(data, properties) {
    let { header, rows } = tableRows(data)
    let columns = Array.isArray(properties) ? properties.map(String) : undefined
    return box(header, rows, columns)
  }

  // A primitive is logged as it is; data that throws while it is read (a
  // Proxy's trap) is logged as the printer shows it, and the console never
  // throws into the app.
  function table(data, properties) {
    if (data === null || typeof data !== "object") {
      print("log", format([data]))
      return
    }
    let text
    try {
      text = tableText(data, properties)
    } catch {
      text = inspect(data)
    }
    print("log", text)
  }

  let console = {
    log: (...data) => print("log", format(data)),
    info: (...data) => print("log", format(data)),
    debug: (...data) => print("debug", format(data)),
    warn: (...data) => print("warn", format(data)),
    error: (...data) => print("error", format(data)),
    trace(...data) {
      let frames = (new Error().stack ?? "")
        .split("\n")
        .filter((line) => line.trim() !== "" && !line.includes("flux:console"))
      let head = data.length === 0 ? "Trace" : `Trace: ${format(data)}`
      print("trace", [head, ...frames].join("\n"))
    },
    assert(condition, ...data) {
      if (condition) return
      if (data.length === 0) data = ["Assertion failed"]
      else if (typeof data[0] === "string") data[0] = `Assertion failed: ${data[0]}`
      else data.unshift("Assertion failed")
      print("error", format(data))
    },
    dir: (item, options) => print("log", inspect(item, { ...options, quoteStrings: true })),
    dirxml: (...data) =>
      print("log", data.map((item) => inspect(item, { quoteStrings: true })).join(" ")),
    table,
    group(...label) {
      if (label.length > 0) print("log", format(label))
      groups.open()
    },
    groupCollapsed(...label) {
      if (label.length > 0) print("log", format(label))
      groups.open()
    },
    groupEnd() {
      groups.close()
    },
    count(label) {
      label = labelOf(label)
      print("log", `${label}: ${counters.count(label)}`)
    },
    countReset(label) {
      label = labelOf(label)
      if (!counters.countReset(label)) print("warn", `Count for '${label}' does not exist`)
    },
    time(label) {
      label = labelOf(label)
      if (!counters.time(label)) print("warn", `Timer '${label}' already exists`)
    },
    timeLog(label, ...data) {
      label = labelOf(label)
      let ms = counters.timeElapsed(label)
      if (ms === undefined) {
        print("warn", `Timer '${label}' does not exist`)
        return
      }
      let line = `${label}: ${elapsed(ms)}`
      print("log", data.length === 0 ? line : `${line} ${format(data)}`)
    },
    timeEnd(label) {
      label = labelOf(label)
      let ms = counters.timeEnd(label)
      if (ms === undefined) {
        print("warn", `Timer '${label}' does not exist`)
        return
      }
      print("log", `${label}: ${elapsed(ms)}`)
    },
    clear() {
      groups.clear()
    },
  }
  // A Web IDL namespace object: `Object.prototype.toString` names it.
  Object.defineProperty(console, Symbol.toStringTag, { value: "console", configurable: true })

  return { console }
}
