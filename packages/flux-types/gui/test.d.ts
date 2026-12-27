/**
 * The node verbs of a gui test: finding and reading the nodes of the render
 * tree. A GUI build of Flux with the test module has them, which is the
 * SolidRT dev client; an app test reaches them through
 * `@solidrt/test`, whose locators are built on this module.
 *
 * A node reads as the control API's `/tree` reports it: records cross as
 * JSON text, shaped in one place for both readers.
 */
declare module "flux:test/gui" {
  /**
   * One field of a query: a string matches exactly (case-sensitive), `true`
   * matches every node that has the field (for a pattern the caller checks
   * itself), absent is no constraint.
   */
  export type FieldQuery = string | true

  export interface NodeQuery {
    /** The element kind's name: "view", "text", ... */
    kind?: string
    /** The text a text or span node shows. */
    text?: FieldQuery
    /** The node's `label` prop. */
    label?: FieldQuery
  }

  /**
   * The nodes under `root` (the tree root when null, `root` included) that
   * the query matches, depth first, at most `limit`: a JSON array of node
   * records without children, each with `path`, the ids from the search
   * root down to it. A node whose text matches under an ancestor showing
   * the very same text is left out. Null when `root` is no current node.
   */
  export function find(root: number | null, query: NodeQuery, limit: number): string | null

  /**
   * The record of node `id` with `depth` levels of children (0: the node
   * alone), as JSON; null when `id` is no current node.
   */
  export function node(id: number, depth: number): string | null

  /**
   * The subtree of node `id` as an outline: one node per line indented by
   * depth, with its kind, label, text and painted box (`view [save] 20,50
   * 120x40`), and with `props` the off-default props as JSON after it. No
   * ids, so two runs print the same text. A span that is all of its
   * parent's text is folded into the parent's line, as `find` sees it.
   * Null when `id` is no current node.
   */
  export function outline(id: number, props: boolean): string | null

  /**
   * Whether the node is painted where a user could see it, as JSON. It is
   * when it is mounted and displayed, not exiting, its painted quad still
   * has area once every clipping ancestor and the window have cut it (a
   * rotated one along its own edges) and the eye's plane has cut off what
   * a perspective puts behind it, and the opacity multiplied up its
   * ancestor chain is above 0. Then the record is `{ "box": { x, y, width,
   * height }, "aim": { x, y }, "cut": boolean, "region": "box" | "design" |
   * "glyphs" | "stroke" }`: the bounds of the painted quad as those cuts
   * leave it, in window coordinates; the point the hit test reaches the
   * node at (unrounded), inside its pointer region as the same cuts leave
   * it; whether anything cut the quad at all (a cut can leave the bounds
   * as they were); and the region the aim is in: the box, a design-size
   * view's design rect, a text's or a span's first run of glyphs inside
   * its text's frame, or the band around a line's stroke it takes the
   * pointer in. For a text or a span whose glyphs are painted, but all
   * outside the frame its text is hit in, no pointer reaches it and the
   * record is `{ "box", "aim": null, "cut", "by": id }`, `by` that text.
   * Otherwise it is `{ "hidden": reason, "by"?: id }`:
   * `"unmounted"` (no such node, or off the mounted tree), `"not-displayed"`
   * (`by` is `display: none`: the node itself or the nearest ancestor), or,
   * the first cause met walking from the node up, `"exiting"` (it or an
   * ancestor is on its way out), `"transparent"` (`by` faded it out: the
   * node itself or an ancestor at opacity 0), `"empty"` (its own painted
   * box has no area), `"no-glyphs"` (a span none of whose glyphs is laid
   * out), `"behind-eye"` (what was left of it is behind the eye
   * of a perspective on its chain) or `"clipped"` (`by` cut the last of it
   * away, or left less than a pointer can be aimed into; the tree root is
   * the window). It says nothing of what is painted over it; `hit` answers
   * that.
   */
  export function visibility(id: number): string

  /**
   * The `pointerEvents` in force on node `id`, as the hit test resolves it:
   * its own, else the nearest ancestor's, else `"auto"`. Null when `id` is
   * no current node.
   */
  export function pointerEvents(id: number): "auto" | "none" | "all" | null

  /** The ids from the tree root down to `id`; null when `id` is no current node. */
  export function path(id: number): number[] | null

  /**
   * The ids of the nodes a pointer at the window point reaches, root first,
   * the node it lands on last; empty when nothing is hit.
   */
  export function hit(x: number, y: number): number[]

  /**
   * The GPU resource inventory as JSON, the record the control API's `/gpu`
   * answers with: textures, buffers, pipelines, programs, paint shaders
   * and each draw target's entries. `label` keeps the resources created
   * with exactly that label; `draw` is the draw entry id whose params are
   * reported in full (matrix-valued ones are elided elsewhere).
   */
  export function gpu(label: string | null, draw: number | null): string

  /**
   * The damage debug switch, the control API's `/force-full-renders`:
   * `true` renders every draw target and sub-target that has dirt in full,
   * `false` (the default) lets a culled draw list's write render only the
   * rectangles it changed, `null` reads it. Returns the switch as it now
   * stands. Applies from the next flush; every test engine starts with it
   * off.
   */
  export function forceFullRenders(active: boolean | null): boolean

  /**
   * The headless patch switch, for tests of window damage: `true` makes
   * each headless frame redraw only its damage over the window's last
   * frame and keep the rest, as a single-sample window patches its back
   * buffer (through the rig); `"layer"` does the same through the patch
   * layer, as a multisampled window does (the patch grown to whole size
   * steps, one over half the window drawn whole); `false` (the default)
   * redraws the whole window every frame; `null` reads it. A resize, a
   * full damage and a window shader still redraw the whole window.
   * Returns the switch as it now stands. Applies from the next frame;
   * every test engine starts with it off.
   */
  export function patchWindow(active: boolean | "layer" | null): boolean | "layer"
}
