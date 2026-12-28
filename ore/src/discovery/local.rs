//! A network of one session: its advertisements are seen by its own
//! browsers and by nothing else, with the rules of the real one (a name is
//! unique for its type, the second of two gets another). What a test
//! host's engine and a render use.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, Weak};

use super::table::{Address, Record, Scope};
use super::{lock, AdvertisementFacts, BrowserFacts, DiscoveryError, Offer, Running};

/// The host name and the name of an offer without one.
const HOST: &str = "localhost";
/// The one scope a name is seen in.
const SCOPE: Scope = Scope { interface: 0, family: 0 };

#[derive(Default)]
pub(super) struct Network {
  members: Mutex<Members>,
}

#[derive(Default)]
struct Members {
  next_id: u64,
  offers: Vec<Announced>,
  browsers: Vec<(u64, String, Arc<BrowserFacts>)>,
}

struct Announced {
  id: u64,
  name: String,
  offer: Offer,
  // Its member holds them, and drops them to say that it is withdrawn.
  facts: Weak<AdvertisementFacts>,
}

impl Members {
  /// The browsers for the type of `offer`.
  fn browsers_for<'a>(&'a self, offer: &'a Offer) -> impl Iterator<Item = &'a Arc<BrowserFacts>> {
    let of_type = |service_type: &str| service_type.eq_ignore_ascii_case(&offer.service_type);
    self.browsers.iter().filter(move |(_, service_type, _)| of_type(service_type)).map(|(_, _, browser)| browser)
  }

  /// Take `name` from the browsers for the type of `offer`, and show what
  /// waited for the room.
  fn hide(&self, name: &str, offer: &Offer) {
    for browser in self.browsers_for(offer) {
      let admitted = browser.report(|table| {
        table.gone(name, SCOPE);
        table.admit()
      });
      for (name, _) in admitted {
        let same =
          |one: &&Announced| one.name == name && one.offer.service_type.eq_ignore_ascii_case(&offer.service_type);
        if let Some(one) = self.offers.iter().find(same) {
          show(browser, &one.name, &one.offer);
        }
      }
    }
  }
}

/// Leaves the network when dropped.
struct Member {
  id: u64,
  network: Weak<Network>,
  // Of an advertisement: dropped after it left, as an arm does.
  _facts: Option<Arc<AdvertisementFacts>>,
}

impl Drop for Member {
  fn drop(&mut self) {
    if let Some(network) = self.network.upgrade() {
      network.leave(self.id);
    }
  }
}

fn show(browser: &BrowserFacts, name: &str, offer: &Offer) {
  let address = Address { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), zone: None };
  let record = Record { host: HOST.to_string(), port: offer.port, addresses: vec![address], txt: offer.txt.clone() };
  browser.report(|table| {
    if table.seen(name, SCOPE) {
      table.record(name, SCOPE, record);
    }
  });
}

impl Network {
  fn member(self: &Arc<Self>, id: u64, facts: Option<Arc<AdvertisementFacts>>) -> Running {
    Box::new(Member { id, network: Arc::downgrade(self), _facts: facts })
  }

  pub(super) fn advertise(self: &Arc<Self>, offer: Offer, facts: Arc<AdvertisementFacts>) -> Running {
    let mut members = lock(&self.members);
    let asked = offer.name.clone().unwrap_or_else(|| HOST.to_string());
    let taken = |name: &str| {
      members
        .offers
        .iter()
        .any(|one| one.name == name && one.offer.service_type.eq_ignore_ascii_case(&offer.service_type))
    };
    let mut name = asked.clone();
    let mut copy = 1;
    while taken(&name) {
      copy += 1;
      name = format!("{asked} ({copy})");
    }
    let id = members.next_id;
    members.next_id += 1;
    members.browsers_for(&offer).for_each(|browser| show(browser, &name, &offer));
    facts.registered(&name);
    members.offers.push(Announced { id, name, offer, facts: Arc::downgrade(&facts) });
    drop(members);
    self.member(id, Some(facts))
  }

  pub(super) fn browse(self: &Arc<Self>, service_type: &str, facts: Arc<BrowserFacts>) -> Running {
    let mut members = lock(&self.members);
    let id = members.next_id;
    members.next_id += 1;
    facts.listening();
    for Announced { name, offer, .. } in &members.offers {
      if offer.service_type.eq_ignore_ascii_case(service_type) {
        show(&facts, name, offer);
      }
    }
    members.browsers.push((id, service_type.to_string(), facts));
    drop(members);
    self.member(id, None)
  }

  fn leave(&self, id: u64) {
    let mut members = lock(&self.members);
    members.browsers.retain(|(member, _, _)| *member != id);
    let Some(at) = members.offers.iter().position(|one| one.id == id) else {
      return;
    };
    let left = members.offers.remove(at);
    members.hide(&left.name, &left.offer);
  }

  /// See `Session::rename_local`.
  pub(super) fn rename(&self, from: &str, to: &str) {
    let mut members = lock(&self.members);
    let Some(at) = members.offers.iter().position(|one| one.name == from) else {
      return;
    };
    members.offers[at].name = to.to_string();
    let renamed = &members.offers[at];
    members.hide(from, &renamed.offer);
    members.browsers_for(&renamed.offer).for_each(|browser| show(browser, to, &renamed.offer));
    if let Some(facts) = renamed.facts.upgrade() {
      facts.registered(to);
    }
  }

  /// See `Session::fail_local`.
  pub(super) fn fail(&self, error: DiscoveryError) {
    let members = lock(&self.members);
    members.offers.iter().filter_map(|one| one.facts.upgrade()).for_each(|facts| facts.failed(error.clone()));
    members.browsers.iter().for_each(|(_, _, browser)| browser.failed(error.clone()));
  }
}
