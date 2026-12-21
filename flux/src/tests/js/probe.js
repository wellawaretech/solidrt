// The probe of the js_source tests (src/tests/js_source.rs), compiled by
// build.rs like every per-engine source.
export default ({ base }) => ({
  Plus: class Plus {
    value() {
      return base + 1
    }
  },
  stack: () => new Error("here").stack,
  internals: { seen: () => base },
})
