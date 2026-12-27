// Leaving a TextInput: Escape is a cancel (onCancel, then the blur) and the
// focused field consumes the key, so neither an enclosing onKeyDown nor the
// back stack, where an unconsumed Escape would land, sees it. A key the
// field does not keep bubbles on to the enclosing handler. Focus and key
// routing run in the client, so this is an app test.

import { test, expect, type Locator } from "@solidrt/test"
import { createSignal, onBack, startTextInput } from "@solidrt/core"
import { TextInput } from "../src/index.ts"
import { keyboardHints } from "../src/editor-field.tsx"

const FIELD_WIDTH = 200

test("Escape cancels the focused field and stops at it", async app => {
  let seen: string[] = []
  // Registered before the field focuses, so it sits beneath the field on the
  // back stack; the field never lets Escape get that far anyway.
  let offBack = onBack(() => seen.push("back"))
  try {
    await app.mount(() => (
      <view onKeyDown={e => seen.push(`parent ${e.key}`)}>
        <TextInput
          autoFocus
          onSubmit={() => seen.push("submit")}
          onCancel={() => seen.push("cancel")}
          onBlur={() => seen.push("blur")}
          layout={{ width: FIELD_WIDTH }}
        />
      </view>
    ))
    // autoFocus takes effect after mount.
    await app.settle()
    await app.key("Escape")
    expect(seen).toEqual(["cancel", "blur"])
  } finally {
    offBack()
  }
})

test("the user's back cancels the focused field and goes no further", async app => {
  let seen: string[] = []
  // Beneath the field on the stack: registered before it focuses. It
  // prevents, or the back would reach the platform default and exit.
  let offBack = onBack(e => {
    e.preventDefault()
    seen.push("app back")
  })
  try {
    await app.mount(() => (
      <TextInput
        autoFocus
        onCancel={() => seen.push("cancel")}
        onBlur={() => seen.push("blur")}
        layout={{ width: FIELD_WIDTH }}
      />
    ))
    await app.settle()
    await app.back()
    expect(seen).toEqual(["cancel", "blur"])

    // Blurred, the field's step is gone and the next back is the app's.
    await app.back()
    expect(seen).toEqual(["cancel", "blur", "app back"])
  } finally {
    offBack()
  }
})

test("a key the field does not keep bubbles to the enclosing handler", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view onKeyDown={e => seen.push(`parent ${e.key}`)}>
      <TextInput autoFocus layout={{ width: FIELD_WIDTH }} />
    </view>
  ))
  await app.settle()
  startTextInput()
  // Up in a single-line field is not the field's (a chat history's, say);
  // Left moves the caret and is.
  await app.key("ArrowUp")
  await app.key("ArrowLeft")
  expect(seen).toEqual(["parent ArrowUp"])
})

test("the arrows go on from a field that has focus and no text session", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view onKeyDown={e => seen.push(e.key)}>
      <TextInput autoFocus multiline defaultValue={"ab\ncd"} layout={{ width: FIELD_WIDTH }} />
    </view>
  ))
  await app.settle()
  // A remote reaches the next control with them.
  let arrows = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"]
  for (let key of arrows) await app.key(key)
  expect(seen).toEqual(arrows)
  startTextInput()
  for (let key of arrows) await app.key(key)
  expect(seen).toEqual(arrows)
})

test("maxLength cuts between characters", async app => {
  let family = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}"
  let [value, setValue] = createSignal("")
  await app.mount(() => <TextInput autoFocus maxLength={3} value={value()} onInput={setValue} />)
  await app.settle()
  await app.type("ab\u{1F600}")
  expect(value()).toBe("ab")
  await app.type(family)
  expect(value()).toBe("ab")
  await app.type("cd")
  expect(value()).toBe("abc")
  setValue("")
  await app.type("a\u{1F600}b")
  expect(value()).toBe("a\u{1F600}")
})

