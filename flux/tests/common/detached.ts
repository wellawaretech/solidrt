// A view whose buffer is detached: wasm linear memory detaches its buffer
// when it grows. (flux takes `ArrayBuffer.prototype.transfer` off the
// prototype, so growing a memory is how a test gets one.)
import { Module } from "flux:wasm"

export function detachedView(): Uint8Array {
  let instance = new Module(
    new TextEncoder().encode(`(module
      (memory (export "memory") 1 4)
      (func (export "grow") (result i32) i32.const 1 memory.grow))`),
  ).instantiate({})
  let view = new Uint8Array(instance.memory!, 0, 4)
  instance.call("grow")
  return view
}
