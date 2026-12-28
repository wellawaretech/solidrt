export * from "./renderer"
export { setFocus, focusedNode, startTextInput, textInputActive, measureText, prepareText, breakLines, warmText, layoutNextLine, unitInk, getBoundingBox, getBoundingBoxViewport, getLayoutBox, getScrollOffset, timeRate, snapshotTexture, onPointerMove } from "./core"
export type { BoundingBox, GlobalPointerEvent, TextLine } from "./core"
export { setTextRendering, textRendering } from "./text-rendering"
export type { TextRenderingOptions, TextRenderingPolicy } from "./text-rendering"
export { parseColor, mixColors, withAlpha, brightness, createLinearGradient, createRadialGradient } from "./color"
export type { Gradient, GradientStop } from "./color"
export { onFrame, frameTime, requestFrame, onBeforeRender, onLayout, onResize, onWindowFocus, onWindowBlur, onBack, requestBack, onLink, openLink, onSuspend, onQuit, onContextRestored, exit, background, registerProtocolHandler } from "./window"
export type { BackEvent, BeforeRenderOptions, ContextRestoredEvent, FrameOptions, LifecycleHandler } from "./window"
export { windowSize, safeArea, displayScale, pointsPerMm, windowFocused, keyboardHeight, lockPointer, pointerLocked } from "./window"
export { touch, setTouch } from "./touch"
export type { TouchMetrics } from "./touch"
export { touchFeedback, stopTouchFeedback, touchFeedbackSupport } from "./haptics"
export type { FeedbackOptions, HapticIntent, HapticLevel, HapticSupport, ImpactWeight } from "./haptics"
export { slice, setSliceBudget, sliceBudget, slicesQueued, sliceStats } from "./slice"
export type { SliceOptions, Sliced } from "./slice"
export { createRegion, createRegionGrid, createStreamingSource, setResidencyBudget, setResidencyLimit } from "./residency"
export type { Region, RegionCell, RegionGrid, RegionGridOptions, RegionHandle, RegionHandler, RegionHooks, RegionOptions, RegionState, StreamingSource } from "./residency"
export { env, availability, permission } from "./environment"
export { quality, setQuality, QUALITIES } from "./quality"
export type { Quality } from "./quality"
export { setCadenceHold, resetCadenceHold, cadenceHold } from "./cadence"
export type { CadenceHoldPolicy, CadenceHoldState } from "./cadence"
export { runtimePolicies, framePacing, setFramePacing, snapshotRasterBudget, setSnapshotRasterBudget, powerPreference, setPowerPreference, garbageCollection, setGarbageCollection } from "./policy"
export type { PolicySource, FramePacingMode, FramePacingState, SnapshotRasterBudgetState, PowerPreference, PowerPreferenceState, GarbageCollectionState, GarbageCollectionOptions } from "./policy"
export type { Availability, PermissionState, InputDevices, SystemTheme, Orientation, Visibility, Launch } from "./environment"
export { gamepads } from "./gamepad"
export type { GamepadState } from "./gamepad"
export { capabilities } from "./capabilities"
export type { Capabilities, WindowSizeClass } from "./capabilities"
export { createArrayTexture, createCubeTexture, createTexture, createTexture3D } from "./gpu"
export type { TextureId } from "./gpu"
export { createImage, decodeImage, encodeImage, encodeTexture, transcodeTexture } from "./image"
export { createCursor } from "./cursor"
export type { CursorFrame, CursorId, CursorName, CursorOptions } from "./cursor"
export type { DecodedImage, ImageSource, TextureCodec, TranscodedTexture } from "./image"
export { isKtx2, textureSettings, textureSettingFor, unmatchedTextureFiles, unmatchedTextureNames, DEFAULT_TEXTURE_SETTINGS } from "./textures"
export type { GlobMatcher, GlobScan, TextureFileRule, TextureKind, TextureSetting, TextureSettings, TextureSource } from "./textures"
export { parseSvg, svg } from "./svg"
export { Logo } from "./logo"
export type { LogoProps } from "./logo"
export { withTextDefaults, textDefaults, TEXT_DEFAULT_KEYS } from "./text-defaults"
export type { TextDefaultValues } from "./text-defaults"
export type { TextDefaultKey, TextDefaultsOptions } from "./types"
export type { SvgDocument, SvgDraw } from "./svg"
export { createScroll } from "./scroll"
export { warnOnce } from "./warn"
export { followBox } from "./follow"
export type { FollowedBox } from "./follow"
export type { Scroll, ScrollAxis, ScrollBehavior, ScrollOffset, ScrollOptions, ScrollToOptions } from "./scroll"
export { createVirtualizer } from "./virtualizer"
export type { IndexRange, ScrollToIndexOptions, Virtualizer, VirtualizerOptions, VirtualizerState, VirtualRow } from "./virtualizer"
export { arena } from "./arena"
export type { ArenaOwner } from "./arena"
export { createPan } from "./pan"
export type { PanAxis, PanOptions } from "./pan"
export { createTransform } from "./transform"
export type { TransformDelta, TransformOptions } from "./transform"
export { createSwipe, classifySwipe } from "./swipe"
export type { SwipeDirection, SwipeOptions } from "./swipe"
export { createLongPress } from "./long-press"
export type { LongPressOptions } from "./long-press"
export { createDoubleTap } from "./double-tap"
export type { DoubleTapOptions } from "./double-tap"
export { createTap } from "./tap"
export type { TapOptions } from "./tap"
export { pastSlop } from "./gesture"
export type { PointerPoint } from "./gesture"
export { createVelocityTracker, flingVelocity, FLING_MIN_VELOCITY } from "./velocity"
export { originCell, snapOrigin } from "./origin"
export type { Velocity, VelocityTracker } from "./velocity"
export { channelElements, sampleChannel } from "./clip"
export type { Clip, ClipChannel, ClipCurve, ClipMarker } from "./clip"
export { createClipMixer } from "./mixer"
export type { ClipAdditiveReferenceSpec, ClipBlendKind, ClipLayerOptions, ClipMarkerEvent, ClipMaskEntry, ClipMaskSpec, ClipMixer, ClipMixerOptions, ClipMixerSubject, ClipPlayOptions } from "./mixer"
export { createInputMap } from "./input-map"
export type { ActionKind, ActionValue, ActionsDecl, Binding, DeltaSink, DeviceName, GestureListener, InputDevice, InputDeviceSet, InputMap, InputSource, RebindOptions, RebindPart } from "./input-map"
export { chord, doubleTap, hold, invert, scale, tap } from "./input-processors"
export { resolveSource } from "./input-id"
export { createAxes } from "./input-axes"
export type { Axes, AxesDecl, AxesHooks, AxisKind, AxisValue, Vec2 } from "./input-axes"
export { keyboard } from "./input-keyboard"
export type { KeyboardDevice, KeyboardVec2Keys } from "./input-keyboard"
export { gamepad } from "./input-gamepad"
export type { GamepadDevice } from "./input-gamepad"
export { createPointerFeed } from "./input-pointer"
export type { PointerFeed, PointerFeedOptions, PointerSource } from "./input-pointer"
export type {
  Element,
  LayoutProps,
  TransformProps,
  InputProps,
  TransitionProps,
  Transition,
  TransitionCurve,
  TransitionPropName,
  TransitionEndEvent,
  BoxResizeEvent,
  ResizeProps,
  PointerEvent,
  WheelEvent,
  KeyEvent,
  TextEvent,
  TextInputHints,
  PaintProps,
  StrokeProps,
  StrokeJoinProps,
  ShadowProps,
  FilterProps,
  BlendMode,
  DrawStyle,
  StrokeCap,
  StrokeJoin,
  WindowProps,
  WindowShaderProps,
  ViewProps,
  RectProps,
  OvalProps,
  LineProps,
  PathProps,
  TextProps,
  FontFamily,
  FontStyle,
  FontWeight,
  TextDecoration,
  TextAlign,
  TextOverflow,
  TextOutline,
  TextBlendMode,
  TextureProps,
  ShaderProps,
  Color,
  Pct,
} from "./types"
export type { BreakLinesOptions, MeasureTextOptions, PreparedText, TextLines, TextRunRange, WarmTextEntry } from "flux:rendertree"