test("the layout's justifyContent places the row of a tall field", async app => {
  let top = app.ref()
  let center = app.ref()
  await app.mount(() => (
    <view flexDirection="row">
      <view ref={top}>
        <TextInput defaultValue="a" layout={{ width: 100, height: 120, justifyContent: "flex-start" }} />
      </view>
      <view ref={center}>
        <TextInput defaultValue="a" layout={{ width: 100, height: 120 }} />
      </view>
    </view>
  ))
  let row = viewportOf(center).box
  expect(row.y + row.height / 2).toBe(60)
  expect(viewportOf(top).box.y).toBeLessThan(20)
})

test("the type sets the keyboard, and the props override it", () => {
  expect(keyboardHints({}).autocorrect).toBe(undefined)
  expect(keyboardHints({ type: "name" }).autocorrect).toBe(undefined)
  for (let type of ["email", "username", "password", "pin"] as const) {
    expect(keyboardHints({ type }).type).toBe(type)
    expect(keyboardHints({ type }).autocorrect).toBe(false)
    expect(keyboardHints({ type, autocorrect: true }).autocorrect).toBe(true)
  }
  expect(keyboardHints({ capitalize: "none", multiline: true })).toMatchObject({ capitalize: "none", multiline: true })
})

// The placeholder is text at its natural width, one line, which the field's
// viewport clips: its box is the text's own, not the viewport's, and a tap
// aimed at it lands in the field.

// The field's viewport: the view that clips the text (and the placeholder).
function viewportOf(field: Locator): Locator {
  let clips = field.findAll({ kind: "view" }).filter(view => view.props.overflow === "hidden")
  expect(clips.length).toBe(1)
  return clips[0]!
}

test("the placeholder reports its text's box", async app => {
  let single = app.ref()
  let multi = app.ref()
  await app.mount(() => (
    <view flexDirection="column" gap={10}>
      <view ref={single}>
        <TextInput value="" placeholder="name" layout={{ width: FIELD_WIDTH }} />
      </view>
      <view ref={multi}>
        <TextInput value="" placeholder="notes" multiline layout={{ width: FIELD_WIDTH }} />
      </view>
    </view>
  ))
  let row = 0
  for (let [field, text] of [[single, "name"], [multi, "notes"]] as const) {
    let viewport = viewportOf(field).box
    let placeholder = field.find({ text }).box
    expect(placeholder.width).toBeGreaterThan(0)
    expect(placeholder.width).toBeLessThan(viewport.width)
    expect(placeholder.x).toBe(viewport.x)
    // One row: the single-line viewport is one row high.
    if (row === 0) row = viewport.height
    expect(placeholder.height).toBe(row)
  }
})

test("a placeholder longer than the field is one clipped line", async app => {
  let long = "a placeholder much longer than the field it sits in can show"
  await app.mount(() => (
    <view flexDirection="column" gap={10}>
      <TextInput value="" placeholder={long} layout={{ width: FIELD_WIDTH }} />
      <TextInput value="" placeholder={"first line\nsecond line"} multiline layout={{ width: FIELD_WIDTH }} />
    </view>
  ))
  let unwrapped = app.find({ text: long })
  let broken = app.find({ text: "first line\nsecond line" })
  // Natural width, not wrapped at the field; the viewport cuts it.
  expect(unwrapped.box.width).toBeGreaterThan(FIELD_WIDTH)
  expect(unwrapped.visible).toBe(true)
  expect(unwrapped.record.visible).toMatchObject({ x: unwrapped.box.x, height: unwrapped.box.height })
  // A line break keeps the first line only: one row, as high as the other.
  expect(broken.box.height).toBe(unwrapped.box.height)
  expect(broken.visible).toBe(true)
})

test("an empty field takes a tap aimed at its placeholder", async app => {
  let typed: string[] = []
  await app.mount(() => <TextInput value="" onInput={v => typed.push(v)} placeholder="your name" />)
  await app.tap(app.find({ text: "your name" }))
  await app.type("a")
  expect(typed).toEqual(["a"])
})
