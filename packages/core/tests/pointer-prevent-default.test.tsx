// preventDefault() on a pointer down: the runtime's focus step after the
// handlers (the blur of a node outside the press, the text session of a
// focused node under it) does not run, and the handlers around it still do.

import { test, expect } from "@solidrt/test"
import { focusedNode, setFocus, textInputActive } from "@solidrt/core"

const SIZE = 40

test("a prevented press neither blurs nor starts a text session", async app => {
  let field: { id: number } | undefined
  let inside = app.ref()
  let outside = app.ref()
  let plain = app.ref()
  let around = 0
  await app.mount(() => (
    <view flexDirection="row" onPointerDown={() => around++}>
      <view ref={(n: { id: number }) => (field = n)} width={SIZE * 2} height={SIZE} onTextInput={() => {}}>
        <view ref={inside} width={SIZE} height={SIZE} onPointerDown={e => e.preventDefault()} />
      </view>
      <view ref={outside} width={SIZE} height={SIZE} onPointerDown={e => e.preventDefault()} />
      <view ref={plain} width={SIZE} height={SIZE} onPointerDown={() => {}} />
    </view>
  ))
  setFocus(field!.id)
  expect(textInputActive()).toBe(false)
  await app.tap(inside)
  expect(textInputActive()).toBe(false)
  await app.tap(outside)
  expect(focusedNode()).toBe(field!.id)
  expect(around).toBe(2)
  await app.tap(plain)
  expect(focusedNode()).toBe(null)
})
