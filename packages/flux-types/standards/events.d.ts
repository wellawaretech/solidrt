// The DOM Standard's Event, EventTarget and CustomEvent, the HTML
// Standard's MessageEvent, CloseEvent, ErrorEvent and PromiseRejectionEvent
// and reportError, and Web IDL's DOMException. Flux has no document, so
// every target has no parent: an event is dispatched at its target alone,
// the capture listeners first, then the others, and `bubbles` changes
// nothing. The global object is a target, for the events of uncaught
// errors and unhandled rejections.
//
// Left out: the legacy members `srcElement`, `returnValue`, `cancelBubble`,
// `initEvent`, `initCustomEvent` and `window.event`. `isTrusted` is a
// getter on the prototype, not an own property. An `ErrorEvent` the runtime
// fires has the defaults for `filename`, `lineno` and `colno` ("", 0, 0):
// the engine reports no position apart from the error's stack.

interface EventInit {
  bubbles?: boolean
  cancelable?: boolean
  composed?: boolean
}

/** An event, dispatched at an {@link EventTarget}. */
interface Event {
  /** The event's name. */
  readonly type: string
  /** The target it was dispatched at; null before its first dispatch. */
  readonly target: EventTarget | null
  /** The target whose listener runs now; null outside a dispatch. */
  readonly currentTarget: EventTarget | null
  /** `AT_TARGET` during a dispatch, `NONE` outside one. */
  readonly eventPhase: number
  readonly bubbles: boolean
  readonly cancelable: boolean
  readonly composed: boolean
  /** True once a listener cancelled a cancelable event. */
  readonly defaultPrevented: boolean
  /** True for an event the runtime dispatched, false for `dispatchEvent`. */
  readonly isTrusted: boolean
  /** When the event was created, in ms on the clock of `performance.now()`. */
  readonly timeStamp: number
  /** `[currentTarget]` during a dispatch, `[]` outside one. */
  composedPath(): EventTarget[]
  /** Cancel a cancelable event; no effect from a passive listener. */
  preventDefault(): void
  /** Stop the dispatch after the listeners of the current pass. */
  stopPropagation(): void
  /** Stop the dispatch after the current listener. */
  stopImmediatePropagation(): void
  readonly NONE: 0
  readonly CAPTURING_PHASE: 1
  readonly AT_TARGET: 2
  readonly BUBBLING_PHASE: 3
}

declare let Event: {
  prototype: Event
  new (type: string, eventInitDict?: EventInit): Event
  readonly NONE: 0
  readonly CAPTURING_PHASE: 1
  readonly AT_TARGET: 2
  readonly BUBBLING_PHASE: 3
}

interface EventListener {
  (event: Event): void
}

interface EventListenerObject {
  handleEvent(event: Event): void
}

type EventListenerOrEventListenerObject = EventListener | EventListenerObject

interface EventListenerOptions {
  /** Run in the capture pass, before the other listeners. Part of a listener's identity. */
  capture?: boolean
}

interface AddEventListenerOptions extends EventListenerOptions {
  /** Remove the listener after its first call. */
  once?: boolean
  /** The listener cannot cancel the event. */
  passive?: boolean
  /** Remove the listener when this signal aborts; an aborted signal adds none. */
  signal?: AbortSignal
}

/**
 * A target of events. Subclass it (`class Model extends EventTarget`) for
 * an object of your own that dispatches events.
 *
 * A listener that throws does not stop the dispatch: the error is reported
 * as an uncaught one (the global's `error` event first), and the next
 * listener runs. Adding the same listener with the same `capture` twice
 * adds it once.
 */
interface EventTarget {
  addEventListener(
    type: string,
    callback: EventListenerOrEventListenerObject | null,
    options?: AddEventListenerOptions | boolean,
  ): void
  removeEventListener(
    type: string,
    callback: EventListenerOrEventListenerObject | null,
    options?: EventListenerOptions | boolean,
  ): void
  /**
   * Dispatch `event` at this target. Returns false when a listener
   * cancelled it. Throws an "InvalidStateError" `DOMException` for an
   * event that is being dispatched.
   */
  dispatchEvent(event: Event): boolean
}

declare let EventTarget: {
  prototype: EventTarget
  new (): EventTarget
}

interface CustomEventInit<T = any> extends EventInit {
  detail?: T
}

/** An event with data of the app's own, `detail` (null by default). */
interface CustomEvent<T = any> extends Event {
  readonly detail: T
}

declare let CustomEvent: {
  prototype: CustomEvent
  new <T>(type: string, eventInitDict?: CustomEventInit<T>): CustomEvent<T>
}

interface MessageEventInit<T = any> extends EventInit {
  data?: T
  origin?: string
  lastEventId?: string
  source?: null
  ports?: never[]
}

