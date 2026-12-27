# Transitions

A transition animates a change of a prop. You write the new value, and the
runtime moves the element to it. No JavaScript runs in the frames between.

```tsx nocheck
<view
  scale={pressed() ? 0.95 : 1}
  transition={{ scale: { duration: 200, bounce: 0.3 } }}
>
```

This page lists the props. For examples and advice, refer to the
[Animation](/guides/animation/) guide.

All elements but `<span>` take these props:

{{ fields packages/core/src/types.d.ts TransitionProps }}

| Prop | Default | Description |
| --- | --- | --- |
| `transition` | none | Which props to animate, and how. A string applies to all props that can animate. |
| `timeScale` | from the parent | The speed of the motion in this subtree. `0` stops it, `1` is normal, `0.5` is half speed. |
| `onTransitionEnd` | none | Runs when a prop gets to its new value. |

The event of `onTransitionEnd` tells which prop:

{{ fields packages/core/src/types.d.ts TransitionEndEvent }}

| Field | Description |
| --- | --- |
| `property` | The name of the prop, or `"layout"` for the end of a `layout` motion. |

## The transition object

A key of the object is the name of a prop. The value is the motion of that
prop. The object can also have these keys:

{{ fields packages/core/src/types.d.ts TransitionProps.transition }}

| Key | Default | Description |
| --- | --- | --- |
| `all` | none | The motion of all props that have no key of their own. It cannot have `from` or `exit`. |
| `layout` | none | The motion when the layout moves the element or changes its size. `true` uses the motion of `all`. |
| `stagger` | none | Extra delay for each next enter or exit in this element, in ms. It must be more than 0. |

### Props that can animate

The element must have the prop:

{{ values packages/core/src/types.d.ts TransitionPropName }}

A gradient does not animate. `radius` and `clipRadius` animate only as one
number. When you write `null` to a prop, its animation stops and the prop
changes at once. Only a `shadow` can animate to `null`.

## The motion

The motion of a prop is an object. With a `curve` it is a tween. Without a
`curve` it is a spring. It can also be a string, the [short form](#short-form):

{{ decl packages/core/src/types.d.ts Transition }}

When you keep a motion in a variable, write `satisfies Transition` after it.
The object has these fields:

{{ fields packages/core/src/types.d.ts TransitionSpring TransitionTween }}

| Field | Default | Description |
| --- | --- | --- |
| `duration` | required | The time of the motion, in ms. For a spring, this is the time until it is almost at rest. |
| `curve` | none | Makes the motion a tween, with this curve. Four numbers are a cubic bezier curve, as in CSS. |
| `bounce` | `0` | For a spring: how far it goes past the new value. More than -1, and not more than 1. A negative value is slower. |
| `delay` | `0` | The time before the motion starts, in ms. |
| `from` | none | The value at which a new element starts. This is the enter animation. |
| `exit` | none | The value to which a removed element goes. The element leaves the layout at once, but stays on the screen until the motion is complete. |

When the prop changes during the motion, a spring continues from its position
and with its speed. A tween starts again from its position, with its full
duration.

`from` and `exit` can also be an object, to give the enter or the exit a motion
of its own:

{{ fields packages/core/src/types.d.ts TransitionEndpoint }}

| Field | Default | Description |
| --- | --- | --- |
| `value` | required | The value to start at, or to go to. |
| `duration`, `delay` | from the motion | The time of this motion, in ms. |
| `curve` | from the motion | Makes this motion a tween. |
| `bounce` | from the motion | Makes this motion a spring. |

## Short form

A string is a short form of the motion. `transition="200ms ease-out"` is the
short form of `transition={{ all: "200ms ease-out" }}`.

| String | Motion |
| --- | --- |
| `"300ms"` | A spring of 300 ms, without bounce. |
| `"300ms ease-out"` | A tween. |
| `"300ms ease-out 100ms"` | A tween with a delay of 100 ms. |

A string cannot have a `bounce`, a bezier curve, `from` or `exit`.

## Time scale

The nearest element with a `timeScale` sets the speed. The values do not
multiply. `null` is the same as no prop. A negative or infinite value throws a
`TypeError`.

`timeScale` does not apply to `onFrame`, timers, video and audio. For your own
motion, multiply the step by `timeRate(ref)`.
