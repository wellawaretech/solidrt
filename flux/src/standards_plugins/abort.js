// The DOM Standard's AbortController and the behaviour of AbortSignal: the
// "signal abort" steps, `onabort`, the abort algorithms that
// addEventListener's `signal` option registers, and the statics `abort`,
// `timeout` and `any`. A per-engine source (plugins/js_source.rs), built
// once per context by abort.rs, after event_target.js, whose exports it
// takes (`events`), beside webidl.js's (`webidl`).
//
// A signal itself is the native AbortSignal instance (abort.rs), which the
// Rust consumers (fetch, isolate calls, video) take and subscribe to; this
// source chains its prototype to EventTarget.prototype and drives it
// through three natives: create() makes one, markAborted(signal, reason)
// sets its state and runs its native consumers (false when it was already
// aborted), setUnheldTimeout(fn, ms) runs fn on the timer queue without
// holding the engine. A native consumer keeps its signal alive itself
// (abort.rs), so it plays no part in the retention below.
export default ({
  create,
  markAborted,
  setUnheldTimeout,
  AbortSignal,
  webidl,
  events,
  DOMException,
}) => {
  let { EventTarget, Event } = events
  let { adopt, defineEventHandlers, fire, watchListeners, bindAbort } = events.internals
  let {
    INSPECT: INSPECT_CUSTOM,
    slot,
    required,
    webIdl,
    sequence,
    toEnforcedUnsignedLongLong,
  } = webidl

  // The message of the reason a signal aborts with when it is given none.
  const DEFAULT_ABORT_MESSAGE = "signal is aborted without reason"
  // A source's list of weakly held dependents is swept of collected ones
  // when it reaches this length, then at twice what survived: a long-lived
  // signal that every fetch takes as a source does not grow without bound.
  const DEPENDENTS_SWEEP_MIN = 16

  // The native getters, captured before app code runs.
  let abortedGetter = Object.getOwnPropertyDescriptor(AbortSignal.prototype, "aborted").get
  let reasonGetter = Object.getOwnPropertyDescriptor(AbortSignal.prototype, "reason").get
  let isAborted = (signal) => abortedGetter.call(signal)
  let reasonOf = (signal) => reasonGetter.call(signal)

  // The JS state of every signal; membership is the brand.
  //   algorithms: the abort algorithms ({ run }), run before the abort
  //     event.
  //   dependent: made by AbortSignal.any.
  //   sources / dependents: WeakRefs, the DOM Standard's source and
  //     dependent signals, held weakly both ways.
  //   retained: the dependents this source keeps alive, the ones with an
  //     abort listener or an abort algorithm: a dependent that would still
  //     react to an abort is not collected before its sources are.
  //   listeners: the dependent's count of abort listeners.
  let signals = new WeakMap()
  // owner -> the signal a native consumer of the owner's work waits on.
  let keptSignals = new WeakMap()

  function newSignal() {
    let signal = create()
    adopt(signal)
    signals.set(signal, {
      algorithms: new Set(),
      dependent: false,
      sources: [],
      dependents: [],
      sweepAt: DEPENDENTS_SWEEP_MIN,
      retained: new Set(),
      listeners: 0,
    })
    return signal
  }

  // The "AbortError" DOMException a signal aborts with by default.
  function defaultReason() {
    return new DOMException(DEFAULT_ABORT_MESSAGE, "AbortError")
  }

  function liveSources(state) {
    let sources = []
    for (let ref of state.sources) {
      let source = ref.deref()
      if (source !== undefined) sources.push(source)
    }
    return sources
  }

  // Keep a dependent alive through its sources while it would still react
  // to an abort; let it go once it would not.
  function updateRetention(signal, state) {
    if (!state.dependent) return
    let needed = !isAborted(signal) && (state.listeners > 0 || state.algorithms.size > 0)
    for (let source of liveSources(state)) {
      let retained = signals.get(source).retained
      if (needed) retained.add(signal)
      else retained.delete(signal)
    }
  }

  // An algorithm leaves the set when its owner forgets it: a listener's
  // when the listener is removed or collected (event_target.js).
  function addAlgorithm(signal, run) {
    let state = signals.get(signal)
    let algorithm = { run }
    state.algorithms.add(algorithm)
    updateRetention(signal, state)
    return () => {
      state.algorithms.delete(algorithm)
      updateRetention(signal, state)
    }
  }

  // The DOM Standard's "signal abort": the reason (an "AbortError"
  // DOMException by default) goes to the signal and to each of its
  // dependents not aborted yet, then each runs its abort steps.
  function signalAbort(signal, reason) {
    if (reason === undefined) reason = defaultReason()
    if (!markAborted(signal, reason)) return
    let state = signals.get(signal)
    let dependents = []
    for (let ref of state.dependents) {
      let dependent = ref.deref()
      if (dependent !== undefined && markAborted(dependent, reason)) dependents.push(dependent)
    }
    state.dependents = []
    state.retained.clear()
    runAbortSteps(signal, state)
    for (let dependent of dependents) runAbortSteps(dependent, signals.get(dependent))
  }

  function runAbortSteps(signal, state) {
    let algorithms = [...state.algorithms]
    state.algorithms.clear()
    for (let algorithm of algorithms) algorithm.run()
    updateRetention(signal, state)
    fire(signal, new Event("abort"))
  }

  function link(dependent, dependentState, source) {
    if (liveSources(dependentState).includes(source)) return
    dependentState.sources.push(new WeakRef(source))
    let sourceState = signals.get(source)
    if (sourceState.dependents.length >= sourceState.sweepAt) {
      sourceState.dependents = sourceState.dependents.filter((ref) => ref.deref() !== undefined)
      sourceState.sweepAt = Math.max(DEPENDENTS_SWEEP_MIN, sourceState.dependents.length * 2)
    }
    sourceState.dependents.push(new WeakRef(dependent))
  }

  // The DOM Standard's "create a dependent abort signal": aborted at once
  // with the first aborted input's reason; otherwise a dependent of the
  // inputs, or of their sources for an input that is a dependent itself.
  function createDependent(inputs) {
    let result = newSignal()
    for (let input of inputs) {
      if (isAborted(input)) {
        markAborted(result, reasonOf(input))
        return result
      }
    }
    let state = signals.get(result)
    state.dependent = true
    for (let input of inputs) {
      let inputState = signals.get(input)
      if (!inputState.dependent) link(result, state, input)
      else for (let source of liveSources(inputState)) link(result, state, source)
    }
    watchListeners(result, "abort", (count) => {
      state.listeners = count
      updateRetention(result, state)
    })
    return result
  }

  Object.setPrototypeOf(AbortSignal.prototype, EventTarget.prototype)
  Object.setPrototypeOf(AbortSignal, EventTarget)

  let statics = {
    // An already aborted signal.
    abort(reason = undefined) {
      let signal = newSignal()
      markAborted(signal, reason === undefined ? defaultReason() : reason)
      return signal
    },
    // A signal that aborts with a "TimeoutError" after `milliseconds` on the
    // timer queue. The timer does not hold the engine: the work the timeout
    // bounds holds it.
    timeout(milliseconds) {
      required(arguments.length, 1, "AbortSignal.timeout")
      let ms = toEnforcedUnsignedLongLong(milliseconds, "AbortSignal.timeout")
      let signal = newSignal()
      setUnheldTimeout(
        () => signalAbort(signal, new DOMException("signal timed out", "TimeoutError")),
        ms,
      )
      return signal
    },
    // A signal that aborts when the first of `signals` does.
    // (The argument is the standard's `signals`; the name is the state
    // map's here.)
    any(sources) {
      required(arguments.length, 1, "AbortSignal.any")
      let inputs = sequence(sources, "AbortSignal.any", "signals")
      for (let input of inputs) slot(signals, input, "AbortSignal.any")
      return createDependent(inputs)
    },
  }
  for (let [name, fn] of Object.entries(statics)) {
    Object.defineProperty(AbortSignal, name, {
      value: fn,
      writable: true,
      enumerable: true,
      configurable: true,
    })
  }
  Object.defineProperty(AbortSignal.prototype, INSPECT_CUSTOM, {
    value() {
      slot(signals, this, "AbortSignal")
      return { aborted: isAborted(this), reason: reasonOf(this) }
    },
    writable: true,
    enumerable: false,
    configurable: true,
  })
  webIdl(AbortSignal, "AbortSignal")
  // After webIdl: the handler property is an enumerable accessor already.
  defineEventHandlers(AbortSignal.prototype, ["abort"])

  bindAbort({
    isSignal: (value) => signals.has(value),
    aborted: isAborted,
    addAlgorithm,
  })

  let controllers = new WeakMap()

  class AbortController {
    constructor() {
      controllers.set(this, newSignal())
    }
    // The controller's signal; the same object on every read.
    get signal() {
      return slot(controllers, this, "AbortController.signal")
    }
    abort(reason = undefined) {
      signalAbort(slot(controllers, this, "AbortController.abort"), reason)
    }
    [INSPECT_CUSTOM]() {
      return { signal: this.signal }
    }
  }

  webIdl(AbortController, "AbortController")

  return {
    AbortController,
    internals: {
      newSignal,
      any: (inputs) => createDependent(inputs),
      // `owner` keeps `signal` alive: a native consumer's work that lives
      // as long as a JS object (abort.rs `on_abort`).
      keepWith(owner, signal) {
        keptSignals.set(owner, signal)
      },
    },
  }
}
