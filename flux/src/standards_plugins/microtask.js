// HTML's `queueMicrotask(callback)`, one wrapper built once per context by
// time.rs (plugins/js_source.rs) over its deps: native, the engine's own
// queueMicrotask (one job record, no promise machinery: the reactive
// scheduler's per-flush path); report, which reports a value nobody caught
// as every uncaught error is (the global's `error` event first). A throw in
// the callback is reported, and the next microtask still runs.
export default ({ native, report }) => {
  function queueMicrotask(callback) {
    if (typeof callback !== "function")
      throw new TypeError("queueMicrotask: the callback must be a function")
    native(() => {
      try {
        callback()
      } catch (error) {
        report(error)
      }
    })
  }
  return { queueMicrotask }
}
