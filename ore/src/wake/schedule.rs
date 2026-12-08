//! The wake schedule as data: the records, the fires that wait for a
//! host, the repeat arithmetic and the file format. No platform, no I/O,
//! no statics: `crate::wake` owns the process schedule and its file.

use serde::{Deserialize, Serialize};

/// A wake as the app sets it: `at` in epoch ms, `every` the repeat in
/// ms (from the previous `at`), `data` the app's string, `exact` as asked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledWake {
  pub id: String,
  pub at: i64,
  pub every: Option<i64>,
  pub data: String,
  pub exact: bool,
  /// Armed as the platform's alarm clock, set by `crate::notify` for its
  /// alarm kind; an embedder passes false.
  #[serde(default)]
  #[doc(hidden)]
  pub alarm_clock: bool,
}

/// One fire of a wake, with the `at` it was due at (a missed fire keeps
/// its original `at`, so the app can tell).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fire {
  pub id: String,
  pub at: i64,
  pub data: String,
}

/// What the app reads back: the wake, what the arm got, and whether its
/// fire waits for a host.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
  pub wake: ScheduledWake,
  pub armed_exact: bool,
  pub missed: bool,
}

/// The records and the pending fires, as the file holds them, and the
/// fires of the internal wakes that wait for their owner (`take_internal`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Schedule {
  records: Vec<Stored>,
  pending: Vec<Fire>,
  /// The fires of the records with the internal prefix, taken by the
  /// caller of the call that fired them, under the same lock: never in the
  /// file.
  #[serde(skip)]
  internal: Vec<Fire>,
}

/// One record: the wake and whether the platform armed it exact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stored {
  pub(crate) wake: ScheduledWake,
  pub(crate) armed_exact: bool,
}

impl Schedule {
  /// The schedule `json` holds; the parser's text when it is not one, and
  /// what is wrong when a record is not one `set` would take (an empty id,
  /// an `at` before the epoch, a repeat not above zero), so what the file
  /// brings in is held to the same rules.
  pub(crate) fn decode(json: &str) -> Result<Schedule, String> {
    let schedule: Schedule = serde_json::from_str(json).map_err(|e| e.to_string())?;
    for stored in &schedule.records {
      let wake = &stored.wake;
      if wake.id.is_empty() || wake.at < 0 || wake.every.is_some_and(|every| every <= 0) {
        return Err(format!("the record {:?} is not a valid wake", wake.id));
      }
    }
    Ok(schedule)
  }

  /// The schedule as the file holds it.
  pub(crate) fn encode(&self) -> String {
    serde_json::to_string(self).expect("a schedule of strings, integers and booleans encodes")
  }

  /// Replace the record with the wake's id, or insert it; returns the
  /// slot's previous wake (to cancel on the platform).
  pub(crate) fn set(&mut self, wake: ScheduledWake, armed_exact: bool) -> Option<ScheduledWake> {
    let stored = Stored { wake, armed_exact };
    match self.records.iter_mut().find(|slot| slot.wake.id == stored.wake.id) {
      Some(slot) => Some(std::mem::replace(slot, stored).wake),
      None => {
        self.records.push(stored);
        None
      }
    }
  }

  /// Remove the record `id`; returns its wake.
  pub(crate) fn clear(&mut self, id: &str) -> Option<ScheduledWake> {
    let index = self.records.iter().position(|slot| slot.wake.id == id)?;
    Some(self.records.remove(index).wake)
  }

  /// The record `id`, as stored.
  pub(crate) fn get(&self, id: &str) -> Option<&Stored> {
    self.records.iter().find(|slot| slot.wake.id == id)
  }

  /// The record `id` as the app reads it.
  pub(crate) fn record(&self, id: &str) -> Option<Record> {
    self.get(id).map(|stored| self.record_of(stored))
  }

  /// Every record as the app reads it, in the order they were first set:
  /// `missed` while a fire of the id waits in `pending`. The internal wakes
  /// too: for the tests; the app lists `records_visible`.
  #[cfg(test)]
  pub(crate) fn records(&self) -> Vec<Record> {
    self.records.iter().map(|stored| self.record_of(stored)).collect()
  }

  /// `records` without the internal wakes (`super::is_internal`): what the
  /// app lists.
  pub(crate) fn records_visible(&self) -> Vec<Record> {
    self
      .records
      .iter()
      .filter(|stored| !super::is_internal(&stored.wake.id))
      .map(|stored| self.record_of(stored))
      .collect()
  }