// A percentage value for dimensional props (e.g. transformOrigin): `pct(50)` is
// half the element box. Keeps percentages a first-class branded value rather
// than a string that has to be parsed - a bare number stays pixels.
export let pct = (v: number): import("./types").Pct => ({ __unit: "pct", v })

// --- Authoring-surface re-exports -------------------------------------------
// A SolidRT app is built from three substrate packages: @solidjs/signals
// (reactivity), solid-js (control-flow components), and @solidjs/universal (the
// renderer factory, surfaced via ./renderer). Forwarding the app-facing pieces
// here means an app imports its whole vocabulary from "@solidrt/core" instead of
// having to know which substrate package each symbol lives in. These are already
// peerDependencies, so this adds no new dependency. Curated on purpose - do not
// `export *` from solid-js, which would leak DOM/hydration-only helpers that are
// meaningless on the flux runtime.

// Reactivity (from @solidjs/signals).
export {
  createSignal,
  createMemo,
  createEffect,
  createRenderEffect,
  createRoot,
  createStore,
  createProjection,
  snapshot,
  reconcile,
  merge,
  omit,
  mapArray,
  repeat,
  untrack,
  flush,
  onCleanup,
  onSettled,
} from "@solidjs/signals"
export type { Accessor, Setter, Signal, Store, StoreSetter } from "@solidjs/signals"

