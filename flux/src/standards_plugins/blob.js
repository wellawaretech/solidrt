// The File API's Blob and File, and the XMLHttpRequest standard's FormData.
// A per-engine source (plugins/js_source.rs), built once per context by
// blob.rs, which installs the three classes as globals and keeps
// `internals` for Rust. A Blob holds a native handle (blob.rs's BlobHandle
// over forge::blob::Blob: immutable parts, a memory buffer or a range of a
// file, shared by `slice` and by a File over the same bytes); the classes
// are JS so that an app can subclass them and File extends Blob. The bytes
// are read by the handle, and a file part that changed since the File was
// made fails the read with a "NotReadableError" DOMException.
//
// Left out, as packages/flux-types/standards/file.d.ts says: `endings:
// "native"`, `File.webkitRelativePath`, FileReader and FileList, a byte
// stream with BYOB readers from `stream()`, and `new FormData(form,
// submitter)`.
//
// deps: create(parts, type), which makes the native handle (blob.rs);
// webidl, the exports of webidl.js.
export default ({ create, webidl }) => {
  let {
    INSPECT,
    isObject,
    brand,
    promised,
    required,
    webIdl,
    pairIterable,
    dictionary,
    sequence,
    toUSV,
    toLongLong,
    toClampedLongLong,
    isBufferSource,
    isRefusedBuffer,
    viewBytes,
  } = webidl

  // Tokens only this source holds: `new Blob(FROM_HANDLE, handle)`, `new
  // File(FROM_HANDLE, { handle, name, lastModified })` and `new
  // FormData(FROM_ENTRIES, list)` adopt what Rust made, with no conversion.
  const FROM_HANDLE = {}
  const FROM_ENTRIES = {}
  // The name a Blob that is no File has as a FormData entry.
  const BLOB_ENTRY_NAME = "blob"

  // The `endings` member: "transparent" only; "native" is left out.
  function checkEndings(value, api) {
    if (value === undefined) return
    let endings = `${value}`
    if (endings === "native")
      throw new TypeError(
        `${api}: endings "native" is not supported; the bytes are kept as they are`,
      )
    if (endings !== "transparent")
      throw new TypeError(`${api}: endings must be "transparent" or "native"`)
  }

  // A sequence<BlobPart>: each part a Blob (its handle), a BufferSource
  // (its bytes, for the native side to copy), or a string. A resizable
  // ArrayBuffer and a view of a SharedArrayBuffer or of a resizable one are
  // no BufferSource, and the union refuses them (Web IDL); a
  // SharedArrayBuffer itself is converted as a string.
  function convertParts(parts, api) {
    if (parts === undefined) return []
    return sequence(parts, api, "parts", (part) => {
      let handle = handleOf(part)
      if (handle !== undefined) return handle
      if (isBufferSource(part)) return viewBytes(part)
      if (isRefusedBuffer(part))
        throw new TypeError(
          `${api}: a part cannot be a resizable ArrayBuffer or a view of a shared or resizable buffer`,
        )
      return toUSV(part)
    })
  }

  // Set by the classes' static blocks: the private fields stay private.
  let handleOf
  let isBlob
  let fileState
  let isFile
  let entriesOf
  let isFormData

  class Blob {
    #handle

    constructor(blobParts = undefined, options = undefined) {
      if (blobParts === FROM_HANDLE) {
        this.#handle = options
        return
      }
      let parts = convertParts(blobParts, "Blob")
      let bag = dictionary(options, "Blob")
      checkEndings(bag.endings, "Blob")
      let type = bag.type === undefined ? "" : `${bag.type}`
      this.#handle = create(parts, type)
    }

    get size() {
      brand(this, isBlob, "Blob.size")
      return this.#handle.size
    }

    get type() {
      brand(this, isBlob, "Blob.type")
      return this.#handle.type
    }

    // The bytes start..end (negative from the end, clamped to the size:
    // the handle's rule) as a new Blob of `contentType`, sharing these bytes.
    slice(start = undefined, end = undefined, contentType = undefined) {
      brand(this, isBlob, "Blob.slice")
      let from = start === undefined ? undefined : toClampedLongLong(start)
      let to = end === undefined ? undefined : toClampedLongLong(end)
      let type = contentType === undefined ? "" : `${contentType}`
      return new Blob(FROM_HANDLE, this.#handle.slice(from, to, type))
    }

    arrayBuffer() {
      return promised(() => {
        brand(this, isBlob, "Blob.arrayBuffer")
        return this.#handle.arrayBuffer()
      })
    }

    bytes() {
      return promised(() => {
        brand(this, isBlob, "Blob.bytes")
        return this.#handle.bytes()
      })
    }

    // The bytes as UTF-8, a BOM removed, U+FFFD for what is not UTF-8.
    text() {
      return promised(() => {
        brand(this, isBlob, "Blob.text")
        return this.#handle.text()
      })
    }

    // A ReadableStream of Uint8Array chunks over the bytes.
    stream() {
      brand(this, isBlob, "Blob.stream")
      return this.#handle.stream()
    }

    [INSPECT]() {
      brand(this, isBlob, "Blob")
      return { size: this.size, type: this.type }
    }

    static {
      isBlob = (value) => #handle in value
      handleOf = (value) => (isObject(value) && #handle in value ? value.#handle : undefined)
    }
  }
  webIdl(Blob, "Blob")

  class File extends Blob {
    #name
    #lastModified

    constructor(fileBits, fileName, options = undefined) {
      if (fileBits === FROM_HANDLE) {
        super(FROM_HANDLE, fileName.handle)
        this.#name = fileName.name
        this.#lastModified = fileName.lastModified
        return
      }
      required(arguments.length, 2, "File")
      let parts = convertParts(fileBits, "File")
      let name = toUSV(fileName)
      let bag = dictionary(options, "File")
      checkEndings(bag.endings, "File")
      let lastModified = bag.lastModified === undefined ? Date.now() : toLongLong(bag.lastModified)
      let type = bag.type === undefined ? "" : `${bag.type}`
      super(FROM_HANDLE, create(parts, type))
      this.#name = name
      this.#lastModified = lastModified
    }

    get name() {
      brand(this, isFile, "File.name")
      return this.#name
    }

    get lastModified() {
      brand(this, isFile, "File.lastModified")
      return this.#lastModified
    }

    [INSPECT]() {
      brand(this, isFile, "File")
      return { name: this.name, lastModified: this.lastModified, size: this.size, type: this.type }
    }

    static {
      isFile = (value) => #name in value
      fileState = (value) =>
        isObject(value) && #name in value
          ? { name: value.#name, lastModified: value.#lastModified }
          : undefined
    }
  }
  webIdl(File, "File")

  // A File over the bytes of `handle`.
  function makeFile(handle, name, lastModified) {
    return new File(FROM_HANDLE, { handle, name, lastModified })
  }

  // The XHR standard's "create an entry": the name as a USVString; a value
  // that is a Blob becomes a File ("blob" when it is no File), renamed when
  // a filename is given, over the same bytes; any other value a USVString.
  // `count` is the call's argument count: with a filename the value must
  // be a Blob (the overload that takes one).
  function makeEntry(name, value, filename, count, api) {
    let handle = handleOf(value)
    if (count > 2 && handle === undefined)
      throw new TypeError(`${api}: the value must be a Blob when a filename is given`)
    name = toUSV(name)
    if (handle === undefined) return [name, toUSV(value)]
    let file = fileState(value)
    if (file === undefined) {
      file = { name: BLOB_ENTRY_NAME, lastModified: Date.now() }
      value = makeFile(handle, file.name, file.lastModified)
    }
    if (filename !== undefined) value = makeFile(handle, toUSV(filename), file.lastModified)
    return [name, value]
  }

  class FormData {
    // [name, value] pairs, the value a string or a File. Changed in place
    // only: an iterator holds it.
    #list = []

    constructor(form = undefined, submitter = undefined) {
      if (form === FROM_ENTRIES) {
        this.#list = submitter
        return
      }
      if (form !== undefined)
        throw new TypeError("FormData: there are no form elements; construct it with no argument")
    }

    append(name, value, filename = undefined) {
      brand(this, isFormData, "FormData.append")
      required(arguments.length, 2, "FormData.append")
      this.#list.push(makeEntry(name, value, filename, arguments.length, "FormData.append"))
    }

    delete(name) {
      brand(this, isFormData, "FormData.delete")
      required(arguments.length, 1, "FormData.delete")
      name = toUSV(name)
      let list = this.#list
      for (let i = list.length - 1; i >= 0; i--) {
        if (list[i][0] === name) list.splice(i, 1)
      }
    }

    get(name) {
      brand(this, isFormData, "FormData.get")
      required(arguments.length, 1, "FormData.get")
      name = toUSV(name)
      let found = this.#list.find((entry) => entry[0] === name)
      return found === undefined ? null : found[1]
    }

    getAll(name) {
      brand(this, isFormData, "FormData.getAll")
      required(arguments.length, 1, "FormData.getAll")
      name = toUSV(name)
      return this.#list.filter((entry) => entry[0] === name).map((entry) => entry[1])
    }

    has(name) {
      brand(this, isFormData, "FormData.has")
      required(arguments.length, 1, "FormData.has")
      name = toUSV(name)
      return this.#list.some((entry) => entry[0] === name)
    }

    // Replace the first entry of the name and drop the others, or append.
    set(name, value, filename = undefined) {
      brand(this, isFormData, "FormData.set")
      required(arguments.length, 2, "FormData.set")
      let entry = makeEntry(name, value, filename, arguments.length, "FormData.set")
      let list = this.#list
      let first = list.findIndex((held) => held[0] === entry[0])
      if (first === -1) {
        list.push(entry)
        return
      }
      list[first] = entry
      for (let i = list.length - 1; i > first; i--) {
        if (list[i][0] === entry[0]) list.splice(i, 1)
      }
    }

    // The entries as an object, a repeated name as an array.
    [INSPECT]() {
      brand(this, isFormData, "FormData")
      let fields = {}
      for (let [name, value] of this.#list) {
        if (!Object.hasOwn(fields, name)) fields[name] = value
        else if (Array.isArray(fields[name])) fields[name].push(value)
        else fields[name] = [fields[name], value]
      }
      return fields
    }

    static {
      isFormData = (value) => #list in value
      entriesOf = (value) => (isObject(value) && #list in value ? value.#list : undefined)
    }
  }
  webIdl(FormData, "FormData")
  pairIterable(FormData, "FormData", (value, api) => {
    brand(value, isFormData, api)
    return entriesOf(value)
  })

  return {
    Blob,
    File,
    FormData,
    internals: {
      // The handle of a Blob (a File too), or undefined for anything else.
      handleOf,
      // [handle, name] of a File, or undefined for anything else.
      fileOf: (value) => {
        let state = fileState(value)
        return state === undefined ? undefined : [handleOf(value), state.name]
      },
      // A Blob over `handle`.
      blobFrom: (handle) => new Blob(FROM_HANDLE, handle),
      // A File over `handle`.
      fileFrom: (handle, name, lastModified) => makeFile(handle, name, lastModified),
      // The entries of a FormData for the encoder, each [name, string] or
      // [name, handle, filename], or undefined for anything else.
      entriesOf(value) {
        let list = entriesOf(value)
        if (list === undefined) return undefined
        return list.map(([name, entry]) =>
          typeof entry === "string"
            ? [name, entry]
            : [name, handleOf(entry), fileState(entry).name],
        )
      },
      // A FormData of entries, each [name, string] or [name, File].
      formFrom: (entries) => new FormData(FROM_ENTRIES, entries),
    },
  }
}
