// TextEncoder and TextDecoder, as the Encoding Standard defines them. The
// decoder knows every encoding and label the standard lists (utf-8,
// windows-1252 by its label "latin1", utf-16le, shift_jis, gbk, ...); the
// encoder is UTF-8 only, as the standard says. Their stream forms,
// TextEncoderStream / TextDecoderStream, are in streams.d.ts.
//
// The bytes a decoder takes are an `AllowSharedBufferSource`: an
// `ArrayBuffer` or a `SharedArrayBuffer`, or a view of one. A resizable
// buffer, or a view of one, is a `TypeError` (Web IDL: the type carries no
// [AllowResizable]); so is a `encodeInto` destination over one.
//
// One deviation: both are native classes, and a construction whose
// `newTarget` is not the class or a subclass of it
// (`Reflect.construct(TextDecoder, [], Object)`) throws the `TypeError` of
// a call without `new`, where the standard constructs; the engine binding
// cannot tell the two apart.

/** What {@link TextEncoder.encodeInto} returns. */
interface TextEncoderEncodeIntoResult {
  /** The UTF-16 code units of the source taken. */
  read: number
  /** The bytes written to the destination. */
  written: number
}

/**
 * Bytes a decoder takes: an `ArrayBuffer` or a `SharedArrayBuffer`, or a
 * typed array or `DataView` over one, none resizable. Its viewed bytes are
 * copied.
 */
type AllowSharedBufferSource = ArrayBufferLike | ArrayBufferView

interface TextEncoder {
  /** Always "utf-8". */
  readonly encoding: string
  /** Encode `input` (default "") to its UTF-8 bytes; a lone surrogate as U+FFFD. */
  encode(input?: string): Uint8Array
  /**
   * Encode `source` into `destination` in place, as many whole characters
   * as fit: `read` counts the UTF-16 code units of `source` taken,
   * `written` the bytes written. `destination` may view a
   * `SharedArrayBuffer`; one over a resizable buffer throws a `TypeError`.
   * One over a detached buffer has no room: `{ read: 0, written: 0 }`.
   */
  encodeInto(source: string, destination: Uint8Array): TextEncoderEncodeIntoResult
}

declare let TextEncoder: {
  prototype: TextEncoder
  new (): TextEncoder
}

/** Options for the {@link TextDecoder} constructor. */
interface TextDecoderOptions {
  /** Throw a TypeError on a malformed sequence instead of substituting U+FFFD. */
  fatal?: boolean
  /** Keep a leading byte-order mark instead of removing it. */
  ignoreBOM?: boolean
}

/** Options for {@link TextDecoder.decode}. */
interface TextDecodeOptions {
  /** Hold the bytes of a character cut off at the end for the next call. */
  stream?: boolean
}

interface TextDecoder {
  /** The encoding's name, lower case: "utf-8", "windows-1252", "shift_jis", ... */
  readonly encoding: string
  readonly fatal: boolean
  readonly ignoreBOM: boolean
  /**
   * Decode `input` (an `AllowSharedBufferSource`; default empty) to a
   * string. A BOM of the decoder's own encoding is removed
   * unless `ignoreBOM`. With `{ stream: true }`, the bytes of a character
   * cut off at the end are held for the next call; without it the decoder
   * flushes them and starts over.
   */
  decode(input?: AllowSharedBufferSource, options?: TextDecodeOptions): string
}

declare let TextDecoder: {
  prototype: TextDecoder
  /**
   * A decoder for `label` (default "utf-8"), any label of the Encoding
   * Standard, matched without case and surrounding whitespace. An unknown
   * label, and "replacement", throw a RangeError.
   */
  new (label?: string, options?: TextDecoderOptions): TextDecoder
}
