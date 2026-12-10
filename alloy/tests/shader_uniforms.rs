//! Typed shader uniforms, asserted on the real GL path: params dispatch by
//! the reflected uniform type (float and int scalars, vec2/vec3/vec4, mat4 in
//! column-major order), an array uniform written as one flat param under its
//! bare name, and a later partial params update merges into the current
//! record instead of replacing it - uniforms not named keep their values
//! across the re-render.
//!
//! The target splits into five vertical bands, each pinning one group of
//! uniforms to a readback color; the array band splits horizontally to
//! sample both elements.
//!
//! Run: cargo test -p alloy --test shader_uniforms

use alloy::renderer::ISize;
use alloy::ParamValue;

const W: u32 = 64;
const H: u32 = 64;

const FRAGMENT_SRC: &str = r"
uniform vec3 uTint;
uniform vec2 uV2;
uniform float uScalar;
uniform mat4 uM4;
uniform vec4 uV4;
uniform int uFlag;
uniform vec3 uPalette[2];
void main() {
  vec3 c;
  if (vUV.x < 0.2) c = uTint;
  else if (vUV.x < 0.4) c = vec3(uV2, uScalar);
  else if (vUV.x < 0.6) c = (uM4 * uV4).rgb;
  else if (vUV.x < 0.8) c = vec3(float(uFlag) * 0.5);
  else c = vUV.y < 0.5 ? uPalette[0] : uPalette[1];
  fragColor = vec4(c, 1.0);
}
";

// Rotates components down (result.x = v.y, result.y = v.z, result.z = v.x),
// column-major as GL stores it; a transposed upload would land the channels
// in the wrong slots, so this pins the layout, not just the multiply.
const ROTATE: [f32; 16] = [
  0.0, 0.0, 1.0, 0.0, // column 0
  1.0, 0.0, 0.0, 0.0, // column 1
  0.0, 1.0, 0.0, 0.0, // column 2
  0.0, 0.0, 0.0, 1.0, // column 3
];

fn params() -> Vec<(String, ParamValue)> {
  vec![
    ("uTint".to_string(), ParamValue::Array(vec![0.2, 0.4, 0.8])),
    ("uV2".to_string(), ParamValue::Array(vec![0.4, 0.6])),
    ("uScalar".to_string(), ParamValue::Scalar(0.8)),
    ("uM4".to_string(), ParamValue::Array(ROTATE.to_vec())),
    ("uV4".to_string(), ParamValue::Array(vec![0.2, 0.4, 0.6, 1.0])),
    ("uFlag".to_string(), ParamValue::Scalar(1.0)),
    // vec3[2] as one flat 6-component write under the bare name.
    ("uPalette".to_string(), ParamValue::Array(vec![1.0, 0.5, 0.0, 0.0, 0.5, 1.0])),
  ]
}

fn expect_color(pixels: &[u8], x: u32, y: u32, expected: (u8, u8, u8, u8), what: &str) {
  let i = ((y * W + x) * 4) as usize;
  let (r, g, b, a) = (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]);
  let close = |actual: u8, exp: u8| (actual as i32 - exp as i32).abs() <= 2;
  assert!(
    close(r, expected.0) && close(g, expected.1) && close(b, expected.2) && close(a, expected.3),
    "{what} at ({x},{y}): got ({r},{g},{b},{a}), expected {expected:?}"
  );
  println!("ok: {what} at ({x},{y}) = ({r},{g},{b},{a})");
}