/** A message: `data`, and where it came from. */
interface MessageEvent<T = any> extends Event {
  readonly data: T
  readonly origin: string
  readonly lastEventId: string
  /** Always null: flux has no windows or ports to name. */
  readonly source: null
  /** Always empty: flux has no message ports. */
  readonly ports: ReadonlyArray<never>
}

declare let MessageEvent: {
  prototype: MessageEvent
  new <T>(type: string, eventInitDict?: MessageEventInit<T>): MessageEvent<T>
}

interface CloseEventInit extends EventInit {
  wasClean?: boolean
  code?: number
  reason?: string
}

/** The end of a connection. */
interface CloseEvent extends Event {
  readonly wasClean: boolean
  readonly code: number
  readonly reason: string
}

declare let CloseEvent: {
  prototype: CloseEvent
  new (type: string, eventInitDict?: CloseEventInit): CloseEvent
}

interface ErrorEventInit extends EventInit {
  message?: string
  filename?: string
  lineno?: number
  colno?: number
  error?: any
}

/** An error, with the thrown value as `error` (null by default). */
interface ErrorEvent extends Event {
  readonly message: string
  readonly filename: string
  readonly lineno: number
  readonly colno: number
  readonly error: any
}

declare let ErrorEvent: {
  prototype: ErrorEvent
  new (type: string, eventInitDict?: ErrorEventInit): ErrorEvent
}

interface PromiseRejectionEventInit extends EventInit {
  promise: Promise<any>
  reason?: any
}

/** A rejected promise and its reason. */
interface PromiseRejectionEvent extends Event {
  readonly promise: Promise<any>
  readonly reason: any
}

declare let PromiseRejectionEvent: {
  prototype: PromiseRejectionEvent
  new (type: string, eventInitDict: PromiseRejectionEventInit): PromiseRejectionEvent
}

/**
 * Web IDL's error type, what the standards name for their failures by
 * `name`: "AbortError", "TimeoutError", "InvalidStateError",
 * "NotSupportedError", "NotAllowedError", "NotFoundError", ... It is an
 * `Error`. The runtime's own rejections that a standard names are
 * `DOMException`s.
 */
interface DOMException extends Error {
  readonly name: string
  readonly message: string
  /** The legacy numeric code of the name; 0 for a name without one. */
  readonly code: number
}

declare let DOMException: {
  prototype: DOMException
  new (message?: string, name?: string): DOMException
}

/**
 * Report `e` as an uncaught error: the global's `error` event first, then,
 * when no listener cancelled it, the log and the host (an error screen, an
 * isolate's parent, a failed test).
 */
declare function reportError(e: any): void

/** The events of the global object. */
interface GlobalEventMap {
  /**
   * An uncaught error: a throw in a listener, a timer or another callback,
   * at the program's top level (or a rejected top-level `await`), or
   * `reportError`. Cancelable: `preventDefault()` marks it handled, and
   * it reaches neither the log nor the host. A throw inside an `error`
   * listener goes to the host, with no second event.
   */
  error: ErrorEvent
  /**
   * A promise rejected and still had no handler at the next microtask
   * checkpoint: the first point the job queue is dry after the rejection,
   * whatever else runs (a timer, a server, a socket). One event per
   * promise, in the order they rejected. Cancelable: `preventDefault()`
   * marks it handled, and it reaches neither the log nor the host.
   */
  unhandledrejection: PromiseRejectionEvent
  /**
   * A promise reported by `unhandledrejection` got a handler later; fired
   * at the next checkpoint.
   */
  rejectionhandled: PromiseRejectionEvent
}

declare function addEventListener<K extends keyof GlobalEventMap>(
  type: K,
  listener: (this: typeof globalThis, event: GlobalEventMap[K]) => any,
  options?: AddEventListenerOptions | boolean,
): void
declare function addEventListener(
  type: string,
  listener: EventListenerOrEventListenerObject | null,
  options?: AddEventListenerOptions | boolean,
): void
declare function removeEventListener<K extends keyof GlobalEventMap>(
  type: K,
  listener: (this: typeof globalThis, event: GlobalEventMap[K]) => any,
  options?: EventListenerOptions | boolean,
): void
declare function removeEventListener(
  type: string,
  listener: EventListenerOrEventListenerObject | null,
  options?: EventListenerOptions | boolean,
): void
declare function dispatchEvent(event: Event): boolean

/**
 * The handler of the global's `error` event, called as HTML calls it:
 * with the message, the source (""), the line and column (0) and the
 * thrown value. Returning true cancels the event.
 */
declare var onerror:
  ((message: string, source: string, lineno: number, colno: number, error: any) => any) | null
/** The handler of `unhandledrejection`; returning false cancels the event. */
declare var onunhandledrejection:
  ((this: typeof globalThis, event: PromiseRejectionEvent) => any) | null
/** The handler of `rejectionhandled`. */
declare var onrejectionhandled:
  ((this: typeof globalThis, event: PromiseRejectionEvent) => any) | null
