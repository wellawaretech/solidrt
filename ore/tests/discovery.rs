//! Service discovery against the service of the OS, on the network this
//! machine is on (Linux: Avahi, Windows: its DNS Client, macOS:
//! mDNSResponder). It fails where that service does not run: a skipped test
//! would hide a broken arm. Each test has a service type of its own, so runs
//! side by side do not meet.
#![cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]

use std::future::Future;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ore::availability::{self, Availability, Facility};
use ore::discovery::{
  Advertisement, Browser, DiscoveryError, Event, Events, Offer, Service, Session, DEFAULT_MAX_SERVICES,
};

/// How long the OS may take for one step: past the probing of a name after
/// several conflicts.
const TIMEOUT: Duration = Duration::from_secs(15);
/// How long nothing may happen for a "stays like this" reading: past the
/// second a registration probes, and its announcement.
const QUIET: Duration = Duration::from_secs(3);
/// The environment variable that makes `helper` advertise: its type.
const HELPER_TYPE: &str = "ORE_DISCOVERY_TEST_HELPER";
const PORT: u16 = 4243;

fn block_on<T>(future: impl Future<Output = T>) -> T {
  tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime").block_on(future)
}

fn unique_type() -> String {
  static NEXT: AtomicU32 = AtomicU32::new(0);
  // At most 15 characters: the pid is 7 digits, the count 1 or 2.
  format!("_ore{}-{}._tcp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn offer(service_type: &str, name: Option<&str>, port: u16) -> Offer {
  let txt = vec![("path".to_string(), "/a=b".to_string()), ("flag".to_string(), String::new())];
  Offer { service_type: service_type.to_string(), port, name: name.map(str::to_string), txt }
}

async fn advertise(session: &Session, offer: Offer) -> Arc<Advertisement> {
  session.advertise(offer, TIMEOUT).await.expect("advertise")
}

async fn browse(session: &Session, service_type: &str) -> Arc<Browser> {
  session.browse(service_type, DEFAULT_MAX_SERVICES, TIMEOUT).await.expect("browse")
}

async fn next(events: &mut Events) -> Event {
  tokio::time::timeout(TIMEOUT, events.next()).await.expect("an event in time").expect("a browse").expect("open")
}

/// Read until `name` is found, and give it.
async fn found(events: &mut Events, name: &str) -> Service {
  loop {
    match next(events).await {
      Event::Found(service) if service.name == name => return service,
      Event::Lost(service) => panic!("{} was lost", service.name),
      _ => {}
    }
  }
}

/// Read until `name` is lost; a change before it is an address that went
/// first.
async fn lost(events: &mut Events, name: &str) {
  loop {
    match next(events).await {
      Event::Lost(service) if service.name == name => return,
      Event::Changed(_) => {}
      other => panic!("{other:?} before {name} was lost"),
    }
  }
}

#[test]
fn a_service_is_found_whole_and_lost_when_it_closes() {
  block_on(async {
    let (session, service_type) = (Session::new(), unique_type());
    let browser = browse(&session, &service_type).await;
    assert_eq!(availability::of(Facility::Discovery), Availability::Available);
    let mut events = browser.events();
    let wanted = "A game: 1.5 \u{c9}.";
    // Windows cannot announce a dot, nor an upper case past ASCII.
    let name = if cfg!(windows) { "a game: 1-5 \u{e9}-".to_string() } else { wanted.to_string() };
    let advertisement = advertise(&session, offer(&service_type, Some(wanted), PORT)).await;
    assert_eq!(advertisement.name(), name);
    let service = found(&mut events, &name).await;
    assert_eq!(service.service_type, service_type);
    assert_eq!(service.port, PORT);
    assert!(service.host.as_ref().is_some_and(|host| host.ends_with(".local")), "{:?}", service.host);
    assert!(!service.addresses.is_empty());
    let mut txt = service.txt.clone();
    txt.sort();
    assert_eq!(txt, [("flag".to_string(), String::new()), ("path".to_string(), "/a=b".to_string())]);
    advertisement.close().await;
    lost(&mut events, &service.name).await;
    assert!(browser.services().is_empty());
  });
}

#[test]
fn a_browse_that_starts_later_finds_what_is_there() {
  block_on(async {
    let (session, service_type) = (Session::new(), unique_type());
    let advertisement = advertise(&session, offer(&service_type, None, PORT)).await;
    assert!(!advertisement.name().is_empty(), "the device's name");
    let browser = browse(&session, &service_type).await;
    found(&mut browser.events(), &advertisement.name()).await;
  });
}

#[test]
fn a_taken_name_gives_one_of_the_two_another() {
  block_on(async {
    let (one, two, service_type) = (Session::new(), Session::new(), unique_type());
    let first = advertise(&one, offer(&service_type, Some("Same"), PORT)).await;
    let second = advertise(&two, offer(&service_type, Some("Same"), PORT + 1)).await;
    // macOS registers both at once and changes one some seconds later.
    let (before_first, before_second) = (first.name(), second.name());
    if before_first == before_second {
      let changed = async {
        tokio::select! {
          name = first.renamed(before_first) => name,
          name = second.renamed(before_second) => name,
        }
      };
      tokio::time::timeout(TIMEOUT, changed).await.expect("another name in time").expect("both run");
    }
    assert_ne!(first.name(), second.name());
    assert!(first.name() == "Same" || second.name() == "Same");
    let browser = browse(&one, &service_type).await;
    let mut events = browser.events();
    let wanted = [(first.name(), PORT), (second.name(), PORT + 1)];
    let all_there = |services: Vec<Service>| {
      let there = |(name, port): &(String, u16)| services.iter().any(|s| s.name == *name && s.port == *port);
      services.len() == wanted.len() && wanted.iter().all(there)
    };
    while !all_there(browser.services()) {
      next(&mut events).await;
    }
  });
}

#[test]
fn an_advertisement_given_up_before_its_answer_is_withdrawn() {
  block_on(async {
    let (session, service_type) = (Session::new(), unique_type());
    let browser = browse(&session, &service_type).await;
    let mut events = browser.events();
    for index in 0..10 {
      let answer = session.advertise(offer(&service_type, Some(&format!("n{index}")), PORT), Duration::ZERO).await;
      assert!(matches!(answer, Err(DiscoveryError::TimedOut)), "{index}");
    }
    let shown = tokio::time::timeout(QUIET, events.next()).await;
    assert!(shown.is_err(), "{shown:?}");
  });
}

#[test]
fn a_session_that_ends_withdraws_and_its_name_is_free_again() {
  block_on(async {
    let service_type = unique_type();
    let watcher = Session::new();
    let browser = browse(&watcher, &service_type).await;
    let mut events = browser.events();
    for _ in 0..3 {
      let session = Session::new();
      let advertisement = advertise(&session, offer(&service_type, Some("Again"), PORT)).await;
      assert_eq!(advertisement.name(), "Again");
      found(&mut events, "Again").await;
      let closed = advertisement.closed();
      drop(session);
      assert_eq!(closed.await, Ok(()));
      lost(&mut events, "Again").await;
    }
  });
}

#[test]
fn a_session_that_follows_at_once_gets_the_name() {
  block_on(async {
    let service_type = unique_type();
    let mut before = Session::new();
    advertise(&before, offer(&service_type, Some("Reload"), PORT)).await;
    for _ in 0..3 {
      // As a dev reload: nobody waits for the withdrawal.
      let next = Session::new();
      drop(std::mem::replace(&mut before, next));
      let advertisement = advertise(&before, offer(&service_type, Some("Reload"), PORT)).await;
      tokio::time::sleep(QUIET).await;
      assert_eq!(advertisement.name(), "Reload");
    }
  });
}

/// Advertises until it is killed when `HELPER_TYPE` is set; nothing in a
/// normal run.
#[test]
fn helper() {
  let Ok(service_type) = std::env::var(HELPER_TYPE) else {
    return;
  };
  block_on(async {
    let session = Session::new();
    let _advertisement = advertise(&session, offer(&service_type, Some("Helper"), PORT)).await;
    std::future::pending::<()>().await;
  });
}

/// Kills its process when dropped, so a failed test leaves none behind.
struct Helper(std::process::Child);

impl Drop for Helper {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

#[test]
fn a_killed_process_is_lost() {
  block_on(async {
    let (session, service_type) = (Session::new(), unique_type());
    let browser = browse(&session, &service_type).await;
    let mut events = browser.events();
    let exe = std::env::current_exe().expect("this test binary");
    let mut command = Command::new(exe);
    command.args(["--exact", "helper"]).env(HELPER_TYPE, &service_type).stdout(Stdio::null());
    let helper = Helper(command.spawn().expect("the helper starts"));
    found(&mut events, "Helper").await;
    drop(helper);
    lost(&mut events, "Helper").await;
  });
}
