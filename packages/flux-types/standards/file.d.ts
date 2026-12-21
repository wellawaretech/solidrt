// Blob and File, as the W3C File API defines them, and FormData, as the
// WHATWG XMLHttpRequest standard defines it. A Blob is immutable bytes the
// runtime holds: in memory, or a range of a file on disk that is read only
// when it is used (`file(path).blob()` in flux:fs). `slice`, a File over a
// Blob and a FormData entry share the bytes; nothing is copied until a read.
// All three are classes an app can extend.
//
// A Blob is a body for `fetch`, `Request` and `Response` (sent with a
// `Content-Length`, its `type` as the default `Content-Type`), and so is a
// FormData (sent as `multipart/form-data`); `blob()` and `formData()` read
// a body back (fetch.d.ts). `FluxFile.write` and `append` take a Blob, and a
// ClipboardItem holds Blobs.
//
// A File from disk is a snapshot: a read after the file changed (another
// size or modification time, or the file gone) rejects with a
// "NotReadableError" `DOMException`, and so does a stream read, an upload
// or a write of it.
//
// Left out:
// - `new FormData(form, submitter)`: there are no form elements. Any
//   argument but `undefined` throws a TypeError.
// - `endings: "native"` throws a TypeError; "transparent" (the default) is
//   taken. The bytes are kept as they are. `EndingType` is narrowed to it.
// - `File.webkitRelativePath`, `FileReader` and `FileList`: the promise
//   methods of Blob replace the reader.
// - `stream()` gives a default `ReadableStream` of `Uint8Array` chunks, not
//   a byte stream with BYOB readers (streams.d.ts has none).
// - `URL.createObjectURL` and `URL.revokeObjectURL` (url.d.ts): no API
//   takes a blob URL; images take bytes, media a FluxFile, and a Blob is a
//   `fetch` body as it is.
// - A Blob as a media source (`video.open`, an audio stream, which take a
//   FluxFile), over the isolate link, or in `structuredClone`.

/**
 * How line endings in a string part are written. Narrowed from the
 * standard: "transparent" only, the bytes kept as they are; "native"
 * throws a `TypeError`.
 */
type EndingType = "transparent"

/** A part of a new Blob: bytes (copied), another Blob (shared), or text (as UTF-8). */
type BlobPart = BufferSource | Blob | string

interface BlobPropertyBag {
  /**
   * The Blob's MIME type. Lower-cased; a type with a character outside
   * U+0020 to U+007E is "".
   */
  type?: string
  /** "transparent" only: "native" throws a TypeError ({@link EndingType}). */
  endings?: EndingType
}

interface FilePropertyBag extends BlobPropertyBag {
  /** Milliseconds since the epoch. Default: now. */
  lastModified?: number
}

/** Immutable bytes and a MIME type. */
declare class Blob {
  /**
   * The parts one after the other. A part that is no `BufferSource` and no
   * Blob is converted to a string. Throws a TypeError when `blobParts` is
   * not a sequence, and for a part that is a resizable ArrayBuffer or a
   * view of a shared or a resizable buffer (no `BufferSource`, as Web IDL
   * says; a SharedArrayBuffer itself is converted to a string).
   */
  constructor(blobParts?: Iterable<BlobPart>, options?: BlobPropertyBag)
  /** The number of bytes. */
  readonly size: number
  /** The MIME type, lower case, or "". */
  readonly type: string
  /**
   * The bytes from `start` to `end` (negative: from the end; clamped to the
   * size) as a new Blob of `contentType` (default ""), sharing these
   * bytes. A File's slice is a Blob.
   */
  slice(start?: number, end?: number, contentType?: string): Blob
  /** The bytes, in a new `ArrayBuffer`. */
  arrayBuffer(): Promise<ArrayBuffer>
  /** The bytes, in a new `Uint8Array`. */
  bytes(): Promise<Uint8Array>
  /**
   * The bytes as UTF-8: a leading BOM removed, U+FFFD for each sequence
   * that is not UTF-8.
   */
  text(): Promise<string>
  /** The bytes as a stream of `Uint8Array` chunks. */
  stream(): ReadableStream<Uint8Array>
}

/** A Blob with a name and a modification time. */
declare class File extends Blob {
  constructor(fileBits: Iterable<BlobPart>, fileName: string, options?: FilePropertyBag)
  /** The file name, without a path. */
  readonly name: string
  /** Milliseconds since the epoch: the file's modification time, or when the File was made. */
  readonly lastModified: number
}

/** The value of a FormData entry: text, or a File. */
type FormDataEntryValue = string | File

/**
 * Name and value pairs for a `multipart/form-data` or
 * `application/x-www-form-urlencoded` body, in order; a name can repeat.
 * Iteration is live: an entry added while iterating is visited.
 */
declare class FormData {
  /** An empty form. Any argument but `undefined` throws a TypeError. */
  constructor()
  /** Add a text entry. */
  append(name: string, value: string): void
  /**
   * Add a file entry: a File keeps its name unless `filename` is given; a
   * Blob that is no File becomes a File named "blob". The bytes are shared.
   */
  append(name: string, value: Blob, filename?: string): void
  /** Add a text or a file entry, as the two forms above. */
  append(name: string, value: string | Blob): void
  /** Remove every entry of `name`. */
  delete(name: string): void
  /** The value of the first entry of `name`, or null. */
  get(name: string): FormDataEntryValue | null
  /** The values of every entry of `name`, in order. */
  getAll(name: string): FormDataEntryValue[]
  /** Whether an entry of `name` exists. */
  has(name: string): boolean
  /** Replace the first entry of `name` and remove the others, or add one. */
  set(name: string, value: string): void
  set(name: string, value: Blob, filename?: string): void
  set(name: string, value: string | Blob): void
  /** Call `callback(value, name, form)` for each entry, in order. */
  forEach(
    callback: (value: FormDataEntryValue, name: string, form: FormData) => void,
    thisArg?: any,
  ): void
  entries(): IterableIterator<[string, FormDataEntryValue]>
  keys(): IterableIterator<string>
  values(): IterableIterator<FormDataEntryValue>
  [Symbol.iterator](): IterableIterator<[string, FormDataEntryValue]>
}
