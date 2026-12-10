// The window shader: the finished frame renders into a runtime-owned layer
// texture and a program draws over it into the window, as the last step
// before present. compileFragmentProgram links the fragment body with the
// runtime's covering-triangle vertex stage, so there is no vertex stage to
// write: the program samples the frame as uSource, vUV is top-left over the
// window (the runtime's vertex stage orients it), iResolution is the window
// in physical pixels, and the pass draws attributeless at vertexCount
// (default 3, the covering triangle).
//
// Click anywhere to toggle the warp amount between 0 and 1: at 0 the program
// is an identity pass, which must be indistinguishable from no shader at all
// (the orientation/half-pixel regression check from the plan).
import { render, onFrame, createSignal } from "@solidrt/core"
import { compileFragmentProgram, glsl } from "@solidrt/core/gpu"

// The header (the default) declares #version, precision, vUV, iResolution
// and fragColor; uSource and the app's own uniforms - the time included -
// are declared here.
let WARP = glsl`
  uniform sampler2D uSource;
  uniform float uAmount;
  uniform float uTime;
  void main() {
    vec2 uv = vUV;
    uv.x += sin(uv.y * 24.0 + uTime * 3.0) * 0.012 * uAmount;
    uv.y += sin(uv.x * 18.0 - uTime * 2.0) * 0.012 * uAmount;
    fragColor = texture(uSource, uv);
  }
`

function App() {
  let warp = compileFragmentProgram(WARP, { label: "warp" })

  let [time, setTime] = createSignal(0)
  let [amount, setAmount] = createSignal(1)
  onFrame(tick => setTime(tick / 1000))

  return (
    <window
      shader={{ program: warp, params: { uTime: time(), uAmount: amount() } }}
      onPointerDown={() => setAmount(a => (a > 0 ? 0 : 1))}
      flexDirection="column"
      gap={12}
      alignItems="center"
      justifyContent="center"
    >
      <text fontSize={28} color="#222">Window shader</text>
      <view flexDirection="row" gap={12}>
        <rect width={90} height={90} radius={12} color="#0077ff" />
        <rect width={90} height={90} radius={12} color="#ff6a00" />
        <rect width={90} height={90} radius={12} color="#00c46a" />
      </view>
      <text fontSize={14} color="#666">Click to toggle warp (identity at 0)</text>
    </window>
  )
}

render(() => <App />)