// Async and optimistic state (from @solidjs/signals). `isPending` and
// `latest` read an async value's in-flight change, `refresh` re-asks it
// and `affects` marks it as changing; `action` runs a mutation as a
// transition, and the optimistic primitives show the expected value until
// it completes. See CHEATSHEET.md "Async" and "Actions & optimistic".
export {
  action,
  createOptimistic,
  createOptimisticStore,
  isPending,
  latest,
  refresh,
  affects,
} from "@solidjs/signals"
export type { Refreshable } from "@solidjs/signals"

// Owner and lifecycle (from @solidjs/signals). `createRoot` above is the fourth
// member of this group - it creates an owned scope, these reach the owner it
// established. Capture an owner to restore it across an async boundary
// (`runWithOwner(owner, ...)`), or pass null to detach.
export { getOwner, runWithOwner, createOwner, isDisposed } from "@solidjs/signals"
export type { Owner } from "@solidjs/signals"

// Control flow, components, and context (from solid-js).
export {
  For,
  Show,
  Switch,
  Match,
  Repeat,
  Loading,
  Errored,
  Reveal,
  lazy,
  createUniqueId,
  createContext,
  useContext,
  children,
} from "solid-js"
export type {
  Component,
  ParentComponent,
  FlowComponent,
  VoidComponent,
  ComponentProps,
} from "solid-js"

// --- Removed in Solid 2.0 (deprecation stubs) -------------------------------
// These symbols no longer exist in Solid 2.0. They are re-exported as `never`
// so that imports keep resolving and the IDE surfaces a strikethrough plus the
// migration hint instead of an opaque "not exported" error. See CHEATSHEET.md
// "Removed (with replacements)".

/**
 * @deprecated Removed in Solid 2.0. Use `<For keyed={false}>` - `item` becomes
 * an accessor and `i` a plain number. See CHEATSHEET.md "Removed".
 */
export const Index: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Default microtask batching applies; call
 * `flush()` to apply pending writes synchronously.
 */
export const batch: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use `createMemo`, a split `createEffect`, or
 * the function-form `createSignal`.
 */
export const createComputed: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use async computations with `<Loading>`,
 * e.g. `createMemo(() => fetchX(id()))`.
 */
export const createResource: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use built-in transitions: `isPending`,
 * `<Loading>`, or the optimistic APIs.
 */
export const startTransition: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use built-in transitions: `isPending`,
 * `<Loading>`, or the optimistic APIs.
 */
export const useTransition: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use split effects - the compute phase makes
 * dependencies explicit.
 */
export const on: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use `<Errored>` or the effect `error` option.
 */
export const onError: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use `<Errored>` or the effect `error` option.
 */
export const catchError: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Store setters are draft-first by default.
 */
export const produce: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use `createStore` with draft setters.
 */
export const createMutable: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use `createStore` with draft setters.
 */
export const modifyMutable: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use async iterables in computations, or a
 * `createEffect` to push values out.
 */
export const from: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use async iterables in computations, or a
 * `createEffect` to push values out.
 */
export const observable: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Use `mapArray`, which handles non-keyed too.
 */
export const indexArray: never = undefined as never

/**
 * @deprecated Removed in Solid 2.0. Error boundaries heal automatically.
 */
export const resetErrorBoundaries: never = undefined as never
