// The DOM Standard's abort primitives. An `AbortSignal` is an
// `EventTarget`: it fires one `abort` event, to its listeners and its
// `onabort` handler in the order they were added. The default abort reason
// is an "AbortError" `DOMException`.

interface AbortSignalEventMap {
  abort: Event
}

interface AbortSignal extends EventTarget {
  /** True once the signal has been aborted. */
  readonly aborted: boolean
  /** The abort reason; `undefined` until aborted. */
  readonly reason: any
  /** The handler of the `abort` event, one listener among the others. */
  onabort: ((this: AbortSignal, event: Event) => any) | null
  /** Throws `reason` if the signal is aborted; no-op otherwise. */
  throwIfAborted(): void
  addEventListener<K extends keyof AbortSignalEventMap>(
    type: K,
    listener: (this: AbortSignal, event: AbortSignalEventMap[K]) => any,
    options?: AddEventListenerOptions | boolean,
  ): void
  addEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: AddEventListenerOptions | boolean,
  ): void
  removeEventListener<K extends keyof AbortSignalEventMap>(
    type: K,
    listener: (this: AbortSignal, event: AbortSignalEventMap[K]) => any,
    options?: EventListenerOptions | boolean,
  ): void
  removeEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: EventListenerOptions | boolean,
  ): void
}

declare let AbortSignal: {
  prototype: AbortSignal
  /** An already aborted signal, with `reason` (default: an "AbortError" `DOMException`). */
  abort(reason?: any): AbortSignal
  /**
   * A signal that aborts with a "TimeoutError" `DOMException` after
   * `milliseconds`, a whole number from 0 to 2^53 - 1 (a fraction is cut
   * off; anything else throws a `TypeError`). The time runs on the timer
   * queue of `setTimeout`. The timeout does not keep the engine running:
   * the work it bounds (a fetch, a call) does. A program whose only work
   * left is a pending timeout ends.
   */
  timeout(milliseconds: number): AbortSignal
  /**
   * A signal that aborts when the first of `signals` does, with its
   * reason; aborted at once when one of them already is. The signals are
   * held weakly: the result stays alive through them while it has an
   * `abort` listener.
   */
  any(signals: Iterable<AbortSignal>): AbortSignal
}

declare class AbortController {
  /** The controller's signal; the same object on every read. */
  readonly signal: AbortSignal
  /**
   * Abort the signal with `reason` (default: an "AbortError"
   * `DOMException`) and fire its `abort` event. Aborting an already
   * aborted signal is a no-op.
   */
  abort(reason?: any): void
}
