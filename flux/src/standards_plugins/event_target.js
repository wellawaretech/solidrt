// The DOM Standard's Event, EventTarget and CustomEvent, and the HTML
// Standard's MessageEvent, CloseEvent, ErrorEvent and PromiseRejectionEvent,
// for targets with no parent: the dispatch path is the target alone, the
// capture listeners run first, then the others, both at AT_TARGET. A
// per-engine source (plugins/js_source.rs), built once per context by
// event_target.rs, which installs the classes as globals and makes the global
// object a target. Plain JS, as Deno and Node write these classes: listener
// lists are JS values, and an app subclasses EventTarget with `extends`.
//
// Left out, as packages/flux-types/standards/events.d.ts says: the legacy
// members (srcElement, returnValue, cancelBubble, initEvent,
// initCustomEvent, window.event); isTrusted is a getter on the prototype,
// not an unforgeable own property.
//
// deps: webidl, the exports of webidl.js; reportUncaught(value, context),
// the runtime's report of an error nobody caught (it fires `error` on the
// global first, through fireError below); now(), the clock of
// Event.timeStamp in ms: on purpose the frame timeline where a host paces
// frames (the clock the input events are stamped on), elapsed time
// otherwise; DOMException, the engine's class captured before app code ran.
export default ({ webidl, reportUncaught, now, DOMException }) => {
  let {
    INSPECT: INSPECT_CUSTOM,
    isObject,
    slot,
    required,
    webIdl,
    constants,
    dictionary,
    sequence,
    toDOMString,
    toUnsignedLong,
    toUnsignedShort,
  } = webidl
  // Event.eventPhase values (DOM Standard).
  const NONE = 0
  const CAPTURING_PHASE = 1
  const AT_TARGET = 2
  const BUBBLING_PHASE = 3

  // The global object, captured before app code runs: the target of the
  // global's events, and what a method called with no `this` acts on (Web
  // IDL: an operation called on null or undefined uses the global).
  let globalObject = globalThis

  // The state of every event, target and subclass instance: the public
  // objects carry no properties of their own, as on the web.
  let events = new WeakMap()
  let targets = new WeakMap()
  let customEvents = new WeakMap()
  let messageEvents = new WeakMap()
  let closeEvents = new WeakMap()
  let errorEvents = new WeakMap()
  let rejectionEvents = new WeakMap()

  // A listener with a `signal` whose target was collected: its abort
  // algorithm leaves the signal (the held value forgets it), so the signal
  // keeps neither it nor, for a dependent signal, itself.
  let collectedListeners = new FinalizationRegistry((forget) => forget())

  // How addEventListener's `signal` reaches abort.js (bindAbort below):
  // abort.js builds on this source, so it hands its hooks in after.
  let abortHooks = null

  // Set while the global's `error` event is dispatched: an error thrown in
  // one of its listeners goes to the host without a second event (HTML's
  // "in error reporting mode").
  let reportingError = false

  function cancel(state) {
    if (state.cancelable && !state.inPassiveListener) state.canceled = true
  }

  class Event {
    constructor(type, eventInitDict = undefined) {
      required(arguments.length, 1, "Event")
      let init = dictionary(eventInitDict, "Event")
      events.set(this, {
        type: toDOMString(type),
        bubbles: Boolean(init.bubbles),
        cancelable: Boolean(init.cancelable),
        composed: Boolean(init.composed),
        target: null,
        currentTarget: null,
        eventPhase: NONE,
        canceled: false,
        stopPropagation: false,
        stopImmediatePropagation: false,
        inPassiveListener: false,
        dispatching: false,
        trusted: false,
        timeStamp: now(),
      })
    }
    get type() {
      return slot(events, this, "Event.type").type
    }
    get target() {
      return slot(events, this, "Event.target").target
    }
    get currentTarget() {
      return slot(events, this, "Event.currentTarget").currentTarget
    }
    get eventPhase() {
      return slot(events, this, "Event.eventPhase").eventPhase
    }
    get bubbles() {
      return slot(events, this, "Event.bubbles").bubbles
    }
    get cancelable() {
      return slot(events, this, "Event.cancelable").cancelable
    }
    get composed() {
      return slot(events, this, "Event.composed").composed
    }
    get defaultPrevented() {
      return slot(events, this, "Event.defaultPrevented").canceled
    }
    get isTrusted() {
      return slot(events, this, "Event.isTrusted").trusted
    }
    get timeStamp() {
      return slot(events, this, "Event.timeStamp").timeStamp
    }
    // The path of a target with no parent: the target while the event is
    // dispatched, nothing outside a dispatch.
    composedPath() {
      let state = slot(events, this, "Event.composedPath")
      return state.currentTarget === null ? [] : [state.currentTarget]
    }
    stopPropagation() {
      slot(events, this, "Event.stopPropagation").stopPropagation = true
    }
    stopImmediatePropagation() {
      let state = slot(events, this, "Event.stopImmediatePropagation")
      state.stopPropagation = true
      state.stopImmediatePropagation = true
    }
    preventDefault() {
      cancel(slot(events, this, "Event.preventDefault"))
    }
    [INSPECT_CUSTOM]() {
      let state = slot(events, this, "Event")
      return {
        type: state.type,
        defaultPrevented: state.canceled,
        cancelable: state.cancelable,
        timeStamp: state.timeStamp,
      }
    }
  }

  constants(Event, { NONE, CAPTURING_PHASE, AT_TARGET, BUBBLING_PHASE })

  class CustomEvent extends Event {
    constructor(type, eventInitDict = undefined) {
      required(arguments.length, 1, "CustomEvent")
      super(type, eventInitDict)
      let init = dictionary(eventInitDict, "CustomEvent")
      customEvents.set(this, { detail: init.detail === undefined ? null : init.detail })
    }
    get detail() {
      return slot(customEvents, this, "CustomEvent.detail").detail
    }
    [INSPECT_CUSTOM]() {
      return { ...super[INSPECT_CUSTOM](), detail: this.detail }
    }
  }

  class MessageEvent extends Event {
    constructor(type, eventInitDict = undefined) {
      required(arguments.length, 1, "MessageEvent")
      super(type, eventInitDict)
      let init = dictionary(eventInitDict, "MessageEvent")
      messageEvents.set(this, {
        data: init.data === undefined ? null : init.data,
        origin: init.origin === undefined ? "" : toDOMString(init.origin),
        lastEventId: init.lastEventId === undefined ? "" : toDOMString(init.lastEventId),
        source: init.source === undefined ? null : init.source,
        ports: Object.freeze(
          init.ports === undefined ? [] : sequence(init.ports, "MessageEvent", "ports"),
        ),
      })
    }
    get data() {
      return slot(messageEvents, this, "MessageEvent.data").data
    }
    get origin() {
      return slot(messageEvents, this, "MessageEvent.origin").origin
    }
    get lastEventId() {
      return slot(messageEvents, this, "MessageEvent.lastEventId").lastEventId
    }
    get source() {
      return slot(messageEvents, this, "MessageEvent.source").source
    }
    get ports() {
      return slot(messageEvents, this, "MessageEvent.ports").ports
    }
    [INSPECT_CUSTOM]() {
      let state = slot(messageEvents, this, "MessageEvent")
      return {
        ...super[INSPECT_CUSTOM](),
        data: state.data,
        origin: state.origin,
        lastEventId: state.lastEventId,
      }
    }
  }

  class CloseEvent extends Event {
    constructor(type, eventInitDict = undefined) {
      required(arguments.length, 1, "CloseEvent")
      super(type, eventInitDict)
      let init = dictionary(eventInitDict, "CloseEvent")
      closeEvents.set(this, {
        wasClean: Boolean(init.wasClean),
        code: init.code === undefined ? 0 : toUnsignedShort(init.code),
        reason: init.reason === undefined ? "" : toDOMString(init.reason),
      })
    }
    get wasClean() {
      return slot(closeEvents, this, "CloseEvent.wasClean").wasClean
    }
    get code() {
      return slot(closeEvents, this, "CloseEvent.code").code
    }
    get reason() {
      return slot(closeEvents, this, "CloseEvent.reason").reason
    }
    [INSPECT_CUSTOM]() {
      let state = slot(closeEvents, this, "CloseEvent")
      return {
        ...super[INSPECT_CUSTOM](),
        wasClean: state.wasClean,
        code: state.code,
        reason: state.reason,
      }
    }
  }

  // `filename`, `lineno` and `colno` stay at their defaults for the events
  // the runtime fires: the engine reports no position apart from the stack.
  class ErrorEvent extends Event {
    constructor(type, eventInitDict = undefined) {
      required(arguments.length, 1, "ErrorEvent")
      super(type, eventInitDict)
      let init = dictionary(eventInitDict, "ErrorEvent")
      errorEvents.set(this, {
        message: init.message === undefined ? "" : toDOMString(init.message),
        filename: init.filename === undefined ? "" : toDOMString(init.filename),
        lineno: init.lineno === undefined ? 0 : toUnsignedLong(init.lineno),
        colno: init.colno === undefined ? 0 : toUnsignedLong(init.colno),
        error: init.error === undefined ? null : init.error,
      })
    }
    get message() {
      return slot(errorEvents, this, "ErrorEvent.message").message
    }
    get filename() {
      return slot(errorEvents, this, "ErrorEvent.filename").filename
    }
    get lineno() {
      return slot(errorEvents, this, "ErrorEvent.lineno").lineno
    }
    get colno() {
      return slot(errorEvents, this, "ErrorEvent.colno").colno
    }
    get error() {
      return slot(errorEvents, this, "ErrorEvent.error").error
    }
    [INSPECT_CUSTOM]() {
      let state = slot(errorEvents, this, "ErrorEvent")
      return { ...super[INSPECT_CUSTOM](), message: state.message, error: state.error }
    }
  }

  class PromiseRejectionEvent extends Event {
    constructor(type, eventInitDict) {
      required(arguments.length, 2, "PromiseRejectionEvent")
      super(type, eventInitDict)
      let init = dictionary(eventInitDict, "PromiseRejectionEvent")
      let promise = init.promise
      if (!isObject(promise)) {
        throw new TypeError(
          "PromiseRejectionEvent: the init's promise is required and must be an object",
        )
      }
      rejectionEvents.set(this, { promise, reason: init.reason })
    }
    get promise() {
      return slot(rejectionEvents, this, "PromiseRejectionEvent.promise").promise
    }
    get reason() {
      return slot(rejectionEvents, this, "PromiseRejectionEvent.reason").reason
    }
    [INSPECT_CUSTOM]() {
      let state = slot(rejectionEvents, this, "PromiseRejectionEvent")
      return { ...super[INSPECT_CUSTOM](), promise: state.promise, reason: state.reason }
    }
  }

  // ----- Targets -----

  function newTargetState() {
    // listeners: type -> the listener records in order of addition.
    // watchers: type -> fn(count), told when the count of that type changes.
    // handlers: event name -> the handler slot of its `on<name>` property.
    return { listeners: new Map(), watchers: new Map(), handlers: new Map() }
  }

  function adopt(target) {
    if (!targets.has(target)) targets.set(target, newTargetState())
    return target
  }

  function targetOf(object, api) {
    let target = object === undefined || object === null ? globalObject : object
    return [target, slot(targets, target, `EventTarget.${api}`)]
  }

  function notifyWatcher(state, type) {
    let watcher = state.watchers.get(type)
    if (watcher !== undefined) watcher(state.listeners.get(type)?.length ?? 0)
  }

  function appendListener(state, listener) {
    let list = state.listeners.get(listener.type)
    if (list === undefined) {
      list = []
      state.listeners.set(listener.type, list)
    }
    list.push(listener)
    notifyWatcher(state, listener.type)
  }

  function removeListener(state, listener) {
    if (listener.removed) return
    listener.removed = true
    if (listener.forgetSignal !== null) {
      listener.forgetSignal()
      listener.forgetSignal = null
    }
    let list = state.listeners.get(listener.type)
    let at = list === undefined ? -1 : list.indexOf(listener)
    if (at === -1) return
    list.splice(at, 1)
    if (list.length === 0) state.listeners.delete(listener.type)
    notifyWatcher(state, listener.type)
  }

  // Web IDL `(AddEventListenerOptions or boolean)`: a boolean is `capture`.
  function flattenOptions(options, api) {
    if (options === undefined || options === null)
      return { capture: false, once: false, passive: false, signal: undefined }
    if (!isObject(options)) {
      return { capture: Boolean(options), once: false, passive: false, signal: undefined }
    }
    let flat = {
      capture: Boolean(options.capture),
      once: Boolean(options.once),
      passive: Boolean(options.passive),
      signal: options.signal,
    }
    if (flat.signal !== undefined && (abortHooks === null || !abortHooks.isSignal(flat.signal))) {
      throw new TypeError(`EventTarget.${api}: the signal option is not an AbortSignal`)
    }
    return flat
  }

  function flattenCapture(options) {
    if (options === undefined || options === null) return false
    if (!isObject(options)) return Boolean(options)
    return Boolean(options.capture)
  }

  // Web IDL callback interface EventListener: a function, an object with a
  // `handleEvent` method, or null.
  function toCallback(callback, api) {
    if (callback === undefined || callback === null) return null
    if (!isObject(callback)) {
      throw new TypeError(`EventTarget.${api}: the listener is not an object`)
    }
    return callback
  }

  class EventTarget {
    constructor() {
      targets.set(this, newTargetState())
    }
    addEventListener(type, callback, options = undefined) {
      let [, state] = targetOf(this, "addEventListener")
      required(arguments.length, 2, "EventTarget.addEventListener")
      type = toDOMString(type)
      callback = toCallback(callback, "addEventListener")
      let flat = flattenOptions(options, "addEventListener")
      if (flat.signal !== undefined && abortHooks.aborted(flat.signal)) return
      if (callback === null) return
      let list = state.listeners.get(type)
      if (
        list !== undefined &&
        list.some((l) => l.callback === callback && l.capture === flat.capture)
      )
        return
      let listener = {
        type,
        callback,
        capture: flat.capture,
        once: flat.once,
        passive: flat.passive,
        removed: false,
        forgetSignal: null,
      }
      appendListener(state, listener)
      if (flat.signal !== undefined) {
        // The signal reaches the listener weakly: a long-lived signal does
        // not keep the target (and the listener's closure) alive, and when
        // the target is collected its algorithm leaves the signal.
        let ref = new WeakRef(listener)
        listener.owner = state
        listener.forgetSignal = abortHooks.addAlgorithm(flat.signal, () => {
          let live = ref.deref()
          if (live !== undefined) removeListener(live.owner, live)
        })
        // No unregister token: the engine holds a token strongly. Forgetting
        // twice (a removal, then the collection) is harmless.
        collectedListeners.register(listener, listener.forgetSignal)
      }
    }
    removeEventListener(type, callback, options = undefined) {
      let [, state] = targetOf(this, "removeEventListener")
      required(arguments.length, 2, "EventTarget.removeEventListener")
      type = toDOMString(type)
      callback = toCallback(callback, "removeEventListener")
      let capture = flattenCapture(options)
      let list = state.listeners.get(type)
      if (callback === null || list === undefined) return
      let listener = list.find((l) => l.callback === callback && l.capture === capture)
      if (listener !== undefined) removeListener(state, listener)
    }
    dispatchEvent(event) {
      let [target] = targetOf(this, "dispatchEvent")
      required(arguments.length, 1, "EventTarget.dispatchEvent")
      if (!events.has(event))
        throw new TypeError("EventTarget.dispatchEvent: the argument is not an Event")
      return dispatch(target, event, false)
    }
    // A target keeps its listeners hidden; what a subclass or the global
    // keeps in own properties shows.
    [INSPECT_CUSTOM]() {
      return { ...this }
    }
  }

  for (let cls of [
    Event,
    CustomEvent,
    MessageEvent,
    CloseEvent,
    ErrorEvent,
    PromiseRejectionEvent,
    EventTarget,
  ]) {
    webIdl(cls, cls.name)
  }

  // ----- Dispatch -----

  // The DOM Standard's dispatch for a target with no parent. Returns false
  // when a listener cancelled the event.
  function dispatch(target, event, trusted) {
    let state = events.get(event)
    if (state.dispatching)
      throw new DOMException("The event is already being dispatched", "InvalidStateError")
    state.dispatching = true
    state.trusted = trusted
    state.target = target
    state.eventPhase = AT_TARGET
    try {
      invoke(target, event, state, true)
      invoke(target, event, state, false)
    } finally {
      state.eventPhase = NONE
      state.currentTarget = null
      state.dispatching = false
      state.stopPropagation = false
      state.stopImmediatePropagation = false
    }
    return !state.canceled
  }

  // One pass over the target's listeners: the capture ones, or the others.
  // The list is cloned first: a listener added during the pass does not run
  // in it, and one removed during it is skipped through its `removed` flag.
  function invoke(target, event, state, capturing) {
    if (state.stopPropagation) return
    state.currentTarget = target
    let targetState = targets.get(target)
    let list = targetState.listeners.get(state.type)
    if (list === undefined) return
    for (let listener of list.slice()) {
      if (listener.removed || listener.capture !== capturing) continue
      if (listener.once) removeListener(targetState, listener)
      if (listener.passive) state.inPassiveListener = true
      call(listener, target, event, state)
      state.inPassiveListener = false
      if (state.stopImmediatePropagation) return
    }
  }

  // A listener's throw is reported (the global's `error` event first, then
  // the host) and the dispatch goes on with the next listener.
  function call(listener, target, event, state) {
    let callback = listener.callback
    try {
      if (typeof callback === "function") {
        callback.call(target, event)
      } else {
        let handleEvent = callback.handleEvent
        if (typeof handleEvent !== "function")
          throw new TypeError(`"${state.type}" listener: handleEvent is not a function`)
        handleEvent.call(callback, event)
      }
    } catch (error) {
      reportUncaught(error, `"${state.type}" listener`)
    }
  }

  // ----- Event handler attributes (HTML) -----

  // An `on<name>` property is one listener in the target's list: it takes
  // its place when the property first becomes non-null, keeps it while
  // another function is assigned, leaves on null, and comes back at the end
  // on the next assignment. A value that is no object reads back as null.
  // A handler that returns false cancels the event; the global's `onerror`
  // is called as HTML calls it, (message, source, lineno, colno, error),
  // and cancels on true.
  function defineEventHandlers(object, names) {
    for (let name of names) {
      Object.defineProperty(object, `on${name}`, {
        get() {
          let [, state] = targetOf(this, `on${name}`)
          let handler = state.handlers.get(name)
          return handler === undefined ? null : handler.value
        },
        set(value) {
          let [target, state] = targetOf(this, `on${name}`)
          setHandler(target, state, name, value)
        },
        enumerable: true,
        configurable: true,
      })
    }
  }

  function setHandler(target, state, name, value) {
    let handler = state.handlers.get(name)
    if (!isObject(value)) {
      if (handler !== undefined) {
        state.handlers.delete(name)
        removeListener(state, handler.listener)
      }
      return
    }
    if (handler !== undefined) {
      handler.value = value
      return
    }
    handler = { value, listener: null }
    handler.listener = {
      type: name,
      callback: (event) => runHandler(target, name, handler, event),
      capture: false,
      once: false,
      passive: false,
      removed: false,
      forgetSignal: null,
    }
    state.handlers.set(name, handler)
    appendListener(state, handler.listener)
  }

  function runHandler(target, name, handler, event) {
    let callback = handler.value
    if (typeof callback !== "function") return
    let state = events.get(event)
    let error = errorEvents.get(event)
    if (target === globalObject && name === "error" && error !== undefined) {
      if (
        callback.call(
          target,
          error.message,
          error.filename,
          error.lineno,
          error.colno,
          error.error,
        ) === true
      )
        cancel(state)
      return
    }
    if (callback.call(target, event) === false) cancel(state)
  }

  // ----- The global object -----

  // The global is a target, as HTML's Window and WorkerGlobalScope are:
  // EventTarget.prototype is in its prototype chain, so the three methods
  // are inherited and `globalThis instanceof EventTarget` holds, and it has
  // the handler properties of its own events.
  adopt(globalObject)
  Object.setPrototypeOf(globalObject, EventTarget.prototype)
  // What `Object.prototype.toString` names the global (Node's value; it
  // would read "EventTarget" through the prototype otherwise).
  Object.defineProperty(globalObject, Symbol.toStringTag, {
    value: "global",
    writable: false,
    enumerable: false,
    configurable: true,
  })
  defineEventHandlers(globalObject, ["error", "unhandledrejection", "rejectionhandled"])

  // HTML's reportError: the error is reported as an uncaught one, the
  // global's `error` event first.
  function reportError(e) {
    required(arguments.length, 1, "reportError")
    reportUncaught(e, "reportError")
  }

  // The `error` event of an uncaught error; true when a listener cancelled
  // it. Inside a dispatch of one, none: the error goes to the host.
  function fireError(error, message) {
    if (reportingError) return false
    reportingError = true
    try {
      return !dispatch(
        globalObject,
        new ErrorEvent("error", { cancelable: true, message, error }),
        true,
      )
    } finally {
      reportingError = false
    }
  }

  function fireRejection(promise, reason) {
    return !dispatch(
      globalObject,
      new PromiseRejectionEvent("unhandledrejection", { cancelable: true, promise, reason }),
      true,
    )
  }

  function fireRejectionHandled(promise, reason) {
    return !dispatch(
      globalObject,
      new PromiseRejectionEvent("rejectionhandled", { promise, reason }),
      true,
    )
  }

  return {
    Event,
    EventTarget,
    CustomEvent,
    MessageEvent,
    CloseEvent,
    ErrorEvent,
    PromiseRejectionEvent,
    reportError,
    internals: {
      adopt,
      defineEventHandlers,
      fire: (target, event) => dispatch(target, event, true),
      // fn(count) whenever the number of `type` listeners on `target`
      // changes; one watcher per target and type.
      watchListeners(target, type, fn) {
        slot(targets, target, "watchListeners").watchers.set(type, fn)
      },
      // abort.js's hooks: isSignal(value), aborted(signal), and
      // addAlgorithm(signal, fn), which returns a function that forgets fn.
      bindAbort(hooks) {
        abortHooks = hooks
      },
      fireError,
      fireRejection,
      fireRejectionHandled,
    },
  }
}
