// The value printer: how the console, flux:test's failure messages and the
// report of an uncaught non-Error value show a value. A per-engine source
// (plugins/js_source.rs), built once per context by inspect.rs, which keeps
// its internals: `inspect` (what console.js and flux:test are built with),
// and `define` / `defineEntries`, which give a native class the method
// below.
//
// The text form is Node's util.inspect, which Deno's console follows too:
// `Map(1) { "a" => 1 }`, `[ 1, <1 empty item>, 3 ]`, `<ref *1> { self:
// [Circular *1] }`, `[Getter]` for an accessor (never called), a depth cap
// printed as `[Object]`, `... 2 more items`, and a line per entry once one
// line would be too long. Strings nested in a value are double-quoted, as
// Deno quotes them. Left out: colors, the state of a Promise and the entries
// of a WeakMap or WeakSet (not readable from JS).
//
// A class whose state is hidden (private fields, native getters) says how it
// prints with a method under Node's custom inspect key, called as
// `(depth, options, inspect)`: a string it returns is printed as it is, a
// plain object is printed after the class name (`URL { href: "..." }`), and
// a throw falls back to the default form. The method is read as a data
// property along the prototype chain (a getter there is not called, and a
// Proxy's `get` trap is not asked).
//
// The printer never throws and never loops: a value that throws while it is
// read (a proxy's trap) prints as its tag, a prototype chain is walked at
// most MAX_PROTOTYPE_CHAIN links, and the holes of an array are counted from
// its index keys, not one by one.
//
// What is read live, from the value itself: its own property descriptors,
// its prototype chain, and the `name`, `message`, `stack`, `cause` and
// `errors` of an error. Everything else the printer calls (the Object,
// Array, Map, String and Number methods, JSON.stringify and the brand
// checks) is captured here before app code runs, so a replaced builtin does
// not change what a value prints as.
//
// deps: webidl, the exports of webidl.js (the inspect key);
// maxPrototypeChain, MAX_PROTOTYPE_CHAIN of plugins/marshal.rs.
export default ({ webidl, maxPrototypeChain }) => {
  // How deep a value is printed before a nested object is cut to its kind.
  const INSPECT_DEPTH = 4
  // How many entries of an array, typed array, Map, Set or buffer are printed
  // before the rest is counted.
  const INSPECT_MAX_ITEMS = 100
  // How many characters of a nested string are printed before the rest is
  // counted.
  const INSPECT_MAX_STRING = 10000
  // The longest line an object or array is printed on before it is broken
  // into a line per entry.
  const INSPECT_BREAK_LENGTH = 80
  // The most prototype links a walk follows (plugins/marshal.rs, which
  // walks with the same bound).
  const MAX_PROTOTYPE_CHAIN = maxPrototypeChain
  // The key under which a class says how it prints (webidl.js).
  const INSPECT_CUSTOM = webidl.INSPECT
  // What a broken object indents its entries by, per level.
  const INDENT = "  "
  // The separator between entries on one line, and the space inside the
  // braces of a one-line object: counted against INSPECT_BREAK_LENGTH.
  const ENTRY_SEPARATOR = ", "
  const BRACE_PADDING = 2
  // The digits of a byte in an ArrayBuffer's contents.
  const HEX_BYTE_DIGITS = 2
  const HEX = 16
  // The character codes of an identifier key and an index key.
  const CODE_0 = 48
  const CODE_9 = 57
  const CODE_A = 65
  const CODE_Z = 90
  const CODE_LOWER_A = 97
  const CODE_LOWER_Z = 122
  const CODE_UNDERSCORE = 95
  const CODE_DOLLAR = 36

  // -- What the printer calls, captured before app code runs --

  let uncurry = Function.prototype.bind.bind(Function.prototype.call)
  let objectIs = Object.is
  let StringIntrinsic = String
  let mathMin = Math.min
  let numberIsNaN = Number.isNaN
  let objectToString = uncurry(Object.prototype.toString)
  let hasOwn = uncurry(Object.prototype.hasOwnProperty)
  let getPrototypeOf = Object.getPrototypeOf
  let getOwnPropertyNames = Object.getOwnPropertyNames
  let getOwnPropertySymbols = Object.getOwnPropertySymbols
  let getOwnPropertyDescriptor = Object.getOwnPropertyDescriptor
  let defineProperty = Object.defineProperty
  let objectPrototype = Object.prototype
  let isArray = Array.isArray
  let arrayPush = uncurry(Array.prototype.push)
  let arrayPop = uncurry(Array.prototype.pop)
  let arrayJoin = uncurry(Array.prototype.join)
  let arrayIncludes = uncurry(Array.prototype.includes)
  let arrayUnshift = uncurry(Array.prototype.unshift)
  let MapIntrinsic = Map
  let mapGet = uncurry(Map.prototype.get)
  let mapSet = uncurry(Map.prototype.set)
  let stringSlice = uncurry(String.prototype.slice)
  let stringIndexOf = uncurry(String.prototype.indexOf)
  let stringIncludes = uncurry(String.prototype.includes)
  let stringStartsWith = uncurry(String.prototype.startsWith)
  let stringTrim = uncurry(String.prototype.trim)
  let stringTrimEnd = uncurry(String.prototype.trimEnd)
  let stringPadStart = uncurry(String.prototype.padStart)
  let stringCharCodeAt = uncurry(String.prototype.charCodeAt)
  let numberToString = uncurry(Number.prototype.toString)
  let stringify = JSON.stringify
  let functionToString = uncurry(Function.prototype.toString)
  let symbolToString = uncurry(Symbol.prototype.toString)
  let getter = (proto, key) => getOwnPropertyDescriptor(proto, key).get
  let mapSize = getter(Map.prototype, "size")
  let setSize = getter(Set.prototype, "size")
  let mapEntries = Map.prototype.entries
  let setValues = Set.prototype.values
  let mapIteratorNext = getPrototypeOf(new Map().entries()).next
  let setIteratorNext = getPrototypeOf(new Set().values()).next
  let weakMapHas = WeakMap.prototype.has
  let weakSetHas = WeakSet.prototype.has
  let dateGetTime = Date.prototype.getTime
  let dateToISOString = Date.prototype.toISOString
  let regExpSource = getter(RegExp.prototype, "source")
  let regExpToString = RegExp.prototype.toString
  let arrayBufferByteLength = getter(ArrayBuffer.prototype, "byteLength")
  let typedArrayPrototype = getPrototypeOf(Uint8Array.prototype)
  let typedArrayTag = getter(typedArrayPrototype, Symbol.toStringTag)
  let typedArrayLength = getter(typedArrayPrototype, "length")
  let dataViewByteLength = getter(DataView.prototype, "byteLength")
  let dataViewByteOffset = getter(DataView.prototype, "byteOffset")
  let dataViewBuffer = getter(DataView.prototype, "buffer")
  let errorPrototype = Error.prototype
  let Uint8ArrayClass = Uint8Array
  let boxed = [
    ["Number", Number.prototype.valueOf],
    ["String", String.prototype.valueOf],
    ["Boolean", Boolean.prototype.valueOf],
    ["Symbol", Symbol.prototype.valueOf],
    ["BigInt", BigInt.prototype.valueOf],
  ]

  // Whether `fn` accepts `value` as its receiver: a brand check through a
  // builtin that throws for anything else.
  function branded(fn, value, arg) {
    try {
      uncurry(fn)(value, arg)
      return true
    } catch {
      return false
    }
  }

  // The tag a value prints as when nothing else of it can be read.
  function safeTag(value) {
    try {
      return objectToString(value)
    } catch {
      return `[${typeof value}]`
    }
  }

  // `text` with each line break followed by `indent`.
  function indentLines(text, indent) {
    let out = ""
    let from = 0
    for (let at = stringIndexOf(text, "\n"); at !== -1; at = stringIndexOf(text, "\n", from)) {
      out += stringSlice(text, from, at + 1) + indent
      from = at + 1
    }
    return out + stringSlice(text, from)
  }

  // An own data property's value, never a getter's: undefined for an
  // accessor or a missing property.
  function dataValue(object, key) {
    let desc = getOwnPropertyDescriptor(object, key)
    return desc !== undefined && "value" in desc ? desc.value : undefined
  }

  // A data property along the prototype chain (at most MAX_PROTOTYPE_CHAIN
  // links), never through a getter or a Proxy's `get`.
  function protoData(object, key) {
    let proto = object
    for (let links = 0; proto !== null && links < MAX_PROTOTYPE_CHAIN; links++) {
      let desc = getOwnPropertyDescriptor(proto, key)
      if (desc !== undefined) return "value" in desc ? desc.value : undefined
      proto = getPrototypeOf(proto)
    }
    return undefined
  }

  // Whether `prototype` is on the prototype chain of `object`, walked at
  // most MAX_PROTOTYPE_CHAIN links (`instanceof` would walk a Proxy's endless
  // chain for good).
  function inherits(object, prototype) {
    let proto = getPrototypeOf(object)
    for (let links = 0; proto !== null && links < MAX_PROTOTYPE_CHAIN; links++) {
      if (proto === prototype) return true
      proto = getPrototypeOf(proto)
    }
    return false
  }

  function functionName(fn) {
    let name = dataValue(fn, "name")
    return typeof name === "string" ? name : ""
  }

  // The name of the class an object was made by, from the `constructor`
  // along its prototype chain; null for an object with no prototype.
  function constructorName(object) {
    let proto = getPrototypeOf(object)
    if (proto === null) return null
    for (let links = 0; proto !== null && links < MAX_PROTOTYPE_CHAIN; links++) {
      let ctor = dataValue(proto, "constructor")
      if (typeof ctor === "function") {
        let name = functionName(ctor)
        if (name !== "") return name
      }
      proto = getPrototypeOf(proto)
    }
    return "Object"
  }

  function tagOf(object) {
    let tag = protoData(object, Symbol.toStringTag)
    return typeof tag === "string" ? tag : ""
  }

  // What an object's braces are preceded by: nothing for a plain object,
  // the class name otherwise, its tag when that differs.
  function prefixOf(name, tag, fallback) {
    if (name === null) {
      let extra = tag !== "" && tag !== fallback ? `[${tag}] ` : ""
      return `[${fallback}: null prototype] ${extra}`
    }
    if (tag !== "" && tag !== name) return `${name} [${tag}] `
    if (name === "Object") return ""
    return `${name} `
  }

  function quote(text, ctx) {
    if (text.length <= ctx.maxString) return stringify(text)
    let rest = text.length - ctx.maxString
    return `${stringify(stringSlice(text, 0, ctx.maxString))}... ${rest} more character${rest === 1 ? "" : "s"}`
  }

  function isDigit(code) {
    return code >= CODE_0 && code <= CODE_9
  }

  function isIdentifier(key) {
    if (key.length === 0) return false
    for (let i = 0; i < key.length; i++) {
      let code = stringCharCodeAt(key, i)
      let letter =
        (code >= CODE_A && code <= CODE_Z) ||
        (code >= CODE_LOWER_A && code <= CODE_LOWER_Z) ||
        code === CODE_UNDERSCORE ||
        code === CODE_DOLLAR
      if (!letter && !(i > 0 && isDigit(code))) return false
    }
    return true
  }

  // An array index key: digits, no leading zero but "0" itself.
  function isIndex(key) {
    if (typeof key !== "string" || key.length === 0) return false
    if (key.length > 1 && stringCharCodeAt(key, 0) === CODE_0) return false
    for (let i = 0; i < key.length; i++) if (!isDigit(stringCharCodeAt(key, i))) return false
    return true
  }

  function keyText(key, ctx) {
    if (typeof key === "symbol") return `[${symbolToString(key)}]`
    return isIdentifier(key) ? key : quote(key, ctx)
  }

  function more(count) {
    return `... ${count} more item${count === 1 ? "" : "s"}`
  }

  // One line when it fits and no entry spans lines, else a line per entry.
  function reduce(ctx, level, entries, prefix, open, close) {
    let start = prefix + open
    if (entries.length === 0) return `${start}${close}`
    let length = start.length + close.length + BRACE_PADDING + level * INDENT.length
    let multiline = false
    for (let i = 0; i < entries.length; i++) {
      length += entries[i].length + ENTRY_SEPARATOR.length
      if (stringIncludes(entries[i], "\n")) multiline = true
    }
    if (!multiline && length <= ctx.breakLength)
      return `${start} ${arrayJoin(entries, ENTRY_SEPARATOR)} ${close}`
    let lines = []
    for (let i = 0; i < entries.length; i++)
      arrayPush(lines, INDENT + indentLines(entries[i], INDENT))
    return `${start}\n${arrayJoin(lines, ",\n")}\n${close}`
  }

  // The own keys of `object`: string keys, then symbol keys.
  function ownKeys(object) {
    let keys = getOwnPropertyNames(object)
    let symbols = getOwnPropertySymbols(object)
    for (let i = 0; i < symbols.length; i++) arrayPush(keys, symbols[i])
    return keys
  }

  // The printed own enumerable properties of `object`, `skip(key, desc)`
  // left out: `key: value`, with `[Getter]`, `[Setter]` or `[Getter/Setter]`
  // for an accessor, which is never called.
  function propertyEntries(ctx, object, level, skip) {
    let entries = []
    let keys = ownKeys(object)
    for (let i = 0; i < keys.length; i++) {
      let key = keys[i]
      let desc = getOwnPropertyDescriptor(object, key)
      if (desc === undefined || !desc.enumerable) continue
      if (skip !== undefined && skip(key, desc)) continue
      let text
      if ("value" in desc) text = formatValue(ctx, desc.value, level + 1, false)
      else if (desc.get !== undefined && desc.set !== undefined) text = "[Getter/Setter]"
      else if (desc.get !== undefined) text = "[Getter]"
      else text = "[Setter]"
      arrayPush(entries, `${keyText(key, ctx)}: ${text}`)
    }
    return entries
  }

  // The own index keys of `array` as numbers, ascending (the order an
  // array's own keys come in).
  function ownIndices(array) {
    let indices = []
    let names = getOwnPropertyNames(array)
    for (let i = 0; i < names.length; i++) if (isIndex(names[i])) arrayPush(indices, +names[i])
    return indices
  }

  // The first of `indices` above `after`, or `end`.
  function nextIndex(indices, after, end) {
    let low = 0
    let high = indices.length
    while (low < high) {
      let mid = (low + high) >>> 1
      if (indices[mid] <= after) low = mid + 1
      else high = mid
    }
    return low < indices.length ? mathMin(indices[low], end) : end
  }

  // The entries of an array, a run of holes as one entry, counted from the
  // array's index keys (a sparse array of 2^32 - 1 holes prints at once).
  function arrayEntries(ctx, array, level) {
    let entries = []
    let length = array.length
    let indices = null
    let i = 0
    while (i < length && entries.length < ctx.maxItems) {
      let desc = getOwnPropertyDescriptor(array, i)
      if (desc === undefined) {
        if (indices === null) indices = ownIndices(array)
        let next = nextIndex(indices, i, length)
        let holes = next - i
        arrayPush(entries, `<${holes} empty item${holes === 1 ? "" : "s"}>`)
        i = next
        continue
      }
      if ("value" in desc) arrayPush(entries, formatValue(ctx, desc.value, level + 1, false))
      else arrayPush(entries, desc.set !== undefined ? "[Getter/Setter]" : "[Getter]")
      i++
    }
    if (i < length) arrayPush(entries, more(length - i))
    return entries
  }

  function typedArrayEntries(ctx, array, length) {
    let entries = []
    let shown = mathMin(length, ctx.maxItems)
    for (let i = 0; i < shown; i++) {
      let item = array[i]
      arrayPush(
        entries,
        typeof item === "bigint" ? `${item}n` : objectIs(item, -0) ? "-0" : StringIntrinsic(item),
      )
    }
    if (shown < length) arrayPush(entries, more(length - shown))
    return entries
  }

  function collectionEntries(ctx, iterator, next, level, isMap, size) {
    let entries = []
    for (let step = uncurry(next)(iterator); !step.done; step = uncurry(next)(iterator)) {
      if (entries.length === ctx.maxItems) {
        arrayPush(entries, more(size - ctx.maxItems))
        break
      }
      if (isMap) {
        let key = formatValue(ctx, step.value[0], level + 1, false)
        arrayPush(entries, `${key} => ${formatValue(ctx, step.value[1], level + 1, false)}`)
      } else {
        arrayPush(entries, formatValue(ctx, step.value, level + 1, false))
      }
    }
    return entries
  }

  function bufferContents(ctx, buffer, length) {
    let bytes = new Uint8ArrayClass(buffer)
    let shown = mathMin(length, ctx.maxItems)
    let hex = []
    for (let i = 0; i < shown; i++) {
      arrayPush(hex, stringPadStart(numberToString(bytes[i], HEX), HEX_BYTE_DIGITS, "0"))
    }
    if (shown < length) arrayPush(hex, more(length - shown))
    return `<${arrayJoin(hex, " ")}>`
  }

  function functionBase(fn) {
    let name = functionName(fn)
    let source = ""
    try {
      source = functionToString(fn)
    } catch {}
    if (stringStartsWith(source, "class")) {
      let base = `[class ${name || "(anonymous)"}`
      let parent = getPrototypeOf(fn)
      if (typeof parent === "function" && functionName(parent) !== "")
        base += ` extends ${functionName(parent)}`
      return `${base}]`
    }
    let kind = "Function"
    let tag = safeTag(fn)
    if (tag === "[object AsyncFunction]") kind = "AsyncFunction"
    else if (tag === "[object GeneratorFunction]") kind = "GeneratorFunction"
    else if (tag === "[object AsyncGeneratorFunction]") kind = "AsyncGeneratorFunction"
    return name === "" ? `[${kind} (anonymous)]` : `[${kind}: ${name}]`
  }

  function isError(value) {
    return inherits(value, errorPrototype) || safeTag(value) === "[object Error]"
  }

  // An error as its stack shows it: the name and message, then the frames
  // (the engine's stack holds the frames only), then its other own
  // properties, its cause and an AggregateError's errors. Its `message`,
  // `stack`, and a `name` the head already shows, are not printed again.
  function formatError(ctx, error, level) {
    let read = (key) => {
      try {
        return error[key]
      } catch {
        return undefined
      }
    }
    let name = read("name")
    let message = read("message")
    name = name === undefined ? "Error" : StringIntrinsic(name)
    message = message === undefined ? "" : StringIntrinsic(message)
    let head = name === "" ? message : message === "" ? name : `${name}: ${message}`
    if (level > ctx.depth) return `[${head}]`
    let stack = read("stack")
    let text = head
    if (typeof stack === "string" && stringTrim(stack) !== "") {
      let frames = stringTrimEnd(stack)
      text = stringStartsWith(frames, head) ? frames : `${head}\n${frames}`
    }
    let shown = (key, desc) =>
      key === "stack" ||
      key === "message" ||
      (key === "name" && typeof desc.value === "string" && stringIncludes(head, desc.value))
    let entries = propertyEntries(ctx, error, level, shown)
    let hidden = ["errors", "cause"]
    for (let i = 0; i < hidden.length; i++) {
      let key = hidden[i]
      let desc = getOwnPropertyDescriptor(error, key)
      if (desc !== undefined && !desc.enumerable && "value" in desc)
        arrayUnshift(entries, `[${key}]: ${formatValue(ctx, desc.value, level + 1, false)}`)
    }
    if (entries.length === 0) return text
    return reduce(ctx, level, entries, `${text} `, "{", "}")
  }

  // The class's own form, from its custom inspect method; undefined when it
  // has none, it threw, or it returned the value itself.
  function customForm(ctx, value, level) {
    let custom = protoData(value, INSPECT_CUSTOM)
    if (typeof custom !== "function" || custom === inspect) return undefined
    let result
    try {
      result = uncurry(custom)(value, ctx.depth - level, ctx.publicOptions, inspect)
    } catch {
      return undefined
    }
    if (typeof result === "string") return result
    if (result === value) return undefined
    if (result !== null && typeof result === "object") {
      let proto = getPrototypeOf(result)
      if (proto === objectPrototype || proto === null) {
        let name = constructorName(value) ?? "Object"
        let entries = propertyEntries(ctx, result, level)
        return reduce(ctx, level, entries, `${name} `, "{", "}")
      }
    }
    return formatValue(ctx, result, level, false)
  }

  function formatObject(ctx, value, level) {
    if (arrayIncludes(ctx.seen, value)) {
      let ref = mapGet(ctx.circular, value)
      if (ref === undefined) {
        ctx.refs++
        ref = ctx.refs
        mapSet(ctx.circular, value, ref)
      }
      return `[Circular *${ref}]`
    }
    let name = constructorName(value)
    let tag = tagOf(value)
    if (level > ctx.depth && !isError(value)) {
      if (isArray(value)) return "[Array]"
      return `[${name ?? (tag || "Object")}]`
    }
    let custom = customForm(ctx, value, level)
    if (custom !== undefined) return custom
    arrayPush(ctx.seen, value)
    let text
    try {
      text = formatRaw(ctx, value, level, name, tag)
    } finally {
      arrayPop(ctx.seen)
    }
    let ref = mapGet(ctx.circular, value)
    return ref === undefined ? text : `<ref *${ref}> ${text}`
  }

  function formatRaw(ctx, value, level, name, tag) {
    if (typeof value === "function") {
      let base = functionBase(value)
      let entries = propertyEntries(ctx, value, level)
      return entries.length === 0 ? base : reduce(ctx, level, entries, `${base} `, "{", "}")
    }
    if (isArray(value)) {
      let entries = arrayEntries(ctx, value, level)
      let extra = propertyEntries(ctx, value, level, isIndex)
      for (let i = 0; i < extra.length; i++) arrayPush(entries, extra[i])
      let prefix = name === "Array" ? "" : prefixOf(name, tag, "Array")
      return reduce(ctx, level, entries, prefix, "[", "]")
    }
    let typedName = uncurry(typedArrayTag)(value)
    if (typedName !== undefined) {
      let length = uncurry(typedArrayLength)(value)
      let entries = typedArrayEntries(ctx, value, length)
      return reduce(ctx, level, entries, `${name ?? typedName}(${length}) `, "[", "]")
    }
    if (branded(mapSize, value)) {
      let size = uncurry(mapSize)(value)
      let iterator = uncurry(mapEntries)(value)
      let entries = collectionEntries(ctx, iterator, mapIteratorNext, level, true, size)
      let extra = propertyEntries(ctx, value, level)
      for (let i = 0; i < extra.length; i++) arrayPush(entries, extra[i])
      return reduce(ctx, level, entries, `${name ?? "Map"}(${size}) `, "{", "}")
    }
    if (branded(setSize, value)) {
      let size = uncurry(setSize)(value)
      let iterator = uncurry(setValues)(value)
      let entries = collectionEntries(ctx, iterator, setIteratorNext, level, false, size)
      let extra = propertyEntries(ctx, value, level)
      for (let i = 0; i < extra.length; i++) arrayPush(entries, extra[i])
      return reduce(ctx, level, entries, `${name ?? "Set"}(${size}) `, "{", "}")
    }
    if (branded(weakMapHas, value, {})) return `${name ?? "WeakMap"} { <items unknown> }`
    if (branded(weakSetHas, value, {})) return `${name ?? "WeakSet"} { <items unknown> }`
    if (isError(value)) return formatError(ctx, value, level)
    let entries = propertyEntries(ctx, value, level)
    let base
    if (branded(dateGetTime, value)) {
      base = numberIsNaN(uncurry(dateGetTime)(value))
        ? "Invalid Date"
        : uncurry(dateToISOString)(value)
    } else if (branded(regExpSource, value)) {
      base = uncurry(regExpToString)(value)
    } else if (branded(arrayBufferByteLength, value)) {
      let length = uncurry(arrayBufferByteLength)(value)
      arrayUnshift(
        entries,
        `[Uint8Contents]: ${bufferContents(ctx, value, length)}`,
        `byteLength: ${length}`,
      )
      return reduce(ctx, level, entries, prefixOf(name, tag, "ArrayBuffer"), "{", "}")
    } else if (branded(dataViewByteLength, value)) {
      arrayUnshift(
        entries,
        `byteLength: ${uncurry(dataViewByteLength)(value)}`,
        `byteOffset: ${uncurry(dataViewByteOffset)(value)}`,
        `buffer: ${formatValue(ctx, uncurry(dataViewBuffer)(value), level + 1, false)}`,
      )
      return reduce(ctx, level, entries, prefixOf(name, tag, "DataView"), "{", "}")
    } else if (safeTag(value) === "[object Promise]") {
      arrayUnshift(entries, "<state unknown>")
      return reduce(ctx, level, entries, prefixOf(name, tag, "Promise"), "{", "}")
    } else {
      for (let i = 0; i < boxed.length; i++) {
        let kind = boxed[i][0]
        let valueOf = boxed[i][1]
        if (!branded(valueOf, value)) continue
        base = `[${kind}: ${formatValue(ctx, uncurry(valueOf)(value), level + 1, false)}]`
        if (kind === "String") entries = propertyEntries(ctx, value, level, isIndex)
        break
      }
    }
    if (base !== undefined)
      return entries.length === 0 ? base : reduce(ctx, level, entries, `${base} `, "{", "}")
    return reduce(ctx, level, entries, prefixOf(name, tag, "Object"), "{", "}")
  }

  function formatValue(ctx, value, level, top) {
    switch (typeof value) {
      case "string":
        return top && !ctx.quoteStrings ? value : quote(value, ctx)
      case "number":
        return objectIs(value, -0) ? "-0" : StringIntrinsic(value)
      case "bigint":
        return `${value}n`
      case "symbol":
        return symbolToString(value)
      case "boolean":
      case "undefined":
        return StringIntrinsic(value)
    }
    if (value === null) return "null"
    try {
      return formatObject(ctx, value, level)
    } catch {
      return safeTag(value)
    }
  }

  // A count from the options: a non-negative number, Infinity or null (no
  // limit) taken, anything else the default.
  function limit(value, fallback) {
    if (value === null) return Infinity
    return typeof value === "number" && value >= 0 ? value : fallback
  }

  // Node's `stylize(text, styleType)`: this printer has no colors, so the
  // text as it is. A custom inspect method written for Node calls it.
  function stylize(text) {
    return text
  }

  // `inspect(value, { depth, maxItems, maxString, breakLength, quoteStrings
  // })`: the value as text. A top-level string is printed as it is unless
  // `quoteStrings` is true.
  function inspect(value, options) {
    let read = (key) => {
      try {
        return options !== null && typeof options === "object" ? options[key] : undefined
      } catch {
        return undefined
      }
    }
    let ctx = {
      depth: limit(read("depth"), INSPECT_DEPTH),
      maxItems: limit(read("maxItems"), INSPECT_MAX_ITEMS),
      maxString: limit(read("maxString"), INSPECT_MAX_STRING),
      breakLength: limit(read("breakLength"), INSPECT_BREAK_LENGTH),
      quoteStrings: read("quoteStrings") === true,
      seen: [],
      circular: new MapIntrinsic(),
      refs: 0,
    }
    ctx.publicOptions = {
      depth: ctx.depth,
      maxItems: ctx.maxItems,
      maxString: ctx.maxString,
      breakLength: ctx.breakLength,
      stylize,
    }
    try {
      return formatValue(ctx, value, 0, true)
    } catch {
      return safeTag(value)
    }
  }

  // Give a class the custom inspect method: it prints the values of
  // `getters`, read through the instance, after `check(this)` (the class's
  // brand check, when it gives one).
  function define(prototype, getters, check) {
    defineProperty(prototype, INSPECT_CUSTOM, {
      value() {
        if (check !== undefined) check(this)
        let fields = {}
        for (let i = 0; i < getters.length; i++) fields[getters[i]] = this[getters[i]]
        return fields
      },
      writable: true,
      enumerable: false,
      configurable: true,
    })
  }

  // Give an iterable native class (Headers) the custom inspect method: it
  // prints its entries as an object, a repeated name as an array, after
  // `check(this)`, the class's brand check.
  function defineEntries(prototype, check) {
    defineProperty(prototype, INSPECT_CUSTOM, {
      value() {
        check(this)
        let fields = {}
        for (let [name, value] of this) {
          if (!hasOwn(fields, name)) fields[name] = value
          else if (isArray(fields[name])) arrayPush(fields[name], value)
          else fields[name] = [fields[name], value]
        }
        return fields
      },
      writable: true,
      enumerable: false,
      configurable: true,
    })
  }

  return { internals: { inspect, define, defineEntries } }
}
