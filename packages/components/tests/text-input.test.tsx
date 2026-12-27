// Leaving a TextInput: Escape is a cancel (onCancel, then the blur) and the
// focused field consumes the key, so neither an enclosing onKeyDown nor the
// back stack, where an unconsumed Escape would land, sees it. A key the
// field does not keep bubbles on to the enclosing handler. Focus and key
// routing run in the client, so this is an app test.

import { test, expect, type Locator } from "@solidrt/test"
import { createSignal, measureText, onBack, startTextInput, type Scroll } from "@solidrt/core"
import { plainDocument, RichTextEditor, ScrollView, TextInput } from "../src/index.ts"
import { fieldFontOf, keyboardHints } from "../src/editor-field.tsx"

const FIELD_WIDTH = 200

test("Escape cancels the focused field and stops at it", async (app) => {
  let seen: string[] = []
  // Registered before the field focuses, so it sits beneath the field on the
  // back stack; the field never lets Escape get that far anyway.
  let offBack = onBack(() => seen.push("back"))
  try {
    await app.mount(() => (
      <view onKeyDown={(e) => seen.push(`parent ${e.key}`)}>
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

test("the user's back cancels the focused field and goes no further", async (app) => {
  let seen: string[] = []
  // Beneath the field on the stack: registered before it focuses. It
  // prevents, or the back would reach the platform default and exit.
  let offBack = onBack((e) => {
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

test("a key the field does not keep bubbles to the enclosing handler", async (app) => {
  let seen: string[] = []
  await app.mount(() => (
    <view onKeyDown={(e) => seen.push(`parent ${e.key}`)}>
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

test("the arrows go on from a field that has focus and no text session", async (app) => {
  let seen: string[] = []
  await app.mount(() => (
    <view onKeyDown={(e) => seen.push(e.key)}>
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

test("maxLength cuts between characters", async (app) => {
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

test("the layout's justifyContent places the row of a tall field", async (app) => {
  let top = app.ref()
  let center = app.ref()
  await app.mount(() => (
    <view flexDirection="row">
      <view ref={top}>
        <TextInput
          defaultValue="a"
          layout={{ width: 100, height: 120, justifyContent: "flex-start" }}
        />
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
  expect(keyboardHints({ capitalize: "none", multiline: true })).toMatchObject({
    capitalize: "none",
    multiline: true,
  })
})

// The placeholder is text at its natural width, one line, which the field's
// viewport clips: its box is the text's own, not the viewport's, and a tap
// aimed at it lands in the field.

// The field's viewport: the view that clips the text (and the placeholder).
function viewportOf(field: Locator): Locator {
  let clips = field.findAll({ kind: "view" }).filter((view) => view.props.overflow === "hidden")
  expect(clips.length).toBe(1)
  return clips[0]!
}

test("the placeholder reports its text's box", async (app) => {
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
  for (let [field, text] of [
    [single, "name"],
    [multi, "notes"],
  ] as const) {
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

test("a placeholder longer than the field is one clipped line", async (app) => {
  let long = "a placeholder much longer than the field it sits in can show"
  await app.mount(() => (
    <view flexDirection="column" gap={10}>
      <TextInput value="" placeholder={long} layout={{ width: FIELD_WIDTH }} />
      <TextInput
        value=""
        placeholder={"first line\nsecond line"}
        multiline
        layout={{ width: FIELD_WIDTH }}
      />
    </view>
  ))
  let unwrapped = app.find({ text: long })
  let broken = app.find({ text: "first line\nsecond line" })
  // Natural width, not wrapped at the field; the viewport cuts it.
  expect(unwrapped.box.width).toBeGreaterThan(FIELD_WIDTH)
  expect(unwrapped.visible).toBe(true)
  expect(unwrapped.record.visible).toMatchObject({
    x: unwrapped.box.x,
    height: unwrapped.box.height,
  })
  // A line break keeps the first line only: one row, as high as the other.
  expect(broken.box.height).toBe(unwrapped.box.height)
  expect(broken.visible).toBe(true)
})

test("an empty field takes a tap aimed at its placeholder", async (app) => {
  let typed: string[] = []
  await app.mount(() => (
    <TextInput value="" onInput={(v) => typed.push(v)} placeholder="your name" />
  ))
  await app.tap(app.find({ text: "your name" }))
  await app.type("a")
  expect(typed).toEqual(["a"])
})

// Words that wrap to many more rows than the paragraph count says.
let words = (n: number) => Array.from({ length: n }, (_, i) => `word${i}`).join(" ")

test("a field that wraps scrolls to its caret in the first frame", async (app) => {
  await app.mount(() => (
    <TextInput multiline maxRows={4} defaultValue={words(80)} layout={{ width: FIELD_WIDTH }} />
  ))
  // The caret starts at the end of the text, so the last line shows.
  let field = () => app.findAll({ kind: "view" })[0]!.box
  let last = () => app.findAll({ kind: "text" }).at(-1)!.box
  let mounted = last()
  expect(mounted.y + mounted.height).toBeLessThanOrEqual(field().y + field().height)
  await app.settle()
  expect(last().y).toBe(mounted.y)
})

test("a ScrollView knows the height of a field that wraps, at mount and after a resize", async (app) => {
  let handle!: Scroll
  let [width, setWidth] = createSignal(600)
  await app.mount(() => (
    <view width={width()} flexDirection="column">
      <ScrollView layout={{ height: 200 }} scrollRef={(s) => (handle = s)}>
        <TextInput multiline defaultValue={words(200)} />
        <text>end</text>
      </ScrollView>
    </view>
  ))
  await app.settle()
  let reachesEnd = async () => {
    handle.scrollTo({ y: handle.range().y })
    await app.settle()
    let end = app.find({ kind: "text", text: "end" }).box
    return end.y + end.height
  }
  expect(handle.range().y).toBeGreaterThan(0)
  expect(await reachesEnd()).toBeCloseTo(200, 0)
  let before = handle.range().y
  setWidth(200)
  await app.settle()
  expect(handle.range().y).toBeGreaterThan(before)
  expect(await reachesEnd()).toBeCloseTo(200, 0)
})

test("a field at its maxRows before and after the wrap scrolls to its caret", async (app) => {
  // Two paragraphs fill the two rows unwrapped too, so the field keeps its
  // size when they wrap. The font's rows are whole pixels, as the cap is.
  let layout = { width: FIELD_WIDTH, fontSize: 14, lineHeight: 1.4 }
  await app.mount(() => (
    <TextInput multiline maxRows={2} defaultValue={words(20) + "\n" + words(20)} layout={layout} />
  ))
  let field = app.findAll({ kind: "view" })[0]!.box
  let last = app.findAll({ kind: "text" }).at(-1)!.box
  expect(last.y + last.height).toBeLessThanOrEqual(field.y + field.height)
})

test("a long field that is built again keeps the offset of the ScrollView around it", async (app) => {
  let handle!: Scroll
  let [build, setBuild] = createSignal(0)
  await app.mount(() => (
    <ScrollView layout={{ width: 300, height: 200 }} scrollRef={(s) => (handle = s)}>
      {(build(), (<TextInput multiline defaultValue={words(200)} />))}
    </ScrollView>
  ))
  await app.settle()
  handle.scrollTo({ y: 500 })
  await app.settle()
  let range = handle.range().y
  setBuild(1)
  await app.settle()
  expect(handle.offset().y).toBe(500)
  expect(handle.range().y).toBe(range)
})

test("the first layout gives a field that wraps the height that it keeps", async (app) => {
  let texts = [
    words(40),
    "",
    "one",
    "one\n",
    "a\n\n" + words(20) + "\n",
    "x".repeat(200),
    "  two  spaces  " + words(20),
  ]
  let fields = texts.flatMap((text) => [
    { text, maxRows: undefined },
    { text, maxRows: 3 },
  ])
  let heights: number[][] = fields.map(() => [])
  await app.mount(() => (
    <view flexDirection="column">
      {fields.map((field, i) => (
        <view
          width={FIELD_WIDTH}
          flexDirection="column"
          onResize={(e) => heights[i]!.push(e.height)}
        >
          <TextInput
            multiline
            maxRows={field.maxRows}
            defaultValue={field.text}
            placeholder="Write here"
          />
        </view>
      ))}
    </view>
  ))
  await app.settle()
  // The font's lines are whole pixels, so no height is off by a rounding.
  for (let heard of heights) for (let height of heard) expect(height).toBeCloseTo(heard.at(-1)!, 1)
})

test("a line of a field that wraps is as tall as a field of one line", async (app) => {
  let one = app.ref()
  let many = app.ref()
  await app.mount(() => (
    <view flexDirection="column">
      <view ref={one}>
        <TextInput defaultValue="one" />
      </view>
      <view ref={many}>
        <TextInput multiline defaultValue="one" />
      </view>
    </view>
  ))
  await app.settle()
  expect(many.box.height).toBe(one.box.height)
})

test("a field that wraps takes no width from its text", async (app) => {
  let row: number[] = []
  let shared: number[] = []
  await app.mount(() => (
    <view flexDirection="column" alignItems="flex-start" width={400}>
      <view flexDirection="row" onResize={(e) => row.push(e.width)}>
        <TextInput multiline defaultValue={words(40)} endContent="end" />
      </view>
      <view flexDirection="row" width={400}>
        <text>label</text>
        <view flexDirection="column" flexGrow={1} onResize={(e) => shared.push(e.width)}>
          <TextInput multiline defaultValue={words(40)} />
        </view>
      </view>
    </view>
  ))
  await app.settle()
  // The first layout gives the widths that stay, as if the text were not there.
  for (let heard of [row, shared]) expect(new Set(heard).size).toBe(1)
})

test("a field that mounts leaves the ScrollView beside it its room", async (app) => {
  let heights: number[] = []
  await app.mount(() => (
    <view width={FIELD_WIDTH} height={400} flexDirection="column">
      <view flexGrow={1} flexBasis={0} minHeight={0} onResize={(e) => heights.push(e.height)} />
      <TextInput multiline defaultValue={words(40)} />
    </view>
  ))
  await app.settle()
  expect(heights[0]).toBeGreaterThan(0)
  expect(heights[0]).toBeCloseTo(heights.at(-1)!, 1)
})

test("the first layout keeps the caret's column free, as the lines do", async (app) => {
  // One width per pixel, so that in some of them that column moves a word.
  let heights: number[][] = Array.from({ length: 60 }, () => [])
  await app.mount(() => (
    <view flexDirection="column">
      {heights.map((heard, i) => (
        <view width={FIELD_WIDTH + i} flexDirection="column" onResize={(e) => heard.push(e.height)}>
          <TextInput multiline defaultValue={words(40)} />
        </view>
      ))}
    </view>
  ))
  await app.settle()
  for (let heard of heights) expect(heard[0]).toBeCloseTo(heard.at(-1)!, 1)
})

// A ScrollView whose content is built again when `rebuild` is called.
async function mountRebuilt(
  app: Parameters<Parameters<typeof test>[1]>[0],
  width: () => number,
  content: () => any,
) {
  let handle!: Scroll
  let [build, setBuild] = createSignal(0)
  await app.mount(() => (
    <view width={width()} flexDirection="column">
      <ScrollView layout={{ height: 200 }} scrollRef={(s) => (handle = s)}>
        {(build(), content())}
      </ScrollView>
    </view>
  ))
  await app.settle()
  return { handle, rebuild: async () => (setBuild((n) => n + 1), await app.settle()) }
}

test("a form as wide as its title keeps the offset when its field is built again", async (app) => {
  let { handle, rebuild } = await mountRebuilt(
    app,
    () => 300,
    () => (
      <view flexDirection="column" alignItems="center">
        <view flexDirection="column">
          <text fontSize={24}>A title</text>
          <TextInput multiline defaultValue={words(60)} />
        </view>
      </view>
    ),
  )
  handle.scrollTo({ y: Infinity })
  await app.settle()
  let end = handle.offset().y
  expect(end).toBeGreaterThan(100)
  await rebuild()
  expect(handle.offset().y).toBe(end)
})

test("a pane that is refreshed while it has no width opens where it was", async (app) => {
  let [width, setWidth] = createSignal(300)
  let { handle, rebuild } = await mountRebuilt(app, width, () => (
    <TextInput multiline defaultValue={words(200)} />
  ))
  handle.scrollTo({ y: 500 })
  await app.settle()
  setWidth(0)
  await app.settle()
  await rebuild()
  setWidth(300)
  await app.settle()
  expect(handle.offset().y).toBe(500)
})

test("a line of a split word draws all of its letters, in both editors", async (app) => {
  // Pairs that kern: alone, a line of them is wider than in its word.
  let texts = ["TokyoTower,Toronto", "AVATAVATAVATAVAT", "To.Ty.Ta.Te.To.Ty."]
  await app.mount(() => (
    <view flexDirection="row" flexWrap="wrap" alignItems="flex-start">
      {texts.flatMap((text) =>
        [60, 75, 95].map((width) => (
          <>
            <TextInput multiline defaultValue={text} layout={{ width, fontSize: 24 }} />
            <RichTextEditor defaultValue={plainDocument(text)} layout={{ width, fontSize: 24 }} />
          </>
        )),
      )}
    </view>
  ))
  await app.settle()
  let lines = app.findAll({ kind: "text" })
  expect(lines.length).toBeGreaterThan(texts.length * 3 * 2)
  for (let line of lines) {
    let natural = measureText(line.text!, fieldFontOf({ fontSize: 24 })).width
    expect(line.box.width).toBeGreaterThan(natural - 0.1)
  }
})

for (let multiline of [false, true]) {
  test(`a press on the padding puts the caret at the nearest place in the text, ${multiline ? "multiline" : "one line"}`, async (app) => {
    // Room for a field whose text is in the middle of it, and for one that
    // stands away from the origin.
    const LEFT = 30
    const TOP = 20
    const HEIGHT = 80
    let text = ""
    let first = { x: LEFT + 1, y: TOP + HEIGHT / 2 }
    let last = { x: LEFT + FIELD_WIDTH - 1, y: TOP + HEIGHT / 2 }
    await app.mount(() => (
      <view paddingLeft={LEFT} paddingTop={TOP} flexDirection="column" alignItems="flex-start">
        <TextInput
          multiline={multiline}
          defaultValue="one two"
          onInput={(v) => (text = v)}
          layout={{ width: FIELD_WIDTH, height: HEIGHT }}
        />
      </view>
    ))
    await app.settle()
    for (let pointerType of ["touch", "mouse"] as const) {
      await app.tap(first, { pointerType })
      await app.type("a")
      expect(text).toBe("aone two")
      await app.tap(last, { pointerType })
      await app.type("b")
      expect(text).toBe("aone twob")
      await app.key("Backspace")
      await app.tap(first, { pointerType })
      await app.key("Delete")
      expect(text).toBe("one two")
    }
    // From one padding to the other with the mouse selects it all.
    await app.drag(first, last, { pointerType: "mouse" })
    await app.type("c")
    expect(text).toBe("c")
  })
}
