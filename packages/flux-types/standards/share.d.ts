// navigator.share: the platform's share sheet, which hands files and a text
// to another app the user picks (a messenger, mail, a cloud drive). Solidrt
// semantics on the web's shape: no user-gesture rule (one known app) and no
// canShare() (`Flux.availability("share")` says it). `files` holds `File`s,
// as the standard: a sheet hands over a location, so a File with none is
// written to a file first (see {@link ShareData.files}).
// Android only, for now.
// `navigator.share` is defined on every build; whether this platform can
// show a sheet is `Flux.availability("share")`, "available" or
// "unavailable". Offer the Share button unless it is "unavailable"; a call
// there rejects with a "NotSupportedError" `DOMException`. Under `sol test`
// it reads "available" everywhere, and a share is recorded instead of a
// sheet showing (`app.requestedShares()`). A dev client shows the sheet and
// records the share too, for an agent to read back.

type ShareData = {
  /** The subject a target may use (a mail's subject line). */
  title?: string
  text?: string
  /** Sent after the text, on a line of its own. */
  url?: string
  /**
   * Files to hand over, each with its `name` and its `type` (a File without
   * a type gets one from its name's extension). The target gets a
   * reference, not the bytes, and reads them when it likes (a messenger
   * uploads in the background, a mail app reads at send).
   *
   * A File over a whole file, as `await file(path).blob()` gives one for a
   * file in app storage or a document a file dialog picked, goes by that
   * file's location: it must stay in place after the call resolves (reuse a
   * fixed name the next share overwrites, or clean up much later, never
   * right after the `await`), and it has no size limit.
   *
   * Any other File (bytes in memory, a slice, a join of parts) is first
   * written to a file of its own, with the File's name, in the runtime's
   * folder `solidrt-share` of the app's cache folder; at most 256 MiB for
   * one share together (`SHARE_STAGING_MAX_BYTES`; more rejects with a
   * `TypeError` that names it). The name is made safe for every platform:
   * a separator or a reserved character becomes `_`, trailing dots and
   * spaces go, a Windows device name (`CON`, `com1.txt`, `CONIN$`) gets a
   * `_` before it, and a name is cut to 200 bytes, its extension kept when
   * it fits beside the name's first character. The file
   * is given to the sheet with the File's `type` (its MIME essence). The
   * sheet is claimed first: a share refused for no sheet or another one
   * open writes nothing. The files of a share the sheet did not take
   * (cancelled, failed) are removed when it settles; the others stay until
   * the second later share that writes files: the next one keeps them, as
   * a target may still read them, so at most two shares' files are held.
   * For a larger file, write it to app storage and share its `blob()`. A
   * bare `flux` script has no cache folder: such a share rejects there.
   */
  files?: File[]
}

interface Navigator {
  /**
   * Opens the platform's share sheet with `data`. Resolves once the sheet
   * accepted the share: on Android, when the user picked a target app or
   * used one of the sheet's own actions (Copy). Rejects with a `DOMException`:
   * an "AbortError" when the user closed the sheet without picking, where the
   * platform reports a dismissal (Android does), and when the app's
   * activity finished with the sheet open; with an
   * "InvalidStateError" while another sheet is open. Says nothing about
   * whether the target app finished the send.
   *
   * Throws a TypeError for data with nothing to share, a field of the
   * wrong type, or a file that is not a `File` (a flux:fs handle included:
   * share `await f.blob()`); rejects with one for a file outside app
   * storage that no file dialog picked, and for Files to write over the
   * limit. Rejects with a "NotReadableError" `DOMException` for a File from
   * disk whose file changed since, when it has to be written; with a
   * "NotSupportedError" `DOMException` where the platform has no share
   * sheet (`Flux.availability("share")` is "unavailable").
   *
   * ```ts
   * let png = new File([encodeImage(await captureSnapshot(boardNode))], "board.png", { type: "image/png" })
   * try {
   *   await navigator.share({ text: "My board", files: [png] })
   * } catch (e) {
   *   if ((e as Error).name !== "AbortError") throw e
   * }
   * ```
   */
  share(data: ShareData): Promise<void>
}
