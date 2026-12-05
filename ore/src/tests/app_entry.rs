/// A platform with no entry of its own runs the main function at once,
/// once, and hands back its exit code.
#[cfg(not(target_os = "ios"))]
#[test]
fn the_main_function_runs_once_and_its_code_comes_back() {
  use std::cell::Cell;
  use std::rc::Rc;

  const EXIT_CODE: i32 = 7;
  let calls = Rc::new(Cell::new(0));
  let counted = calls.clone();
  let code = crate::app_entry::run(move || {
    counted.set(counted.get() + 1);
    EXIT_CODE
  });
  assert_eq!(code, EXIT_CODE);
  assert_eq!(calls.get(), 1);
}
