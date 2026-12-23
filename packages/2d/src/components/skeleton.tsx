import { callRef, createEffect, onCleanup, untrack, useContext } from "@solidrt/core"
import type { Component } from "@solidrt/core"
import type { Atlas } from "../atlas.ts"
import { destroy, setTransition } from "../layer.ts"
import type { SpriteTransition, TransitionEndEvent } from "../layer.ts"
import { addSkeleton, setSkeleton } from "../skeleton.ts"
import type { Skeleton as SkeletonHandle } from "../skeleton.ts"
import type { SkeletonData } from "../skeleton-file.ts"
import { GroupContext, LayerContext } from "./context.ts"
import type { BubblingSpritePointerProps } from "./sprite.tsx"

/** A skeleton's props: its data and pages (mount-time), the placement of
 * its group, its skin, tint, order key and bound, the bubbling pointer
 * events of its group and the group's transition. */
export type SkeletonProps = BubblingSpritePointerProps & {
  /** The baked skeleton (loadSkeleton). Read at mount. */
  data: SkeletonData
  /** One atlas per page of the data, each one of the layer's. Read at
   * mount. */
  pages: Atlas[]
  skin?: string
  tint?: [number, number, number, number]
  renderOrder?: number
  /** Replaces the baked bound (see SkeletonOptions.bounds). */
  bounds?: [number, number, number, number] | null
  x?: number
  y?: number
  rotation?: number
  scale?: number | [number, number]
  visible?: boolean
  /** How placement changes animate (setTransition on the group). */
  transition?: SpriteTransition | string | null
  onTransitionEnd?: (event: TransitionEndEvent) => void
  ref?: (skeleton: SkeletonHandle) => void
}

/**
 * A skeleton (addSkeleton) in the enclosing layer, under the enclosing
 * group: its bones are groups (`ref` gives the handle, `bones` by name),
 * a mixer (createMixer) plays its clips. Renders nothing of its own in the
 * tree; it draws in its layer's views.
 */
export let Skeleton: Component<SkeletonProps> = props => {
  let layer = useContext(LayerContext)
  let parent = useContext(GroupContext)
  let skeleton = untrack(() => addSkeleton(layer, props.data, { pages: props.pages, parent }))
  createEffect(
    () => [props.x, props.y, props.rotation, props.scale, props.visible, props.skin, props.tint, props.renderOrder, props.bounds] as const,
    ([x, y, rotation, scale, visible, skin, tint, renderOrder, bounds]) => setSkeleton(skeleton, { x, y, rotation, scale, visible: visible !== false, skin, tint, renderOrder, bounds }),
  )
  // After the placement effect, so the mount pose snaps before writes
  // animate.
  createEffect(
    () => props.transition,
    transition => setTransition(skeleton.group, transition ?? null),
  )
  createEffect(
    () => [props.onPointerDown, props.onPointerMove, props.onPointerUp, props.onPointerCancel, props.onWheel, props.onTap, props.onTransitionEnd] as const,
    ([down, move, up, cancel, wheel, tap, end]) => {
      let group = skeleton.group
      group.onPointerDown = down
      group.onPointerMove = move
      group.onPointerUp = up
      group.onPointerCancel = cancel
      group.onWheel = wheel
      group.onTap = tap
      group.onTransitionEnd = end
    },
  )
  callRef(() => props.ref, skeleton)
  onCleanup(() => destroy(skeleton))
  return null
}
