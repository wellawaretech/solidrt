// navigator.clipboard: the clipboard, text and a PNG image. Solidrt
// semantics on the standard shape: no permissions model and no clipboard
// events (a single known app does not ask itself for permission), and an
// image is one item with the one type "image/png". Every call returns a promise, and
// every failure rejects; only the ClipboardItem constructor throws.
//
// GUI builds only (the clipboard belongs to the windowing platform): a
// headless flux has `navigator` (navigator.d.ts) but no
// `navigator.clipboard` and no `ClipboardItem`, so `"clipboard" in
// navigator` is the check for text. Whether an image works is
// `Flux.availability("clipboard-image")`: "available" on Linux, macOS and
// Windows, "unavailable" elsewhere (Android); that is the one check for it,
// there is no `ClipboardItem.supports()`. Offer image copy and paste unless
// it is "unavailable"; a call there rejects with a "NotSupportedError"
// `DOMException`.
//
// Left out: the ClipboardItem constructor's `options` argument and its
// `presentationStyle` (there is one way to hold an item, no "inline" or
// "attachment" to choose), and `ClipboardItem.supports()` (above).
// `Clipboard` is not an `EventTarget`: there are no clipboard events.
//
// `ClipboardItem` is a native class: a construction whose `newTarget` is
// not the class or a subclass of it (`Reflect.construct(ClipboardItem,
// [items], Object)`) throws the `TypeError` of a call without `new`, where
// the standard constructs; the engine binding cannot tell the two apart.
//
// On Linux the app serves what it copied: a copy, text included, is gone
// when the app exits unless a clipboard manager took it over. On macOS an
// image is served by the app too, when another app pastes, so an image
// copy there is likely gone when the app exits; text is written at once
// and stays.
//
// Under `sol test` the clipboard is the engine's own, never the OS's, and
// "clipboard-image" reads "available" whatever the platform: a test reads
// what the app wrote (`app.clipboard()`) and puts what the app pastes
// (`app.setClipboard()`). A dev client writes the OS clipboard and keeps
// the app's last write for an agent to read back.
//
// ```ts
// let png = new Blob([encodeImage(await captureSnapshot(boardNode))], { type: "image/png" })
// await navigator.clipboard.write([new ClipboardItem({ "image/png": png })])
//
// let items = await navigator.clipboard.read()
// if (items.length > 0) {
//   let image = decodeImage(await (await items[0].getType("image/png")).bytes())
// }
// ```

/**
 * Typed data for the clipboard: a MIME type to a `Blob` each (file.d.ts),
 * as the Clipboard API has it.
 */
declare class ClipboardItem {
  /**
   * An item of `record`: per type, a Blob (its bytes shared; a Blob is
   * immutable, so the item is a snapshot), a string (its UTF-8 as a Blob
   * of that type), or a promise of either (any thenable, as the standard
   * takes one). Any other value is taken as the standard takes it, as a
   * promise resolved with it. A value a promise fulfills with is converted
   * as the standard converts it to a string or a Blob: a Blob as it is,
   * anything else through its string form (`42` as "42"), as a Blob of
   * the type. Bytes are no Blob (a `Uint8Array` is "1,2"): wrap them in
   * one. Any type string is taken here; `write` takes only an item with
   * the one type "image/png". Throws a TypeError for a non-object, an
   * empty record, or a type that is not valid text (a lone surrogate). A
   * thenable is resolved as a promise resolves one (its `then` read once):
   * one whose `then` throws, on the read or the call, or rejects is a
   * promise that rejected.
   */
  constructor(record: Record<string, string | Blob | PromiseLike<string | Blob>>)
  /** The item's types, in the record's order (a frozen array). */
  readonly types: readonly string[]
  /**
   * Resolves to the Blob of `type` once its value settled: a Blob value
   * with its own type, a string as a Blob of `type`. Rejects with a
   * TypeError for a type that is not a string or a value with no string
   * form (a Symbol, a `toString` that throws: its message kept), and with
   * a "NotFoundError"
   * `DOMException` for a type the item does not hold or whose promise
   * rejected.
   */
  getType(type: string): Promise<Blob>
}

/** A list of clipboard items, what `read` resolves to and `write` takes. */
type ClipboardItems = ClipboardItem[]

interface Clipboard {
  /**
   * Resolves to the clipboard's text, "" when the clipboard is empty or
   * holds no text (an image, after `write`). Rejects on platform failure.
   */
  readText(): Promise<string>
  /**
   * Replaces the clipboard's content with `text`; an empty text clears
   * it. Rejects with a TypeError for a non-string; rejects for a text
   * with a NUL character, under `sol test` too; and rejects on platform
   * failure.
   */
  writeText(text: string): Promise<void>
  /**
   * Resolves to the clipboard's image: one item with the one type
   * "image/png" when the clipboard holds an image, an empty list when it
   * does not. Text is never reported here (`readText` reads it). On
   * Windows a bitmap (what the PrintScreen key copies) is read as PNG too.
   *
   * Rejects with a "NotSupportedError" `DOMException` where
   * `Flux.availability("clipboard-image")` is "unavailable", and on
   * platform failure.
   */
  read(): Promise<ClipboardItems>
  /**
   * Replaces the clipboard's content, text included, with a PNG image:
   * `readText` resolves "" after it. `items` is exactly one item with the
   * one type "image/png", its Blob a PNG file (`encodeImage` writes
   * one), read here (a promise of it awaited first). The bytes stay in
   * memory until the clipboard is next replaced.
   *
   * Rejects with a TypeError for no item, several, an item with another
   * type, or bytes that are not a PNG; with a "NotAllowedError"
   * `DOMException` when the item's promise rejected, and a
   * "NotReadableError" one for a File whose file changed; then with a "NotSupportedError"
   * `DOMException` where `Flux.availability("clipboard-image")` is
   * "unavailable"; and on platform failure.
   */
  write(items: ClipboardItems): Promise<void>
}

interface Navigator {
  readonly clipboard: Clipboard
}
