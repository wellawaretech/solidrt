//! Barcode decoding on CPU pixel buffers, shared by the camera stream scanner
//! (`StreamScan`, which the host drives from a thread of its own over a
//! camera's frames) and the standalone image scan API. Decoder tolerance is
//! pinned by src/tests/barcode.rs.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// RGBA8 -> luma, reusing `gray`. Cheap (r + 2g + b) / 4 approximation.
pub fn to_greyscale(pixels: &[u8], gray: &mut Vec<u8>) {
  gray.clear();
  gray.extend(pixels.chunks_exact(4).map(|px| {
    let (r, g, b) = (px[0] as u16, px[1] as u16, px[2] as u16);
    ((r + 2 * g + b) / 4) as u8
  }));
}

/// First decodable QR code in the luma image, if any. The camera pump's fast
/// path: a stream frame realistically holds one code, and callers rescan
/// continuously anyway.
pub fn decode_qr(gray: &[u8], width: u32, height: u32) -> Option<String> {
  match rxing::helpers::detect_in_luma(gray.to_vec(), width, height, Some(rxing::BarcodeFormat::QR_CODE)) {
    Ok(result) => Some(result.getText().to_string()),
    // The overwhelmingly common case is simply "no code in this frame".
    Err(e) => {
      log::trace!("[barcode] no QR in frame: {e}");
      None
    }
  }
}

/// All QR codes in a tightly-packed RGBA8 image (one-shot scan).
pub fn scan_rgba(pixels: &[u8], width: u32, height: u32) -> Vec<String> {
  let mut gray = Vec::new();
  to_greyscale(pixels, &mut gray);
  match rxing::helpers::detect_multiple_in_luma(gray, width, height) {
    Ok(results) => results
      .into_iter()
      .filter(|r| *r.getBarcodeFormat() == rxing::BarcodeFormat::QR_CODE)
      .map(|r| r.getText().to_string())
      .collect(),
    Err(e) => {
      log::trace!("[barcode] no codes in image: {e}");
      Vec::new()
    }
  }
}

/// How often the stream scanner attempts a decode: about three a second,
/// the cadence a scanner app expects (a code held up decodes within a
/// third of a second), while a frame with no code costs around a
/// millisecond per attempt and one with a code several (desktop release).
const SCAN_INTERVAL: Duration = Duration::from_millis(333);

/// Re-report a code still in view at most this often, matching typical
/// scanner behavior; consumers connect/dedupe on their side.
const REPORT_INTERVAL: Duration = Duration::from_secs(1);

/// A camera stream's QR scanner, shared between the thread that runs its
/// `StreamScan` and the session: the payloads decoded and not yet taken,
/// and how far the thread has looked.
pub struct StreamScanner {
  results: Mutex<Vec<String>>,
  /// The seq of the newest frame the thread has examined (decoded, or seen
  /// and passed over before an attempt was due); 0 before the first.
  examined_seq: AtomicU64,
}

impl StreamScanner {
  /// Drain the payloads decoded since the last call.
  pub fn take(&self) -> Vec<String> {
    std::mem::take(&mut *self.results.lock().unwrap_or_else(PoisonError::into_inner))
  }

  /// Whether the stream holds a frame the thread has not examined yet (its
  /// newest frame's seq is `latest_seq`, None before the first): a payload
  /// from it may still be on its way.
  pub fn pending(&self, latest_seq: Option<u64>) -> bool {
    latest_seq.is_some_and(|seq| seq > self.examined_seq.load(Ordering::Acquire))
  }
}

/// The thread half of a stream scanner: the host waits for a frame newer
/// than the last one it handed over, at most `wait()` long, and hands every
/// frame to `frame`. Every `SCAN_INTERVAL` the newest frame is decoded and
/// a payload pushed into the shared `StreamScanner`'s list; frames before
/// an attempt is due are only noted as examined.
pub struct StreamScan {
  gray: Vec<u8>,
  due: Instant,
  last_report: Option<Instant>,
  scanner: Arc<StreamScanner>,
}

impl StreamScan {
  /// A scan and the scanner it reports into, to share with the session.
  pub fn new() -> (StreamScan, Arc<StreamScanner>) {
    let scanner = Arc::new(StreamScanner { results: Mutex::new(Vec::new()), examined_seq: AtomicU64::new(0) });
    let scan = StreamScan { gray: Vec::new(), due: Instant::now(), last_report: None, scanner: scanner.clone() };
    (scan, scanner)
  }

  /// How long to wait for the next frame. Frames before the next attempt is
  /// due only advance the examined seq, so the attempt decodes the newest
  /// frame at that moment; past the due time the wait is for the next
  /// frame, however long it takes.
  pub fn wait(&self) -> Duration {
    let now = Instant::now();
    if now >= self.due {
      SCAN_INTERVAL
    } else {
      self.due - now
    }
  }

  /// Hand over the stream's frame `seq` (RGBA8, tightly packed): decoded
  /// when an attempt is due, a payload reported at most every
  /// `REPORT_INTERVAL`, and noted as examined either way.
  pub fn frame(&mut self, seq: u64, pixels: &[u8], width: u32, height: u32) {
    if Instant::now() >= self.due {
      to_greyscale(pixels, &mut self.gray);
      if let Some(content) = decode_qr(&self.gray, width, height) {
        let report = self.last_report.map_or(true, |t| t.elapsed() >= REPORT_INTERVAL);
        if report {
          self.last_report = Some(Instant::now());
          self.scanner.results.lock().unwrap_or_else(PoisonError::into_inner).push(content);
        }
      }
      self.due = Instant::now() + SCAN_INTERVAL;
    }
    self.scanner.examined_seq.store(seq, Ordering::Release);
  }
}
