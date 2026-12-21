// Arrays and objects the runtime builds for an API result are made as
// browsers make them (CreateDataProperty): a setter an app puts on
// `Array.prototype` at an index or on `Object.prototype` for a field name
// never runs and never changes what the API returns, and a field named
// `__proto__` from outside is an own field.
import { expect, test } from "flux:test"
import { Database } from "flux:sqlite"

// The indexes a trap covers.
const TRAPPED_INDEXES = ["0", "1"]

// Run `body` with a getter and a setter on `Array.prototype` at the
// trapped indexes; what the trap saw, after it is gone.
async function trapped<T>(body: () => T | Promise<T>): Promise<{ result: T; calls: string[] }> {
  let calls: string[] = []
  for (let index of TRAPPED_INDEXES) {
    Object.defineProperty(Array.prototype, index, {
      configurable: true,
      get() {
        calls.push(`get ${index}`)
        return "TRAP"
      },
      set() {
        calls.push(`set ${index}`)
      },
    })
  }
  try {
    return { result: await body(), calls }
  } finally {
    for (let index of TRAPPED_INDEXES)
      delete (Array.prototype as unknown as Record<string, unknown>)[index]
  }
}

test("URLSearchParams iteration ignores an Array.prototype trap", async () => {
  let params = new URLSearchParams("a=1&b=2")
  let { result, calls } = await trapped(() => {
    let iterator = params.entries()
    let first = iterator.next().value
    let second = iterator.next().value
    // After a change the iterator reads the native list pair by pair.
    params.append("c", "3")
    let third = iterator.next().value
    return [
      first?.[0],
      first?.[1],
      second?.[0],
      second?.[1],
      third?.[0],
      third?.[1],
      params.getAll("a")[0],
    ]
  })
  expect(result).toEqual(["a", "1", "b", "2", "c", "3", "1"])
  expect(calls).toEqual([])
})

test("Headers iteration and getSetCookie ignore an Array.prototype trap", async () => {
  let headers = new Headers({ a: "1", "set-cookie": "x=1" })
  headers.append("set-cookie", "y=2")
  let { result, calls } = await trapped(() => {
    let entry = headers.entries().next().value
    let cookies = headers.getSetCookie()
    return [entry?.[0], entry?.[1], cookies[0], cookies[1]]
  })
  expect(result).toEqual(["a", "1", "x=1", "y=2"])
  expect(calls).toEqual([])
})

test("a flux:sqlite result ignores an Array.prototype trap", async () => {
  let db = await Database.open(":memory:", "rw+")
  await db.exec("CREATE TABLE t (n INTEGER)")
  await db.run("INSERT INTO t (n) VALUES (?), (?)", [1, 2])
  let { result, calls } = await trapped(async () => {
    let rows = await db.query("SELECT n FROM t ORDER BY n").all()
    let tables = await db.query("SELECT n FROM t").tables()
    return [rows[0]?.n, rows[1]?.n, tables[0]]
  })
  await db.close()
  expect(result).toEqual([1, 2, "t"])
  expect(calls).toEqual([])
})

// The field names an Object.prototype trap covers.
const TRAPPED_FIELDS = ["a", "value", "done", "read", "written"]

// Run `body` with a setter on `Object.prototype` for each trapped field
// name; what the trap saw, after it is gone.
async function objectTrapped<T>(
  body: () => T | Promise<T>,
): Promise<{ result: T; calls: string[] }> {
  let calls: string[] = []
  for (let name of TRAPPED_FIELDS) {
    // A descriptor with no prototype: the trap's own setters for `value` and
    // the others must not make it read as a data descriptor.
    let descriptor: PropertyDescriptor = Object.create(null)
    descriptor.configurable = true
    descriptor.set = () => {
      calls.push(`set ${name}`)
    }
    Object.defineProperty(Object.prototype, name, descriptor)
  }
  try {
    return { result: await body(), calls }
  } finally {
    for (let name of TRAPPED_FIELDS)
      delete (Object.prototype as unknown as Record<string, unknown>)[name]
  }
}

test("result objects ignore an Object.prototype setter", async () => {
  let db = await Database.open(":memory:", "rw+")
  await db.exec("CREATE TABLE t (a INTEGER)")
  await db.run("INSERT INTO t (a) VALUES (?)", [7])
  let headers = new Headers({ k: "v" })
  let { result, calls } = await objectTrapped(async () => {
    let [row] = await db.query("SELECT a FROM t").all()
    let step = headers.entries().next()
    let encoded = new TextEncoder().encodeInto("hi", new Uint8Array(4))
    return {
      row: Object.getOwnPropertyDescriptor(row, "a")?.value,
      value: Object.getOwnPropertyDescriptor(step, "value")?.value,
      done: Object.getOwnPropertyDescriptor(step, "done")?.value,
      read: Object.getOwnPropertyDescriptor(encoded, "read")?.value,
      written: Object.getOwnPropertyDescriptor(encoded, "written")?.value,
    }
  })
  await db.close()
  expect(result).toEqual({ row: 7, value: ["k", "v"], done: false, read: 2, written: 2 })
  expect(calls).toEqual([])
})

test("a column named __proto__ is an own field", async () => {
  let db = await Database.open(":memory:", "rw+")
  let row = (await db.query('SELECT 1 AS "__proto__", 2 AS b').all())[0] as object
  await db.close()
  expect(Object.getPrototypeOf(row)).toBe(Object.prototype)
  expect(Object.getOwnPropertyDescriptor(row, "__proto__")?.value).toBe(1)
  expect(Object.keys(row)).toEqual(["__proto__", "b"])
})
