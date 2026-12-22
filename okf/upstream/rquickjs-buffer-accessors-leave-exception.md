---
title: rquickjs buffer accessors answer None and leave the exception pending
description: ArrayBuffer::from_value/from_object/as_raw, Object::is_array_buffer/as_array_buffer and TypedArray::as_raw answer None after QuickJS threw (any object that is no ArrayBuffer, or a detached buffer), and never take the exception; a native that then returns normally hands it to the next reader, and the next dynamic import of a module not loaded yet rejects with it.
project: rquickjs (github.com/DelSkayn/rquickjs)
versions: rquickjs 0.15.0 (rquickjs-core 0.15.0, our pin); the same code on master at 09db013eec (checked 2026-12-22)
status: unfiled
link:
created: 2026-12-22
---

# rquickjs buffer accessors answer None and leave the exception pending

rquickjs asks QuickJS for a buffer's bytes to answer "is this an
ArrayBuffer" and "where are the bytes", and maps QuickJS's null answer to
`None`. QuickJS has thrown by then, and nothing takes the exception off the
context:

- `ArrayBuffer::get_raw` (`core/src/value/array_buffer.rs:372`) calls
  `JS_GetArrayBuffer`. `js_get_array_buffer` (quickjs.c:60037) throws
  "ArrayBuffer object expected" for any value that is no `ArrayBuffer` or
  `SharedArrayBuffer`, and `JS_GetArrayBuffer` (quickjs.c:60054) throws
  "ArrayBuffer is detached or resized" for a detached one. Built on it:
  `ArrayBuffer::from_value`, `from_object`, `as_raw`, `as_bytes`,
  `as_slice`, `len` (which panics on a detached buffer), and
  `Object::is_array_buffer` and `as_array_buffer`.
- `TypedArray::get_raw_bytes` (`core/src/value/typed_array.rs:264`) calls
  `JS_GetTypedArrayBuffer`, which throws for a view whose buffer is
  detached (quickjs.c:60528), and `handle_exception(val).ok()?` drops the
  error and keeps the exception. Built on it: `TypedArray::as_raw`,
  `as_bytes` and `as_slice`.

QuickJS's own contract is that a call that returned NULL or `JS_EXCEPTION`
has an exception pending, and its caller either returns the exception or
takes it (`JS_GetException`). A question that answers `bool` or `Option`
should do the second.

## What it breaks

A native function that asks one of these and then returns normally leaves
the stale exception for whoever reads the context next.
`js_host_resolve_imported_module` (quickjs.c:31101) checks
`JS_HasException` after it found a module not loaded and returns NULL, so
the next dynamic `import()` rejects with the stale TypeError. A module
already loaded is not affected (it returns before the check), and neither
is a static import (linked before any app code runs). Any later
`has_exception()` check reads it as the failure of the call just made.

## Repro

Plain rquickjs 0.15.0, no flux:

```rust
let rt = rquickjs::Runtime::new().unwrap();
let context = rquickjs::Context::full(&rt).unwrap();
context.with(|ctx| {
  let object = rquickjs::Object::new(ctx.clone()).unwrap();
  assert!(!object.is_array_buffer());
  assert!(ctx.has_exception()); // "ArrayBuffer object expected" is pending
});
```

And from JS, on a native that takes any value and asks
`as_array_buffer()` of it, then returns:

```js
probe({})
await import("./not-loaded-yet.js") // rejects: TypeError: ArrayBuffer object expected
```

## Proposed fix

Take the exception in `get_raw` and `get_raw_bytes` when they answer
`None` (`if ctx.has_exception() { ctx.catch(); }`, or `JS_GetException`
and free it), so every accessor built on them is a plain question. A
non-throwing class check (`JS_GetClassID`) would avoid the thrown error
for a value that is no buffer, but QuickJS has no public call for
"detached" that does not throw, so the take is needed anyway.

## Our workaround

flux calls the accessors in `flux/src/plugins/marshal.rs` only, and takes
the exception after each `None` (`take_left_exception`, behind
`array_buffer_of` and `JsBytes::raw_bytes`). `scripts/audit.ts` reports a
call outside that file, and the flux test host fails a test whose engine
ends with an exception pending. When this is fixed upstream, the take in
marshal.rs can come out; the single place and the test host's check stay.
