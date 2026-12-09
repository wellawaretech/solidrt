// The runtime-free half of the input surface, importable as
// `@solidrt/core/input` by modules that must stay headless (the camera
// controls and their checks run on the bare flux binary, which has no
// event bus). The map, the control-side axes contract and the keyboard
// device are pure; the gamepad device and the pointer feed need the
// runtime and live on the main entry. The arena and the slop test are
// pure too, for a package's own pointer dispatch (the 2d and 3d scenes'
// taps): the same arena object as the main entry's, one per app.
export { createInputMap } from "./input-map"
export type { ActionKind, ActionValue, ActionsDecl, Binding, DeltaSink, DeviceName, GestureListener, InputDevice, InputDeviceSet, InputMap, InputSource, RebindOptions, RebindPart } from "./input-map"
export { chord, doubleTap, hold, invert, scale, tap } from "./input-processors"
export { resolveSource } from "./input-id"
export { createAxes, combineRates } from "./input-axes"
export type { Axes, AxesDecl, AxesHooks, AxisKind, AxisValue, Vec2 } from "./input-axes"
export { keyboard } from "./input-keyboard"
export type { KeyboardDevice, KeyboardVec2Keys } from "./input-keyboard"
export { arena } from "./arena"
export type { ArenaOwner } from "./arena"
export { pastSlop } from "./gesture"
