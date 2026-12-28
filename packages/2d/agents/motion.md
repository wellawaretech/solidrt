# @solidrt/2d - motion

Retargeted (native) motion, frame-rate motion and frame animation. Read
../AGENTS.md first: it carries the model this file builds on.

## Retargeted motion

Retargeted motion is NATIVE: `setTransition(sprite, { position:
{ duration: 700, bounce: 0.3 }, ... })` (or the `transition` prop) makes
setSprite writes TARGETS the core animates toward - position/scale
(w/h) on the shared spring/tween math, rotation along the quaternion
geodesic (always the short arc; a spring keeps its velocity through
retargets). JS costs one write per target CHANGE, zero per frame; the
running tracks drive frame demand themselves, and settled sprites cost
nothing (bench: 400 retargets ~4ms, once a second - vs ~5ms per FRAME
moving the same population imperatively). Retargeting every frame is
also a legitimate pattern, not an abuse: rewriting a spring's TARGET
each frame to chase a moving point (a follow-camera trailing a moving
sprite) rides the spring's smoothing for free - a spring keeps its
velocity through retargets, so the chase stays fluid. A mount pose snaps
unless a component's `from` (2d units: `position: { from: [x, y] }`,
`rotation: { from: angle }`, `scale: { from: [w, h] }`, a group's
`from: s` or `from: [x, y]`, negative mirroring, so a group scale
transition from `[-1, 1]` to `[1, 1]` turns a subtree over natively,
through the collapsed pose at its middle) animates the sprite in from there - once, and only when the
declaration lands in the tick that added the sprite (the `<Sprite>` prop
or a setTransition right after addSprite; a later one animates
writes only). A component's `exit` (same units) is where it animates to
when destroy lets go of it: the sprite stays drawn
while it leaves and is a GHOST meanwhile - no pick, raycast, overlap,
sweep or pointer event sees it - then frees when the last exit settles
(a bullet never hits a corpse; an entering sprite is live from its
first frame, whatever `from` it passes through). A sprite destroyed
before a frame had it (in the tick that added it) plays no exit: it was
never seen, and it frees at once. Either endpoint takes
the object form `{ value, duration?, curve?, bounce?, delay? }` to own
its direction's motion (an ease-out enter, an ease-in exit), and `delay`
on an entry holds its writes that long on the animation clock (a late
frame catches up, so a hitch never shifts a held start). `stagger` (ms)
goes on a GROUP's declaration (`setTransition(group, ...)` / `<Group
transition>`), never on the sprites: it spaces the enters and exits of
everything under the group that begin in one frame by `index * stagger`
(add order in, tree order out whatever the destroy order; nearest
declaring group wins), and
cascades nothing unless the sprites declare `from`/`exit` - a hand of
cards fanning in, a menu popping in, is one `stagger` on the group. For
the sprites straight under the layer (no group) the layer's root carries
it: `createSpriteLayer(texture, { stagger })` / `layer.setStagger(ms)`.
Each natural settle calls the handle's `onTransitionEnd` (plain field,
or the `<Sprite>`/`<Group>` prop) with `{ component }` - target-only,
never on a cancel, snap or exit; the raw "spatialTransitionEnd" engine
event (sol:events, node = sprite.node) stays for flux:spatial consumers.
See examples/springs.tsx (tap a sprite: it leaves through its `exit`).

PAUSE and time scale are declarations on the same nodes:
`layer.setTimeScale(scale)` / `<SpriteLayer timeScale>` for the layer,
`setTimeScale(group | sprite, scale)` / `<Group timeScale>` / `<Sprite
timeScale>` for a subtree or one sprite, pause or slow the native motion
of a subtree: transitions with their delays, enters (`from`), exits and
`stagger` slots. 0 freezes (a pause that leaves the app's UI moving), 1
is app time, other values are slow or fast motion; `null` (or no prop)
declares nothing. The nearest declaring node wins, never a product
(Godot's process_mode shape): in a frozen layer a `<Group
timeScale={1}>` keeps running, and a sprite's own transitions follow its
own declaration. A frozen subtree asks for no frames (`settle`
resolves); the write that resumes it brings the frame. Writes while
frozen behave as always: undeclared components snap, declared ones
retarget and wait, and a sprite added frozen sits at its `from`. A
destroyed subtree leaves at the rate of the tree it leaves from: it
waits under a frozen ancestor (the layer's `dispose` still cuts it
short), and destroying the frozen group or sprite itself never strands
it. A negative, NaN or infinite scale throws a TypeError. Not covered:
frame animations, unless given a `clock` (see Frame animation), and your
own `onFrame` logic, timers and audio - multiply your step by
`layer.timeRate()` / `timeRate(sprite)`, the effective rate (null for a
destroyed handle and after `dispose`). The dev clock (`/clock?scale=`)
scales app time underneath.

## Frame-rate motion

Frame-rate motion only JS can compute (physics, flocking) bypasses the
declarative layer: `ref` the sprite, call `setSprite` from `onFrame` (a
~7us core transform write per moved sprite - fine to a few thousand;
past that use the records layer). Signals carry structure and slow
state - a `<Sprite x={sig()}>` re-running 60 times a second works but
re-runs an effect per sprite per frame for nothing.

## Frame animation

Frame animation (animation.ts): `createAnimation(frames, fps, { loop })`
is a clip with a shared clock on the app's frame time (it freezes with
the dev clock and plays at its own speed under `sol render`) stepping
every attached sprite
(`anim.add(sprite)` / `remove`; `play`/`pause`; `frame()`/`playing()`
read the clock, methods like the 3d mixer's `playing()`; `loop: false`
holds the last frame and fires `onFinish`, the mixer's name for it in
@solidrt/3d). One no-demand frame callback per playing clip, one
setSprite per sprite per STEP - an 8fps cycle is 8 publishes and 8
presents a second regardless of display rate, and a paused clip costs
nothing. A sprite belongs to at
most one animation (add detaches the previous); removed sprites prune
lazily on the next step. Works on both layer kinds; with `<Sprite>`,
attach via `ref` and leave the `frame` prop off - the clip owns that
field (the prop effect passes absent props as undefined, which setSprite
keeps, so other props stay reactive). A clip is a JS clock, so a layer's
`setTimeScale` does not reach it by itself: `createAnimation(frames, fps,
{ clock: layer })` (a group or a sprite works too) runs the clip at that
handle's `timeRate`, read every frame, so the one pause that freezes the
world's transitions holds its walk cycles as well, and a slow-motion
group slows the flipbooks in it.