  fn record_of(&self, stored: &Stored) -> Record {
    Record {
      wake: stored.wake.clone(),
      armed_exact: stored.armed_exact,
      missed: self.pending.iter().any(|fire| fire.id == stored.wake.id),
    }
  }

  /// The wakes of every record, to arm on the platform.
  pub(crate) fn wakes(&self) -> Vec<ScheduledWake> {
    self.records.iter().map(|stored| stored.wake.clone()).collect()
  }

  /// Note what the platform armed for `id`.
  pub(crate) fn note_armed(&mut self, id: &str, armed_exact: bool) {
    if let Some(slot) = self.records.iter_mut().find(|slot| slot.wake.id == id) {
      slot.armed_exact = armed_exact;
    }
  }

  /// `id` fired: when its record is due at `now`, push the fire with the
  /// record's `at` (an internal wake's to `internal`, every other to
  /// `pending`), then advance a repeat to its next `at` or remove a once
  /// wake. Returns the advanced repeat, to re-arm. A record not due (fired
  /// already, re-set, cleared) changes nothing, so a second report of one
  /// fire is no second fire.
  pub(crate) fn fired(&mut self, id: &str, now: i64) -> Option<ScheduledWake> {
    let index = self.records.iter().position(|slot| slot.wake.id == id && slot.wake.at <= now)?;
    let wake = self.records[index].wake.clone();
    let fire = Fire { id: wake.id.clone(), at: wake.at, data: wake.data.clone() };
    if super::is_internal(&wake.id) {
      self.internal.push(fire);
    } else {
      self.pending.push(fire);
    }
    match wake.every {
      Some(every) => {
        let slot = &mut self.records[index].wake;
        slot.at = next_at(wake.at, every, now);
        Some(slot.clone())
      }
      None => {
        self.records.remove(index);
        None
      }
    }
  }

  /// Every record due at `now` fires once (`fired`); returns the advanced
  /// repeats, to re-arm.
  pub(crate) fn fire_due(&mut self, now: i64) -> Vec<ScheduledWake> {
    let due: Vec<String> =
      self.records.iter().filter(|slot| slot.wake.at <= now).map(|slot| slot.wake.id.clone()).collect();
    due.iter().filter_map(|id| self.fired(id, now)).collect()
  }

  /// The earliest `at` of any record.
  pub(crate) fn next_due(&self) -> Option<i64> {
    self.records.iter().map(|slot| slot.wake.at).min()
  }

  /// The fires that wait, oldest first, taken.
  pub(crate) fn take_pending(&mut self) -> Vec<Fire> {
    std::mem::take(&mut self.pending)
  }

  /// The fires of the internal wakes, oldest first, taken: for their
  /// owner, never for a host.
  pub(crate) fn take_internal(&mut self) -> Vec<Fire> {
    std::mem::take(&mut self.internal)
  }

  /// Whether a fire waits.
  pub(crate) fn has_pending(&self) -> bool {
    !self.pending.is_empty()
  }

  /// Put `fires` back in front of what waits (a delivery no host took).
  pub(crate) fn requeue(&mut self, fires: Vec<Fire>) {
    let later = std::mem::replace(&mut self.pending, fires);
    self.pending.extend(later);
  }

  /// Push `fire` behind what waits (a fire no record made: a tap on a
  /// notification, `super::push_fire`).
  pub(crate) fn push(&mut self, fire: Fire) {
    self.pending.push(fire);
  }
}

/// The next `at` of a repeat after `now`: `at + every * k` for the
/// smallest `k >= 1` above `now`. From the previous `at`, never from the
/// run's time: the phase is kept, and the periods that passed are skipped,
/// not replayed. Where the sum leaves the i64 range (a record no `set` or
/// file takes), the answer is the end of time, never a time at or before
/// `now`.
pub(crate) fn next_at(at: i64, every: i64, now: i64) -> i64 {
  let periods = if now < at { 1 } else { (now.saturating_sub(at) / every).saturating_add(1) };
  let next = at.saturating_add(every.saturating_mul(periods));
  if next > now {
    next
  } else {
    i64::MAX
  }
}

/// FNV-1a's 32-bit offset basis and prime.
const FNV_OFFSET: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

/// The request code of `id`'s PendingIntent on Android: FNV-1a 32 over the
/// id's UTF-8 bytes, read as an i32. `SolidRTContext.requestCode` computes
/// the same bytes; the intent's data URI keeps two ids of one code apart.
pub fn request_code(id: &str) -> i32 {
  let mut hash = FNV_OFFSET;
  for byte in id.bytes() {
    hash ^= u32::from(byte);
    hash = hash.wrapping_mul(FNV_PRIME);
  }
  hash as i32
}
