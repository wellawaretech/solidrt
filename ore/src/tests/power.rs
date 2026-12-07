use crate::power::info;

/// The charge SDL reports is a percentage.
const MAX_PERCENT: u8 = 100;

#[test]
fn info_answers_without_sdl_init() {
  let power = info();
  if let Some(percent) = power.percent {
    assert!(percent <= MAX_PERCENT, "percent {percent} above {MAX_PERCENT}");
  }
}

#[test]
fn android_state_codes_map() {
  use crate::power::{android_state, PowerState};
  // SolidRTContext.powerInfo's POWER_* codes, in order.
  let expected =
    [PowerState::Unknown, PowerState::OnBattery, PowerState::Charging, PowerState::Charged, PowerState::NoBattery];
  for (code, state) in expected.iter().enumerate() {
    assert_eq!(android_state(code as i32), *state);
  }
  assert_eq!(android_state(-1), PowerState::Unknown);
}
