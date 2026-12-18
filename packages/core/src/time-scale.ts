// The one refusal every package gives a `timeScale` that is no rate, in the
// words alloy's check_time_scale uses (and flux throws for the render tree
// and flux:spatial). The extensions check in JS before anything is stored
// or built: a 3d node outside a scene has no spatial node to refuse it yet,
// a destroyed handle or a disposed layer none any more, and an option must
// not leave half a scene behind. Undefined is null, the undeclared state.

export function checkTimeScale(scale: unknown, site: string): void {
  if (scale == null) return
  if (typeof scale === "number" && Number.isFinite(scale) && scale >= 0) return
  let shown =
    typeof scale === "string"
      ? `"${scale}"`
      : typeof scale === "number" || typeof scale === "boolean"
        ? String(scale)
        : Array.isArray(scale)
          ? "array"
          : typeof scale
  throw new TypeError(`${site}: timeScale must be a finite number >= 0, or null; got ${shown}`)
}
