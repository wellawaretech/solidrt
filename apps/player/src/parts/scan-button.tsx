// The QR-scan affordance: a QR glyph, no label, sitting in a heading row's
// right corner (the home header and the connect panel share it). Pressing it
// leaves for the full-bleed camera scan screen; callers gate it on a camera
// being present.
import { Pressable, Icon, theme, type PressState } from "@solidrt/components"
import { TAP_TARGET, focusRing } from "./types"

// Lucide qr-code, stroked with currentColor so Icon recolors it.
const QR_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect width="5" height="5" x="3" y="3" rx="1"/><rect width="5" height="5" x="16" y="3" rx="1"/><rect width="5" height="5" x="3" y="16" rx="1"/><path d="M21 16h-3a2 2 0 0 0-2 2v3"/><path d="M21 21v.01"/><path d="M12 7v3a2 2 0 0 1-2 2H7"/><path d="M3 12h.01"/><path d="M12 3h.01"/><path d="M12 16v.01"/><path d="M16 12h1"/><path d="M21 12v.01"/><path d="M12 21v-1"/></svg>`

export function ScanButton(props: { onPress: () => void }) {
  return (
    <Pressable
      focusable
      onPress={props.onPress}
      layout={{
        width: TAP_TARGET,
        height: TAP_TARGET,
        alignItems: "center",
        justifyContent: "center",
      }}
      style={(s: PressState) => ({
        backgroundColor: s.hovered ? theme.color.overlayHover : "transparent",
        borderRadius: theme.radius.md,
        ...focusRing(s.focusVisible),
      })}
    >
      <Icon src={QR_SVG} size={22} />
    </Pressable>
  )
}
