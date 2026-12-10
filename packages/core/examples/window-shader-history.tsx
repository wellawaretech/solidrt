// `previous: true` on the window shader retains the last resolved frame as a
// second layer the program samples as uPrevious, rotated each frame - a
// one-frame history. Here it draws a motion echo behind the orbiting square;
// click to toggle the echo term off and compare with the plain frame.
// compileFragmentProgram supplies the vertex stage: vUV is top-left over the
// window, like uSource and uPrevious, so the body needs no flip.
import { render, onFrame, createSignal } from "@solidrt/core"
import { compileFragmentProgram, glsl } from "@solidrt/core/gpu"

let ECHO = glsl`
  uniform sampler2D uSource;
  uniform sampler2D uPrevious;
  uniform float uEcho;
  void main() {
    vec4 cur = texture(uSource, vUV);
    vec4 prev = texture(uPrevious, vUV);
    // Brightest of the current frame and the decayed previous one: motion
    // leaves a one-frame ghost trailing it.
    fragColor = max(cur, prev * uEcho);
  }
`

function App() {
  let echoProgram = compileFragmentProgram(ECHO, { label: "echo" })

  let [angle, setAngle] = createSignal(0)
  let [echo, setEcho] = createSignal(0.65)
  onFrame(tick => setAngle(tick / 350))

  return (
    <window
      shader={{ program: echoProgram, params: { uEcho: echo() }, previous: true }}
      onPointerDown={() => setEcho(e => (e > 0 ? 0 : 0.65))}
      alignItems="center"
      justifyContent="center"
    >
      <rect position="absolute" top={0} right={0} bottom={0} left={0} color="#101826" />
      <view width={70} height={70} x={Math.cos(angle()) * 150} y={Math.sin(angle()) * 150}>
        <rect width={70} height={70} radius={16} color="#7ad0ff" />
      </view>
      <text position="absolute" bottom={24} fontSize={14} color="#99aabb">
        Click to toggle the uPrevious echo
      </text>
    </window>
  )
}

render(() => <App />)
