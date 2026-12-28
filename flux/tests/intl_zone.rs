// Intl and Date agree on the local zone, by construction: the default
// zone's offsets are the C library's, as the engine's Date reads them. The
// flux binary runs in a child process per `TZ` form (the C library reads
// `TZ` once), and a script compares `getHours` and `getTimezoneOffset`
// with the default zone's `DateTimeFormat` parts at instants on both sides
// of each zone's change and past the tz database's years, then checks that
// `resolvedOptions().timeZone` goes back in as a `timeZone` with the same
// offsets. On Windows the engine's Date takes the offset of the present
// moment for every date (okf/upstream/
// quickjs-ng-windows-date-offset-ignores-the-date.md), and so does the
// default zone: there one test checks the present moment in the system
// zone.
#![cfg(feature = "intl")]

use std::io::Write;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// The script: for each instant, whether the hour and the offset agree;
/// then the zone's name; then whether that name as a `timeZone` gives the
/// same offsets.
const AGREEMENT: &str = r#"
  let parts = (format, at) => format.formatToParts(at)
  let field = (list, type) => list.find((p) => p.type === type).value
  function offsetMinutes(text) {
    let match = /GMT(?:([+-])(\d\d):(\d\d))?/.exec(text)
    if (!match[1]) return 0
    let minutes = Number(match[2]) * 60 + Number(match[3])
    return match[1] === "-" ? -minutes : minutes
  }
  let options = { hour: "numeric", hourCycle: "h23", timeZoneName: "longOffset" }
  let local = new Intl.DateTimeFormat("en-US", options)
  for (let at of globalThis.INSTANTS) {
    let date = new Date(at)
    let list = parts(local, date)
    let hour = Number(field(list, "hour"))
    let offset = offsetMinutes(field(list, "timeZoneName"))
    let agree = hour === date.getHours() && offset === -date.getTimezoneOffset()
    console.log(agree ? "agree" : `differ at ${date.toISOString()}: ${hour} ${offset} ${date.getHours()} ${date.getTimezoneOffset()}`)
  }
  let name = local.resolvedOptions().timeZone
  console.log(name)
  // The name goes back in: a named zone with the same formats, an offset
  // identifier as that fixed offset (ECMA-402), whatever the local rules.
  let back = new Intl.DateTimeFormat("en-US", { ...options, timeZone: name })
  let same = globalThis.INSTANTS.every((at) => local.format(at) === back.format(at))
  let offset = /^[+-]\d\d:\d\d$/.test(name)
  let fixed = offset && globalThis.INSTANTS.every((at) => field(parts(back, at), "timeZoneName") === `GMT${name}`)
  console.log(same ? "roundtrip" : fixed ? "fixed" : "roundtrip differs")
"#;

/// 2026-01-15 and 2026-07-15 at 12:00 UTC: both sides of the change in
/// either hemisphere; and 12000-07-01 and 12000-01-15 at 12:00 UTC, past
/// the tz database's years.
const INSTANTS: [i64; 4] = [1_768_478_400_000, 1_784_116_800_000, 316_531_972_800_000, 316_517_457_600_000];

/// What a run prints when both agree everywhere and the name round-trips
/// with the same formats, with the name in the middle.
fn agreed(name: &str) -> Vec<String> {
  let mut lines: Vec<String> = INSTANTS.iter().map(|_| "agree".to_string()).collect();
  lines.push(name.to_string());
  lines.push("roundtrip".to_string());
  lines
}

/// The flux binary on the agreement script with `env` set (`TZ` removed
/// when `tz` is `None`), at `INSTANTS`.
fn run(tz: Option<&str>, env: &[(&str, &str)]) -> Vec<String> {
  run_at(tz, env, &INSTANTS)
}

/// `run` at `instants`.
fn run_at(tz: Option<&str>, env: &[(&str, &str)], instants: &[i64]) -> Vec<String> {
  let list: Vec<String> = instants.iter().map(i64::to_string).collect();
  run_source(tz, env, &format!("globalThis.INSTANTS = [{}]\n{AGREEMENT}", list.join(",")))
}

