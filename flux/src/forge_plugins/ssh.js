// The part of flux:ssh that is JavaScript: the SshError class, which needs a
// real `Error` under it, and the one promise a session keeps. A per-engine
// source (plugins/js_source.rs), built when the module evaluates (ssh.rs).
export default () => {
  // The own properties an error has when the failure has them.
  const FIELDS = ["code", "authMethods", "hostKey", "serverAlgorithms", "keyProblem"]
  // What only this source passes to the constructor.
  const INTERNAL = Symbol("flux:ssh")

  let { defineProperty } = Object

  class SshError extends Error {
    constructor(key, record) {
      if (key !== INTERNAL) throw new TypeError("SshError: Illegal constructor")
      super(record.message)
      for (let name of FIELDS) {
        let value = record[name]
        if (value === undefined) continue
        defineProperty(this, name, { value, enumerable: true, configurable: true })
      }
    }
  }
  defineProperty(SshError.prototype, "name", {
    value: "SshError",
    writable: true,
    configurable: true,
  })

  // session -> the promise of its `closed`.
  let closed = new WeakMap()

  return {
    SshError,
    internals: {
      // The error of a native failure, from its fields.
      error: (record) => new SshError(INTERNAL, record),
      closedOf: (session) => closed.get(session),
      keepClosed: (session, promise) => {
        closed.set(session, promise)
      },
    },
  }
}
