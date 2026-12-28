# Animation

SolidRT has two tools for animation:

- The `transition` prop. You declare the motion on the element, and the
  runtime plays it. No JavaScript runs in each frame.
- `onFrame`. Your code runs before each frame and calculates the motion.

Use `transition` for most motion: a press, a panel that opens, a list that
changes. Use `onFrame` for motion that you calculate from the time, for
example a clock hand or a wave.

## Animate a prop change

Add `transition` to an element. When a listed prop gets a new value, the
element moves to the new value. It does not jump.

```tsx nocheck
let [pressed, setPressed] = createSignal(false)

<view
  scale={pressed() ? 0.95 : 1}
  transition={{ scale: { duration: 200, bounce: 0.3 } }}
  onPointerDown={() => setPressed(true)}
  onPointerUp={() => setPressed(false)}
  padding={16}
>
  <d-rect color="#2a3a55" radius={10} />
  <text color="white">Press me</text>
</view>
```

There are two types of motion:

- **A spring.** This is the default. `duration` is the time in ms until
  the motion stops. `bounce` sets the overshoot: 0 (the default) does not
  overshoot, and a positive value overshoots.
- **A tween.** Name a curve to get a tween: `{ duration: 300, curve:
  "ease-out" }`. The curves are `linear`, `ease`, `ease-in`, `ease-out`,
  `ease-in-out`, or four cubic-bezier values.

A string is a short form: `"300ms ease-out"` is a tween, and `"300ms"` is a
spring. `delay` holds the motion before it starts.

The `all` key covers all props of the element that can animate. A string
alone is the short form of `all`:

```tsx nocheck
<view opacity={visible() ? 1 : 0} transition="200ms ease-out">
```

The props that can animate are numbers, `color` and `shadow`. For example:
`x`, `y`, `opacity`, `scale`, `rotate`, `radius`, `strokeWidth`, and the
`x`, `y`, `w` and `h` of a detached element. A gradient does not animate.

`onTransitionEnd` tells you when a motion is complete.

## Enter and exit

`from` gives the value at which an element starts when it appears. The
element then moves to the value in its props. `exit` gives the value to
which an element moves when you remove it. The element stays on the screen
until the exit is complete. An element that was never on the screen has no
exit.

```tsx nocheck
const SLIDE = { duration: 500, bounce: 0.2, from: -80, exit: 80 } satisfies Transition
const FADE = {
  duration: 350,
  curve: "ease-out",
  from: 0,
  exit: { value: 0, curve: "ease-in", duration: 200 },
} satisfies Transition

<view gap={12} transition={{ stagger: 70 }}>
  <For each={rows()}>
    {(label) => (
      <view x={0} opacity={1} transition={{ x: SLIDE, opacity: FADE }}>
        <text color="white">{label}</text>
      </view>
    )}
  </For>
</view>
```

Each row slides in from the left and fades in. When you remove a row, it
slides to the right and fades out.

The object form of `exit` gives the exit its own motion. An `ease-out`
enter looks wrong when it plays in reverse, so the exit above uses
`ease-in`.

`stagger` on the parent adds a delay to each enter and exit in it. In this
example, the delay is 0 ms for the first row, 70 ms for the second, and
140 ms for the third.

When you remove an element, the exits of all elements in it also play. A
panel can thus remove all of its rows with one exit each.

## Layout changes

The layout moves an element when the content changes. For example, you
remove a row above it, a list changes its sequence, or a card gets more
text. The `layout` key makes the element slide from its old box to its new
box:

```tsx nocheck
const SLIDE = { duration: 400, bounce: 0.15 } satisfies Transition

<For each={rows()}>
  {(label) => (
    <view transition={{ layout: SLIDE }} padding={16}>
      <d-rect color="#2a3a55" radius={10} />
      <text color="white">{label}</text>
    </view>
  )}
</For>
```

The slide changes the position and the size. When the size changes, the
children get a new layout in each frame. For example, the text wraps again.

A `layout` slide is relative to the parent. When a parent moves, its
children move with it at once. Put `layout` on each level that must slide.

`layout: true` uses the motion of the `all` key.

## Pause and slow down

`timeScale` sets the speed of the motion in a subtree. Use it to pause a
sequence and to continue it from the same point:

```tsx nocheck
let [paused, setPaused] = createSignal(false)

<view flex={1} timeScale={paused() ? 0 : 1}>
  <d-view x={400} transition={{ x: { duration: 4000, curve: "linear", from: { value: 0, delay: 1000 } } }}>
    <d-rect w={40} h={40} color="#fff" />
  </d-view>
</view>
```

- `0` stops the motion. `1` is the normal speed. `0.5` is half speed.
  `null`, or no prop, sets no speed.
- The speed applies to transitions, delays, `from`, `exit`, `stagger` and
  `layout` slides.