/// The flux binary on `source` with `TZ` and `env` set, its output lines.
fn run_source(tz: Option<&str>, env: &[(&str, &str)], source: &str) -> Vec<String> {
  let mut command = Command::new(env!("CARGO_BIN_EXE_flux"));
  command.arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
  match tz {
    Some(tz) => command.env("TZ", tz),
    None => command.env_remove("TZ"),
  };
  for (key, value) in env {
    command.env(key, value);
  }
  let mut child = command.spawn().expect("start the flux binary");
  child.stdin.take().expect("stdin is piped").write_all(source.as_bytes()).expect("write the script");
  let out = child.wait_with_output().expect("wait for the flux binary");
  assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
  String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
}

/// A directory removed on drop.
struct TempDir(std::path::PathBuf);

impl TempDir {
  fn new(tag: &str) -> TempDir {
    let path = std::env::temp_dir().join(format!("flux-intl-zone-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&path).expect("a temp dir");
    TempDir(path)
  }
}

impl Drop for TempDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

#[cfg(unix)]
#[test]
fn date_and_intl_agree_in_each_named_zone() {
  for zone in ["America/New_York", "Europe/Amsterdam", "Australia/Lord_Howe", "UTC"] {
    assert_eq!(run(Some(zone), &[]), agreed(zone), "TZ={zone}");
  }
}

#[cfg(unix)]
#[test]
fn date_and_intl_agree_for_every_tz_form() {
  // Each form libc reads its own way: rule strings with and without rule
  // dates, the posix/ and right/ trees, `./` and `..` in a path, the
  // database's own files that are no zone. The name is checked to go back
  // in: a name with the same formats, an offset name as a fixed offset.
  let forms = [
    "CET-1CEST,M3.5.0,M10.5.0/3",
    "CET-1CEST",
    "NZST-12NZDT",
    "EST5EDT4",
    // Hour 24 of an offset (POSIX allows it, glibc reads it): an offset
    // name past +23:59 that only the default zone has.
    "AAA-24:59:59",
    "XXX-24",
    ":/usr/share/zoneinfo/posix/Europe/Amsterdam",
    ":/usr/share/zoneinfo/right/Asia/Tokyo",
    "./Europe/Amsterdam",
    ":/usr/share/zoneinfo/../zoneinfo/Asia/Tokyo",
    "posixrules",
    "Factory",
    "Not/AZone",
  ];
  for tz in forms {
    let lines = run(Some(tz), &[]);
    assert_eq!(lines[..INSTANTS.len()], vec!["agree"; INSTANTS.len()], "TZ={tz}: {lines:?}");
    let back = lines.last().map(String::as_str);
    assert!(back == Some("roundtrip") || back == Some("fixed"), "TZ={tz}: {lines:?}");
  }
  // A rule string with daylight saving time is named by its offset now,
  // which goes back in as that fixed offset.
  assert_eq!(run(Some("CET-1CEST"), &[]).last().map(String::as_str), Some("fixed"));
  // A path into posix/ names the zone itself, where the database has that
  // tree (macOS has no posix/ or right/ tree: libc then uses UTC, and so
  // does the name, as the loop above checks).
  if std::path::Path::new(POSIX_TREE).is_dir() {
    assert_eq!(run(Some(":/usr/share/zoneinfo/posix/Europe/Amsterdam"), &[]), agreed("Europe/Amsterdam"));
  } else {
    eprintln!("no {POSIX_TREE}: the posix/ path names UTC here, as libc reads it");
  }
}

/// The tree of the database's zones without leap seconds, beside the zones.
#[cfg(unix)]
const POSIX_TREE: &str = "/usr/share/zoneinfo/posix";

/// July 1 at 12:00 UTC in 1950, 1969, 2569, 2570 and 12000: where libcs
/// apply a bare rule string's daylight saving time differently (macOS's
/// only from 1970 through 2569, glibc's in every year).
#[cfg(unix)]
const RULE_EDGES: [i64; 5] =
  [-615_470_400_000, -15_854_400_000, 18_918_360_000_000, 18_949_896_000_000, 316_531_972_800_000];

#[cfg(unix)]
#[test]
fn a_rule_string_is_followed_by_date_and_intl_alike_in_every_year() {
  // The offsets are libc's for both, whichever years that libc applies
  // the rule's daylight saving time in.
  let lines = run_at(Some("CET-1CEST,M3.5.0,M10.5.0/3"), &[], &RULE_EDGES);
  assert_eq!(lines[..RULE_EDGES.len()], vec!["agree"; RULE_EDGES.len()], "{lines:?}");
  assert_eq!(lines.last().map(String::as_str), Some("fixed"), "{lines:?}");
}

/// 1883-01-01T16:57:30Z in Amsterdam, Amsterdam Mean Time: an explicit
/// zone keeps its own rules, seconds included, where the default zone
/// takes the C library's offset in whole minutes (truncating the seconds),
/// as `Date` does. The absolute values depend on the system's tz database
/// version (the AMT offset varies), so the test checks the relationship:
/// the explicit zone differs from the default, and Date agrees with the
/// default zone.
#[cfg(unix)]
#[test]
fn an_explicit_zone_has_its_own_rules_where_the_default_zone_has_libcs() {
  let source = r#"
    let at = Date.UTC(1883, 0, 1, 16, 57, 30)
    let options = { hour: "numeric", minute: "numeric", second: "numeric", hourCycle: "h23" }
    let date = new Date(at)
    console.log(new Intl.DateTimeFormat("en-US", { ...options, timeZone: "Europe/Amsterdam" }).format(at))
    console.log(new Intl.DateTimeFormat("en-US", options).format(at))
    console.log([date.getHours(), date.getMinutes(), date.getSeconds()].join(":"))
  "#;
  let lines = run_source(Some("Europe/Amsterdam"), &[], source);
  assert_eq!(lines.len(), 3, "{lines:?}");
  // The explicit zone differs from the default zone (it has sub-minute
  // seconds that libc's whole-minute offset does not).
  assert_ne!(lines[0], lines[1], "explicit == default: {lines:?}");
  // Date and the default zone agree (both take libc's offset).
  assert_eq!(lines[1], lines[2], "default Intl != Date: {lines:?}");
  // The default zone's seconds are :30 (the input's :30 plus libc's
  // whole-minute offset), proving libc truncated the offset's seconds.
  assert!(lines[1].ends_with(":30"), "default not at :30: {lines:?}");
}

/// Half a second and a second and a half before New York's change of
/// 1969-04-27 07:00 UTC, and half a second before the one of 2026-03-08:
/// QuickJS-ng truncates the instant's second toward zero, so before 1970
/// the half second takes the offset after the change; Intl's default zone
/// does the same.
#[cfg(unix)]
const SUB_SECOND_EDGES: [i64; 3] = [-21_488_400_500, -21_488_401_500, 1_772_953_199_500];

#[cfg(unix)]
#[test]
fn date_and_intl_agree_in_the_second_before_a_change() {
  let lines = run_at(Some("America/New_York"), &[], &SUB_SECOND_EDGES);
  assert_eq!(lines[..SUB_SECOND_EDGES.len()], vec!["agree"; SUB_SECOND_EDGES.len()], "{lines:?}");
}

#[cfg(unix)]
#[test]
fn a_zone_icu4x_does_not_know_in_a_tzdir_of_its_own_is_named_by_its_offset() {
  let Ok(bytes) = std::fs::read("/usr/share/zoneinfo/Asia/Tokyo") else {
    panic!("no zoneinfo directory to copy a zone file from");
  };
  let dir = TempDir::new("tzdir");
  std::fs::create_dir_all(dir.0.join("Mars")).expect("a zone directory");
  std::fs::write(dir.0.join("Mars/Base"), bytes).expect("the zone file");
  // A path to the file: every libc reads it, and ICU4X knows no such name.
  let path = dir.0.join("Mars/Base").display().to_string();
  assert_eq!(run(Some(&path), &[]), agreed("+09:00"));
  // The name in a TZDIR of its own: glibc reads TZDIR, macOS's libc
  // ignores it and uses UTC. Date shows which, and the name follows libc.
  let tzdir = dir.0.display().to_string();
  let offset = run_source(Some("Mars/Base"), &[("TZDIR", &tzdir)], "console.log(new Date(0).getTimezoneOffset())");
  let expected = if offset == ["-540"] { "+09:00" } else { "UTC" };
  assert_eq!(run(Some("Mars/Base"), &[("TZDIR", &tzdir)]), agreed(expected), "Date's offset {offset:?}");
}

/// The script of the change tests: the zone before, then the zone after
/// the test says it changed something (a marker file), each line the
/// state and whether Date and Intl agree.
#[cfg(unix)]
const CHANGE_SCRIPT: &str = r#"
  import { file } from "flux:fs"
  function show(tag) {
    let d = new Date(Date.UTC(2026, 0, 2, 12))
    let hour = Number(new Intl.DateTimeFormat("en-US", { hour: "numeric", hourCycle: "h23" }).format(d))
    let zone = new Intl.DateTimeFormat().resolvedOptions().timeZone
    console.log(tag, d.getHours() === hour ? "agree" : `differ ${d.getHours()} ${hour}`, zone)
  }
  show("before")
  await file(globalThis.READY).write("ready")
  // How often the marker is looked for. One look at a time: an interval
  // starts the next look while a slow one runs, and both see the marker.
  const POLL_MS = 20
  while (!(await file(globalThis.CHANGED).exists())) {
    await new Promise((resolve) => setTimeout(resolve, POLL_MS))
  }
  show("after")
"#;

#[cfg(unix)]
#[test]
fn a_copied_zone_file_replaced_while_running_keeps_date_and_intl_together() {
  let (Ok(tokyo), Ok(amsterdam)) =
    (std::fs::read("/usr/share/zoneinfo/Asia/Tokyo"), std::fs::read("/usr/share/zoneinfo/Europe/Amsterdam"))
  else {
    panic!("no zoneinfo directory to copy zone files from");
  };
  let dir = TempDir::new("replaced");
  let zone = dir.0.join("local-zone");
  std::fs::write(&zone, tokyo).expect("the zone copy");
  let (ready, changed) = (dir.0.join("ready"), dir.0.join("changed"));
  let source = format!("globalThis.READY = {ready:?}\nglobalThis.CHANGED = {changed:?}\n{CHANGE_SCRIPT}");
  let script = dir.0.join("change.js");
  std::fs::write(&script, source).expect("the script");
  let mut child = Reaped::new(
    Command::new(env!("CARGO_BIN_EXE_flux"))
      .arg(&script)
      .env("TZ", format!(":{}", zone.display()))
      .stdout(Stdio::piped())
      .spawn()
      .expect("start the flux binary"),
    false,
  );
  wait_for(&ready);
  std::fs::write(&zone, amsterdam).expect("replace the zone file");
  std::fs::write(&changed, "changed").expect("the marker");
  let (_, text) = child.finish();
  // The words before the zone name: the name of a copied file is its
  // offset, as the platform's C library reads the file.
  let agreement: Vec<String> = text.lines().map(|line| line.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect();
  assert_eq!(agreement, ["before agree", "after agree"]);
}

/// How long a test's child may run, from its start to its exit.
#[cfg(unix)]
const CHILD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// A child process, killed and reaped when dropped (its process group
/// too, for a shell that starts others), so a test that fails while it
/// runs leaves nothing running.
#[cfg(unix)]
struct Reaped {
  child: std::process::Child,
  group: bool,
}

#[cfg(unix)]
impl Reaped {
  fn new(child: std::process::Child, group: bool) -> Reaped {
    Reaped { child, group }
  }

  /// Wait for the exit, bounded; the exit's success and the stdout.
  fn finish(&mut self) -> (bool, String) {
    /// How often the exit is looked for.
    const POLL: std::time::Duration = std::time::Duration::from_millis(10);
    let start = std::time::Instant::now();
    let status = loop {
      if let Some(status) = self.child.try_wait().expect("the child's state") {
        break status;
      }
      assert!(start.elapsed() < CHILD_TIMEOUT, "the child did not exit in {CHILD_TIMEOUT:?}");
      std::thread::sleep(POLL);
    };
    let mut text = String::new();
    if let Some(mut stdout) = self.child.stdout.take() {
      std::io::Read::read_to_string(&mut stdout, &mut text).expect("the child's output");
    }
    (status.success(), text)
  }
}

#[cfg(unix)]
impl Drop for Reaped {
  fn drop(&mut self) {
    if self.group {
      let group = format!("-{}", self.child.id());
      let _ = Command::new("kill").args(["-KILL", "--", &group]).status();
    }
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

/// Block until `path` exists: the script's signal, bounded.
#[cfg(unix)]
fn wait_for(path: &std::path::Path) {
  /// How long a script may take to start and signal.
  const SIGNAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
  /// How often the marker is looked for.
  const POLL: std::time::Duration = std::time::Duration::from_millis(10);
  let start = std::time::Instant::now();
  while !path.exists() {
    assert!(start.elapsed() < SIGNAL_TIMEOUT, "no signal at {}", path.display());
    std::thread::sleep(POLL);
  }
}

/// Whether unprivileged user and mount namespaces are there; under `CI`
/// their absence fails the test instead of skipping it.
#[cfg(target_os = "linux")]
fn namespaces() -> bool {
  let there = Command::new("unshare").args(["-Urm", "true"]).status().is_ok_and(|status| status.success());
  if !there {
    assert!(std::env::var_os("CI").is_none(), "CI has no unprivileged user namespace (unshare -Urm)");
    eprintln!("skipped: no unprivileged user namespace here (unshare -Urm)");
  }
  there
}

/// Run `shell` in a user and mount namespace of its own, with `etc`
/// mounted over /etc and TZ removed; its stdout lines.
#[cfg(target_os = "linux")]
fn in_namespace(etc: &std::path::Path, shell: &str) -> Vec<String> {
  let script = format!("mount --bind {} /etc && {shell}", etc.display());
  // A process group of its own: the shell starts flux in the background,
  // and a failed test kills both.
  let child = Command::new("unshare")
    .args(["-Urm", "sh", "-c", &script])
    .env_remove("TZ")
    .stdout(Stdio::piped())
    .process_group(0)
    .spawn()
    .expect("run the namespace");
  let (success, text) = Reaped::new(child, true).finish();
  assert!(success, "the namespace's shell failed: {text}");
  text.lines().map(str::to_string).collect()
}

/// A system zone change while the process runs: /etc/localtime moves from
/// Amsterdam to Tokyo between the script's two reads. glibc's localtime_r
/// does not follow, and the default zone reads localtime_r and keeps the
/// name it read first: before and after, both agree, on Amsterdam.
#[cfg(target_os = "linux")]
#[test]
fn date_and_intl_agree_across_a_system_zone_change() {
  if !namespaces() {
    return;
  }
  let dir = TempDir::new("change");
  let etc = dir.0.join("etc");
  std::fs::create_dir_all(&etc).expect("a temp etc");
  std::os::unix::fs::symlink("/usr/share/zoneinfo/Europe/Amsterdam", etc.join("localtime")).expect("the link");
  let (ready, changed) = (dir.0.join("ready"), dir.0.join("changed"));
  let script = dir.0.join("change.js");
  std::fs::write(&script, format!("globalThis.READY = {ready:?}\nglobalThis.CHANGED = {changed:?}\n{CHANGE_SCRIPT}"))
    .expect("the script");
  let shell = format!(
    "{{ {flux} {script} & while [ ! -e {ready} ]; do sleep 0.01; done; ln -sfn /usr/share/zoneinfo/Asia/Tokyo /etc/localtime; touch {changed}; wait; }}",
    flux = env!("CARGO_BIN_EXE_flux"),
    script = script.display(),
    ready = ready.display(),
    changed = changed.display(),
  );
  assert_eq!(in_namespace(&etc, &shell), ["before agree Europe/Amsterdam", "after agree Europe/Amsterdam"]);
}

/// /etc/timezone names a zone and there is no /etc/localtime: libc uses
/// UTC, and so do Date and Intl, under a name that goes back in.
#[cfg(target_os = "linux")]
#[test]
fn an_etc_timezone_without_etc_localtime_agrees_with_libc() {
  if !namespaces() {
    return;
  }
  let dir = TempDir::new("timezone");
  let etc = dir.0.join("etc");
  std::fs::create_dir_all(&etc).expect("a temp etc");
  std::fs::write(etc.join("timezone"), "Asia/Tokyo\n").expect("the name");
  let list: Vec<String> = INSTANTS.iter().map(i64::to_string).collect();
  let script = dir.0.join("agree.js");
  std::fs::write(&script, format!("globalThis.INSTANTS = [{}]\n{AGREEMENT}", list.join(","))).expect("the script");
  let lines = in_namespace(&etc, &format!("{} {}", env!("CARGO_BIN_EXE_flux"), script.display()));
  assert_eq!(lines, agreed("UTC"));
}

#[test]
fn date_and_intl_agree_now_in_the_system_zone() {
  let now =
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("the clock is after 1970").as_millis();
  let now = i64::try_from(now).expect("milliseconds fit an i64");
  let list = [now];
  let source = format!("globalThis.INSTANTS = [{}]\n{AGREEMENT}", list[0]);
  let mut child = Command::new(env!("CARGO_BIN_EXE_flux"))
    .arg("-")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .expect("start the flux binary");
  child.stdin.take().expect("stdin is piped").write_all(source.as_bytes()).expect("write the script");
  let out = child.wait_with_output().expect("wait for the flux binary");
  let text = String::from_utf8_lossy(&out.stdout);
  let lines: Vec<&str> = text.lines().collect();
  assert_eq!((lines[0], lines[lines.len() - 1]), ("agree", "roundtrip"), "{lines:?}");
}

/// No tz database on the host: an empty tmpfs over /usr/share/zoneinfo
/// (the only one of jiff's directories here) and no /etc/localtime. libc
/// uses UTC, the default zone is `UTC`, UTC and its aliases resolve
/// without a database, and every other name from the bundled one, with
/// its offsets on both sides of a change, each round-tripping.
#[cfg(target_os = "linux")]
#[test]
fn every_zone_resolves_without_a_system_tz_database() {
  if !namespaces() {
    return;
  }
  let dir = TempDir::new("nodb");
  let etc = dir.0.join("etc");
  std::fs::create_dir_all(&etc).expect("a temp etc");
  let script = dir.0.join("nodb.js");
  let source = r#"
    let options = { hour: "numeric", minute: "numeric", hourCycle: "h23", timeZoneName: "short" }
    let local = new Intl.DateTimeFormat("en-US", options)
    let name = local.resolvedOptions().timeZone
    let back = new Intl.DateTimeFormat("en-US", { ...options, timeZone: name })
    console.log(name, local.format(0) === back.format(0) ? "roundtrip" : "roundtrip differs")
    for (let zone of ["UTC", "Etc/UTC", "etc/gmt", "Zulu"]) {
      let format = new Intl.DateTimeFormat("en-US", { ...options, timeZone: zone })
      console.log(format.resolvedOptions().timeZone, format.format(0))
    }
    let offsets = { hour: "numeric", hourCycle: "h23", timeZoneName: "longOffset" }
    let winter = Date.UTC(2026, 0, 15, 12)
    let summer = Date.UTC(2026, 6, 15, 12)
    for (let zone of ["America/New_York", "asia/kolkata", "Australia/Lord_Howe"]) {
      let format = new Intl.DateTimeFormat("en-US", { ...offsets, timeZone: zone })
      let id = format.resolvedOptions().timeZone
      let back = new Intl.DateTimeFormat("en-US", { ...offsets, timeZone: id })
      let same = [winter, summer].every((at) => format.format(at) === back.format(at))
      console.log(id, format.format(winter), format.format(summer), same ? "roundtrip" : "roundtrip differs")
    }
  "#;
  std::fs::write(&script, source).expect("the script");
  let shell = format!(
    "mount -t tmpfs none /usr/share/zoneinfo && {flux} {script}",
    flux = env!("CARGO_BIN_EXE_flux"),
    script = script.display(),
  );
  assert_eq!(
    in_namespace(&etc, &shell),
    [
      "UTC roundtrip",
      "UTC 00:00 UTC",
      "Etc/UTC 00:00 UTC",
      "Etc/GMT 00:00 GMT",
      "Zulu 00:00 UTC",
      "America/New_York 07 GMT-05:00 08 GMT-04:00 roundtrip",
      "Asia/Kolkata 17 GMT+05:30 17 GMT+05:30 roundtrip",
      "Australia/Lord_Howe 23 GMT+11:00 22 GMT+10:30 roundtrip",
    ]
  );
}