// Band sample columns (vUV.x = 0.10, 0.30, 0.51, 0.70, 0.90), center row;
// the array band samples both halves (vUV.y = 0.26 and 0.76).
const X_TINT: u32 = 6;
const X_VEC: u32 = 19;
const X_MAT: u32 = 32;
const X_FLAG: u32 = 44;
const X_ARR: u32 = 57;
const Y: u32 = 32;
const Y_ARR0: u32 = 16;
const Y_ARR1: u32 = 48;

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "typed uniforms probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let id = ctx
      .create_shader_texture(W, H, FRAGMENT_SRC, true, &params(), &[], alloy::SamplerState::default(), None)
      .expect("create shader texture");

    let (_, _, pixels) = ctx.read_texture_by_id(id).expect("readback");
    expect_color(&pixels, X_TINT, Y, (51, 102, 204, 255), "vec3 uniform (uTint)");
    expect_color(&pixels, X_VEC, Y, (102, 153, 204, 255), "vec2 + float scalar (uV2, uScalar)");
    expect_color(&pixels, X_MAT, Y, (102, 153, 51, 255), "mat4 * vec4, column-major (uM4, uV4)");
    expect_color(&pixels, X_FLAG, Y, (128, 128, 128, 255), "int scalar (uFlag)");
    expect_color(&pixels, X_ARR, Y_ARR0, (255, 128, 0, 255), "array element 0 (uPalette[0])");
    expect_color(&pixels, X_ARR, Y_ARR1, (0, 128, 255, 255), "array element 1 (uPalette[1])");

    // The array's call-site contract: the bare name with a wrong flat length
    // errors with the array spelling, and the reflected `[0]` suffix is not
    // a settable name (reflection strips it).
    let err = ctx
      .set_target_params(id, &[("uPalette".to_string(), ParamValue::Array(vec![1.0, 0.5, 0.0]))])
      .expect_err("one element for vec3[2] must error");
    assert!(err.contains("vec3[2]") && err.contains("expects 6"), "unexpected error: {err}");
    println!("ok: wrong flat length errors with the array spelling ({err})");
    let err = ctx
      .set_target_params(id, &[("uPalette[0]".to_string(), ParamValue::Array(vec![1.0, 0.5, 0.0]))])
      .expect_err("the [0] suffix must not be a settable name");
    assert!(err.contains("no active uniform named 'uPalette[0]'"), "unexpected error: {err}");
    println!("ok: suffixed name is unknown, the bare name is the contract");

    // A partial update names only uTint: the re-render must pick up the new
    // tint while every other band keeps its value (params merge by name; the
    // update is not the full record).
    ctx.set_target_params(id, &[("uTint".to_string(), ParamValue::Array(vec![0.8, 0.2, 0.4]))]).expect("update uTint");
    let (_, _, pixels) = ctx.read_texture_by_id(id).expect("readback after update");
    expect_color(&pixels, X_TINT, Y, (204, 51, 102, 255), "partial update reaches uTint");
    expect_color(&pixels, X_VEC, Y, (102, 153, 204, 255), "uV2/uScalar survive the partial update");
    expect_color(&pixels, X_MAT, Y, (102, 153, 51, 255), "uM4/uV4 survive the partial update");
    expect_color(&pixels, X_FLAG, Y, (128, 128, 128, 255), "uFlag survives the partial update");
    expect_color(&pixels, X_ARR, Y_ARR0, (255, 128, 0, 255), "uPalette survives the partial update");

    // The array is one value in the merge like any other: a full rewrite
    // (entries swapped) lands both elements in one write.
    ctx
      .set_target_params(id, &[("uPalette".to_string(), ParamValue::Array(vec![0.0, 0.5, 1.0, 1.0, 0.5, 0.0]))])
      .expect("update uPalette");
    let (_, _, pixels) = ctx.read_texture_by_id(id).expect("readback after array update");
    expect_color(&pixels, X_ARR, Y_ARR0, (0, 128, 255, 255), "array update reaches uPalette[0]");
    expect_color(&pixels, X_ARR, Y_ARR1, (255, 128, 0, 255), "array update reaches uPalette[1]");
    expect_color(&pixels, X_TINT, Y, (204, 51, 102, 255), "uTint survives the array update");

    image::save_buffer("/tmp/shader_uniforms.png", &pixels, W, H, image::ColorType::Rgba8).expect("save png");
    println!("saved /tmp/shader_uniforms.png; typed uniform dispatch, array uniforms, and params merge verified");
  });
}
