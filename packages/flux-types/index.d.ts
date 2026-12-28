/// <reference path="./modules/process.d.ts" />
/// <reference path="./modules/tty.d.ts" />
/// <reference path="./modules/path.d.ts" />
/// <reference path="./modules/http.d.ts" />
/// <reference path="./modules/fs.d.ts" />
/// <reference path="./modules/sqlite.d.ts" />
/// <reference path="./modules/subprocess.d.ts" />
/// <reference path="./modules/svg.d.ts" />
/// <reference path="./modules/image.d.ts" />
/// <reference path="./modules/p2p.d.ts" />
/// <reference path="./modules/net.d.ts" />
/// <reference path="./modules/ssh.d.ts" />
/// <reference path="./modules/discovery.d.ts" />
/// <reference path="./modules/mdns.d.ts" />
/// <reference path="./modules/wasm.d.ts" />
/// <reference path="./modules/isolate.d.ts" />
/// <reference path="./modules/link.d.ts" />
/// <reference path="./modules/haptics.d.ts" />
/// <reference path="./modules/wake.d.ts" />
/// <reference path="./modules/notify.d.ts" />
/// <reference path="./modules/test.d.ts" />

// Web-standard globals. The runtime is QuickJS, not a browser or Node, so it
// ships no lib.dom / @types/bun: these declarations are the sole source for
// console, timers, the encoders, base64, URL and URLSearchParams, fetch and
// the Fetch types, Blob, File and FormData, the streams and the compression
// streams, WebSocket, AbortController and AbortSignal, Event, EventTarget and
// the event classes, DOMException and reportError, crypto (getRandomValues,
// randomUUID, subtle) with Crypto, SubtleCrypto and CryptoKey, navigator (its
// languages, share and permissions) and the clipboard.
/// <reference path="./standards/console.d.ts" />
/// <reference path="./standards/time.d.ts" />
/// <reference path="./standards/text.d.ts" />
/// <reference path="./standards/streams.d.ts" />
/// <reference path="./standards/compression.d.ts" />
/// <reference path="./standards/base64.d.ts" />
/// <reference path="./standards/url.d.ts" />
/// <reference path="./standards/fetch.d.ts" />
/// <reference path="./standards/file.d.ts" />
/// <reference path="./standards/websocket.d.ts" />
/// <reference path="./standards/abort.d.ts" />
/// <reference path="./standards/events.d.ts" />
/// <reference path="./standards/crypto.d.ts" />
/// <reference path="./standards/navigator.d.ts" />
/// <reference path="./standards/share.d.ts" />
/// <reference path="./standards/clipboard.d.ts" />

// GUI capabilities (present only on a gui-enabled runtime). rendertree/camera/
// microphone/gpu are flux:* modules like the rest; requestAnimationFrame stays a
// global (web-standard name). flux:rendertree is the render-tree bridge the
// renderer drives; displaying the built tree (renderFrame) is the runner's
// concern: sol:render, below.
/// <reference path="./gui/rendertree.d.ts" />
/// <reference path="./gui/camera.d.ts" />
/// <reference path="./gui/microphone.d.ts" />
/// <reference path="./gui/audio.d.ts" />
/// <reference path="./gui/gpu.d.ts" />
/// <reference path="./gui/spatial.d.ts" />
/// <reference path="./gui/font.d.ts" />
/// <reference path="./gui/video.d.ts" />
/// <reference path="./gui/dialog.d.ts" />
/// <reference path="./gui/raf.d.ts" />
/// <reference path="./gui/test.d.ts" />

// The SolidRT runner's modules (the "sol:*" surface), provided by lattice, the
// layer over flux that runs an app: present on the solidrt client and on any
// custom runtime built over lattice, absent on the bare flux binary, where an
// import of one fails to resolve. Declared here rather than in a package of
// their own: every lattice-targeted project already names this package in its
// tsconfig `types`, and the gui section above already declares surface a given
// build may lack, so a second package would buy only a name boundary. Each
// file's header says which builds have its module.
/// <reference path="./lattice/events.d.ts" />
/// <reference path="./lattice/app.d.ts" />
/// <reference path="./lattice/dev.d.ts" />
/// <reference path="./lattice/apps.d.ts" />
/// <reference path="./lattice/render.d.ts" />
/// <reference path="./lattice/test.d.ts" />

declare let Flux: {
  /** The flux runtime version. */
  version: string
  /**
   * Feature names this build/runtime provides. Branch on them rather than
   * on the OS, e.g. `Flux.capabilities.includes("subprocess")`.
   *
   * The list holds build facts: the modules compiled into this runtime,
   * minus the names the project declared it does not use (`"uses"` in its
   * package.json `solidrt` key). It is frozen and is the same for the whole
   * process. Platform facts (whether a device or a service is there) and the
   * user's permission are separate questions, and they are not in this
   * list: a name here means the module is present, not that a call to it
   * succeeds.
   */
  capabilities: readonly string[]
  /**
   * Whether this device, platform and session provide the named facility
   * now: "link", "dialog", "share", "clipboard-image", "haptics",
   * "camera", "microphone", "audio", "video-encode", "wake", "notify" or
   * "discovery".
   * Throws a `TypeError` on another name. "unknown" means not settled yet,
   * or only a call can tell. Offer the feature unless it is "unavailable",
   * and handle the call's `NotSupportedError`. The sticky `availability` event on `sol:events`
   * carries the whole map and fires when a state changes.
   */
  availability(name: string): "available" | "unavailable" | "unknown"
  /**
   * The user's standing answer on the named permission: "camera",
   * "microphone", "exact-wake" (waking the app at the exact time of a
   * scheduled wake; "granted" or "denied", never "prompt", and asked for
   * by an exact `scheduleWake` from `flux:wake`), "notify" (showing a
   * notification; asked for by the first `notify` from `flux:notify`) or
   * "alarm" (an alarm notification over the lock screen; "granted" or
   * "denied", asked for by a `notify` of the alarm kind). Throws a
   * `TypeError` on another name, and on a name the app's project declared
   * it does not use (`uses.camera: false`; `exact-wake` and `alarm` are
   * off unless declared): that is a packaging fact, not a permission
   * state. "granted": an open is
   * expected to stream. "denied": the user refused; an open fails until
   * they allow it in the system settings. "prompt": not answered yet; the
   * OS asks at the next open (macOS before the first open, Android before
   * the first request, the camera inside a Flatpak sandbox). Where a
   * platform has no prompt for a name (Linux outside a sandbox) the state
   * is "granted"; Windows reads its privacy switches, "granted" or
   * "denied", never "prompt". There is no request call: opening the device
   * is the request, and a refused open settles the state to "denied". The
   * sticky `permission` event on `sol:events` carries the whole map and
   * fires when a state changes.
   */
  permission(name: string): "granted" | "denied" | "prompt"
}
