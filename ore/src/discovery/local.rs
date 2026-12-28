//! A network of one session: its advertisements are seen by its own
//! browsers and by nothing else, with the rules of the real one (a name is
//! unique for its type, the second of two gets another). What a test
//! host's engine and a render use.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex, Weak};

use super::table::{Address, Record, Scope};
use super::{lock, AdvertisementFacts, BrowserFacts, Offer, Running};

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
  offers: Vec<(u64, String, Offer)>,
  browsers: Vec<(u64, String, Arc<BrowserFacts>)>,
}

/// Leaves the network when dropped.
struct Member {
  id: u64,
  network: Weak<Network>,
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
  fn member(self: &Arc<Self>, id: u64) -> Running {
    Box::new(Member { id, network: Arc::downgrade(self) })
  }

  pub(super) fn advertise(self: &Arc<Self>, offer: Offer, facts: Arc<AdvertisementFacts>) -> Running {
    let mut members = lock(&self.members);
    let asked = offer.name.clone().unwrap_or_else(|| HOST.to_string());
    let taken = |name: &str| {
      members.offers.iter().any(|(_, other, before)| other == name && before.service_type == offer.service_type)
    };
    let mut name = asked.clone();
    let mut copy = 1;
    while taken(&name) {
      copy += 1;
      name = format!("{asked} ({copy})");
    }
    let id = members.next_id;
    members.next_id += 1;
    for (_, service_type, browser) in &members.browsers {
      if *service_type == offer.service_type {
        show(browser, &name, &offer);
      }
    }
    facts.registered(&name);
    members.offers.push((id, name, offer));
    drop(members);
    self.member(id)
  }

  pub(super) fn browse(self: &Arc<Self>, service_type: &str, facts: Arc<BrowserFacts>) -> Running {
    let mut members = lock(&self.members);
    let id = members.next_id;
    members.next_id += 1;
    facts.listening();
    for (_, name, offer) in &members.offers {
      if offer.service_type == service_type {
        show(&facts, name, offer);
      }
    }
    members.browsers.push((id, service_type.to_string(), facts));
    drop(members);
    self.member(id)
  }

  fn leave(&self, id: u64) {
    let mut members = lock(&self.members);
    members.browsers.retain(|(member, _, _)| *member != id);
    let Some(at) = members.offers.iter().position(|(member, _, _)| *member == id) else {
      return;
    };
    let (_, name, offer) = members.offers.remove(at);
    for (_, service_type, browser) in &members.browsers {
      if *service_type == offer.service_type {
        browser.report(|table| table.gone(&name, SCOPE));
      }
    }
  }
}