- The nearest element with a `timeScale` sets the speed. A child with
  `timeScale={1}` continues to move in a stopped parent.
- A stopped subtree does not request frames. `settle` resolves.
- When you remove an element, its exit uses the speed of its parent. Thus,
  the exit of a removed stopped element plays.
- A negative, `NaN` or infinite value causes a `TypeError`.

`timeScale` does not apply to your `onFrame` functions, timers, video and
audio. Multiply your own step by `timeRate(ref)`. This function gives the
speed of the element. When the runtime deletes the element, it gives
`null`. A removed element that plays its exit still gives its speed.

Put `timeScale` on the part that plays the sequence. Do not put it on a
screen with controls: a stopped switch or button does not show its motion.

## Motion in each frame

`onFrame` calls your function before each frame. It gives the frame time
in ms:

```tsx nocheck
let [angle, setAngle] = createSignal(0)
onFrame((time) => setAngle(time / 1000))

<d-view x={100} y={100} rotate={angle()}>
  <d-rect x={-20} y={-20} w={40} h={40} color="tomato" />
</d-view>
```

Use detached elements (`<d-*>`) for this motion. A detached element has no
layout box, so a new value does not start a layout pass.

The runtime draws a frame only when something changes. While an `onFrame`
function is active, the app draws each frame. Thus, stop the function when
you do not need it. `onFrame` returns a function that stops it. When you
remove the component, the function also stops. For a slow change, for
example a countdown, use `onFrame(fn, { demand: false })`: the app draws
only when the function writes a value.

## What to animate

Some props are fast to animate, and some are slow:

- **Fast:** the transform props of a `<view>` (`x`, `y`, `scale`, `rotate`)
  and `opacity`. The runtime applies them after the layout. The geometry of
  a detached element is also fast.
- **Slow:** the layout props, for example `width`, `height`, `left` and
  `padding`. Each change starts a layout pass for the element and its
  neighbors. Do not write them in each frame. For a change of size, use the
  `layout` slide, or `scale`.

`opacity` on a `<view>` fades the view and all its children as one group.
This needs an extra layer. To fade one shape, put the alpha in its `color`,
for example `#2a3a5580`. This costs nothing.

## Pixel snapping

The runtime draws each box and each text on whole device pixels. This keeps
edges and text sharp. The effect on motion is as follows:

- **A transition that moves an element** stops the snapping for that
  element and its children while it runs. The motion is smooth. This
  applies to `x`, `y`, `scale`, `rotate`, the transform origin,
  `perspective` and a `layout` slide.
  When the transition ends, the element moves onto its pixel. This last
  move is at most one device pixel.
- **A transition with a `delay`** does not stop the snapping during the
  delay. The element does not move in that time.
- **A value that you write directly** is not a transition. A translate or a
  scroll offset then moves in steps of one device pixel. To move an element
  smoothly, use a transition.

For an element that must not make the last move, set `pixelSnap={false}`.
The runtime then does not snap the element or its children, in motion and
at rest. Use it for large text and drawn art that animate, for example a
title with letters that move:

```tsx nocheck
<view pixelSnap={false}>
  <d-view scale={big() ? 1.2 : 1} transition={{ scale: { duration: 300, bounce: 0.4 } }}>
    <d-text fontSize={64}>Title</d-text>
  </d-view>
</view>
```

Without snapping, text is less sharp at rest and a line of 1 px can show on
two rows. Do not use `pixelSnap={false}` for body text or thin lines. A
`pixelSnap={true}` on a child does not start the snapping again.

## Common errors

**The first value does not animate.** The runtime sets all values before the
first frame of an element without motion. To animate the first value, use
`from`.

**`stagger` on the animating element does nothing.** Put `stagger` on a
parent. The children must declare `from` or `exit`.

**An enter plays one time.** `from` plays when the element mounts. To
play it again, mount the element again, for example with a keyed `<Show>`.

**A tween starts again for a new target.** The tween then starts from the
current value, with its full duration. A spring keeps its speed. For motion
that can change direction, for example a drag or a toggle, use a spring. If you write the
target again, the tween continues.

**A removed element leaves the layout at once.** During its exit, the
element stays on the screen, but its neighbors move into its space
immediately. To make the neighbors slide, give them a `layout` slide.

**`width` and `height` are not in `transition`.** They are layout props.
Use the `layout` slide, `scale`, or the `w` and `h` of a detached element.

**An element moves a small distance when its transition ends.** The
snapping starts again at the end of the transition. Set `pixelSnap={false}`
on the element or on a parent. Refer to [Pixel snapping](#pixel-snapping).

## Test an animation

A coding agent that uses [sol mcp](/tools/) can slow the frame clock, stop
it, and move it one frame at a time. It can then take a screenshot of each
step.
