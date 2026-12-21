//! Engine-free deflate codec behind the Compression Streams API
//! (`CompressionStream` / `DecompressionStream` in flux): the three formats
//! the standard names, gzip (RFC 1952), deflate (the zlib format, RFC 1950)
//! and deflate-raw (RFC 1951), as one incremental `Codec`. Input goes in by
//! `Step::Push`, output comes back one piece per step, of at most
//! `OUTPUT_CHUNK_BYTES`, with `pending` saying whether another step would
//! produce more for what the codec already holds; so the host can hand each
//! piece on before asking for the next, and a tiny input that inflates to a
//! lot never runs ahead of its reader.
//!
//! The deflate engine is flate2's `Compress`/`Decompress` on the pure-Rust
//! backend already in the tree (miniz_oxide), which also does the zlib
//! framing. The gzip framing is done here: on that backend flate2's mem API
//! has no gzip mode (`new_gzip` is zlib-backend only), and the container is
//! a 10-byte header plus an 8-byte CRC-32/size trailer around a raw deflate
//! stream, checked with flate2's `Crc`.
//!
//! Errors are the standard's: corrupt input, input cut short at `Finish`,
//! and data after the end of the stream (a second gzip member included)
//! fail the step. A failed codec is not stepped again.
//!
//! `Codec::lenient_decoder` decodes an HTTP content coding the way the
//! browsers do instead: every member of a multi-member gzip stream, raw
//! deflate where `deflate` (zlib) was named but the data has no zlib header,
//! and bytes after the last member ignored, those that start like another
//! member's header but are none included.
//!
//! `BrotliDecoder` (behind `http`) decodes the `br` content coding (RFC
//! 7932) in the same steps, on brotli-decompressor. It serves the HTTP
//! coding only: `Format` has no brotli member, so the Compression Streams
//! take none.

use std::sync::OnceLock;

use flate2::{Compress, Compression, Crc, Decompress, FlushCompress, FlushDecompress, Status};

use crate::workers::Workers;

/// The most bytes one step produces: the piece a reader gets per pull. Small
/// enough that a stream inflating a thousandfold stays a bounded step ahead
/// of its reader, large enough that a megabyte is a handful of steps.
pub const OUTPUT_CHUNK_BYTES: usize = 64 * 1024;

/// How many codec steps run at once, process-wide: a step is a short burst
/// of CPU, so a thread per open stream would only contend; the rest queue.
const CODEC_THREADS: usize = 2;

/// The gzip header this codec writes (RFC 1952, 2.3): the two id bytes,
/// method 8 (deflate), no flags, no modification time, no extra flags, OS
/// 255 (unknown). No name and no time, so the bytes are the same wherever
/// they are made.
const GZIP_HEADER: [u8; 10] = [GZIP_ID[0], GZIP_ID[1], GZIP_METHOD_DEFLATE, 0, 0, 0, 0, 0, 0, 255];
/// The fixed part of a gzip header, before the optional fields FLG names.
const GZIP_HEADER_FIXED: usize = 10;
/// The gzip trailer: CRC-32 and size mod 2^32 of the uncompressed data,
/// little-endian.
const GZIP_TRAILER: usize = 8;
const GZIP_ID: [u8; 2] = [0x1f, 0x8b];
const GZIP_METHOD_DEFLATE: u8 = 8;
// The FLG bits of a gzip header (RFC 1952, 2.3.1).
const FLG_FHCRC: u8 = 1 << 1;
const FLG_FEXTRA: u8 = 1 << 2;
const FLG_FNAME: u8 = 1 << 3;
const FLG_FCOMMENT: u8 = 1 << 4;
/// The reserved FLG bits: a header with any of them set is not gzip as the
/// standard defines it.
const FLG_RESERVED: u8 = 0xe0;

/// The formats the standard names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
  /// RFC 1952: a header and a CRC-32/size trailer around raw deflate.
  Gzip,
  /// The zlib format, RFC 1950: a two-byte header and an Adler-32 trailer.
  Deflate,
  /// RFC 1951, the bare deflate stream: what a ZIP entry holds.
  DeflateRaw,
}

impl Format {
  /// The names `parse` takes, for an error message.
  pub const NAMES: &'static str = "gzip, deflate, deflate-raw";

  /// The format the standard calls `name`, `None` for any other string.
  pub fn parse(name: &str) -> Option<Format> {
    match name {
      "gzip" => Some(Format::Gzip),
      "deflate" => Some(Format::Deflate),
      "deflate-raw" => Some(Format::DeflateRaw),
      _ => None,
    }
  }

  pub fn name(self) -> &'static str {
    match self {
      Format::Gzip => "gzip",
      Format::Deflate => "deflate",
      Format::DeflateRaw => "deflate-raw",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
  Compress,
  Decompress,
}

/// What a step does with the codec, besides producing the next piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
  /// More input.
  Push(Vec<u8>),
  /// Nothing new: the next piece for what the codec holds (after a step
  /// that left it `pending`).
  Next,
  /// The input has ended: the engine flushes, and a decompressor's input
  /// must have ended its stream. Further steps are `Next`.
  Finish,
}

/// Where the codec stands in the stream's framing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
  /// Before the gzip header (gzip only): writing it, or reading it.
  Header,
  /// In the deflate stream.
  Body,
  /// After the deflate stream, the gzip trailer (gzip only): writing it, or
  /// reading it.
  Trailer,
  /// The stream has ended; any input after it is trailing data.
  Done,
}

enum Engine {
  Deflate(Compress),
  Inflate(Decompress),
}

/// The state around the engine: the framing, and the input the engine has
/// not consumed yet.
struct Frame {
  format: Format,
  /// A lenient decoder (`Codec::lenient_decoder`).
  lenient: bool,
  /// Lenient deflate: whether the first bytes were checked for a zlib
  /// header yet.
  zlib_checked: bool,
  /// Lenient: what follows the last member is being ignored.
  ignoring: bool,
  /// Lenient gzip: the header being read follows a member, so bytes that
  /// are no member's header are trailing bytes, not corrupt data.
  later_member: bool,
  /// gzip: how far the header being read is read, so a header that arrives
  /// in pieces is scanned once.
  header: HeaderRead,
  /// Input not yet consumed: a step stops at `OUTPUT_CHUNK_BYTES` of output,
  /// and a gzip header or trailer waits here until it is whole.
  input: Vec<u8>,
  /// gzip: the CRC-32 and count of the uncompressed bytes so far, written
  /// as the trailer when compressing and checked against it when not.
  crc: Crc,
  stage: Stage,
  /// `Finish` was stepped: the engine flushes, the input must end the stream.
  finishing: bool,
  /// Another step would produce output without more input.
  pending: bool,
}

pub struct Codec {
  engine: Engine,
  frame: Frame,
}

impl Codec {
  pub fn new(format: Format, direction: Direction) -> Codec {
    let zlib_header = format == Format::Deflate;
    let engine = match direction {
      Direction::Compress => Engine::Deflate(Compress::new(Compression::default(), zlib_header)),
      Direction::Decompress => Engine::Inflate(Decompress::new(zlib_header)),
    };
    let stage = if format == Format::Gzip { Stage::Header } else { Stage::Body };
    let frame = Frame {
      format,
      lenient: false,
      zlib_checked: false,
      ignoring: false,
      later_member: false,
      header: HeaderRead::default(),
      input: Vec::new(),
      crc: Crc::new(),
      stage,
      finishing: false,
      pending: false,
    };
    Codec { engine, frame }
  }

  /// A decompressor for an HTTP content coding (`gzip` or `deflate`), as
  /// lenient as the browsers: a multi-member gzip stream decodes every
  /// member, `deflate` data without a zlib header is taken as raw deflate,
  /// and bytes after the last member are ignored.
  pub fn lenient_decoder(format: Format) -> Codec {
    let mut codec = Codec::new(format, Direction::Decompress);
    codec.frame.lenient = true;
    codec
  }

  /// Whether another step would produce output for what the codec already
  /// holds: the last piece filled up, or input waits unconsumed, or a
  /// finish is still flushing.
  pub fn pending(&self) -> bool {
    self.frame.pending
  }

  /// Whether a lenient decoder's stream has ended for good: whatever input
  /// comes after is ignored, so its reader can stop reading. A gzip stream
  /// ends so once the bytes after a member are known to be no other member.
  pub fn ended(&self) -> bool {
    let frame = &self.frame;
    frame.lenient && (frame.ignoring || (frame.stage == Stage::Done && frame.format != Format::Gzip))
  }

  /// One step: take `step`, then produce the next piece of output, at most
  /// `OUTPUT_CHUNK_BYTES` (and possibly empty: a compressor buffers input
  /// until it has a block). Errs on corrupt input, on input cut short when
  /// finishing, and on data after the end of a stream.
  pub fn step(&mut self, step: Step) -> Result<Vec<u8>, String> {
    match step {
      Step::Push(bytes) => {
        if self.frame.input.is_empty() {
          self.frame.input = bytes;
        } else {
          self.frame.input.extend_from_slice(&bytes);
        }
      }
      Step::Next => {}
      Step::Finish => self.frame.finishing = true,
    }
    let mut out = vec![0u8; OUTPUT_CHUNK_BYTES];
    let len = match &mut self.engine {
      Engine::Deflate(engine) => self.frame.compress(engine, &mut out)?,
      Engine::Inflate(engine) => self.frame.decompress(engine, &mut out)?,
    };
    out.truncate(len);
    Ok(out)
  }

  /// `step` on the codec threads (`CODEC_THREADS` of them, shared by every
  /// stream in the process): the codec moves into the job and comes back
  /// with the piece, so no thread is held between steps. On an error the
  /// codec is gone with the job: it is not stepped again.
  pub async fn step_queued(mut self, step: Step) -> Result<(Codec, Vec<u8>), String> {
    static WORKERS: OnceLock<Workers> = OnceLock::new();
    let workers = WORKERS.get_or_init(|| Workers::new("deflate", CODEC_THREADS));
    workers
      .run(move || {
        let out = self.step(step)?;
        Ok((self, out))
      })
      .await?
  }
}

impl Frame {
  /// The next piece of compressed output into `out`; its length.
  fn compress(&mut self, engine: &mut Compress, out: &mut [u8]) -> Result<usize, String> {
    self.pending = false;
    if self.stage == Stage::Done {
      if self.input.is_empty() {
        return Ok(0);
      }
      return Err("input after the end of the stream".to_string());
    }
    let mut len = 0;
    if self.stage == Stage::Header {
      out[..GZIP_HEADER.len()].copy_from_slice(&GZIP_HEADER);
      len = GZIP_HEADER.len();
      self.stage = Stage::Body;
    }
    if self.stage == Stage::Body {
      let flush = if self.finishing { FlushCompress::Finish } else { FlushCompress::None };
      let (before_in, before_out) = (engine.total_in(), engine.total_out());
      let status = engine.compress(&self.input, &mut out[len..], flush).map_err(|e| format!("deflate failed ({e})"))?;
      let consumed = (engine.total_in() - before_in) as usize;
      len += (engine.total_out() - before_out) as usize;
      if self.format == Format::Gzip {
        self.crc.update(&self.input[..consumed]);
      }
      self.input.drain(..consumed);
      match status {
        Status::StreamEnd => self.stage = if self.format == Format::Gzip { Stage::Trailer } else { Stage::Done },
        Status::Ok => {}
        // Nothing to do: no input and no flush. While finishing the engine
        // always has something to do, so this would be a loop.
        Status::BufError if self.finishing => return Err("deflate made no progress".to_string()),
        Status::BufError => {}
      }
    }
    if self.stage == Stage::Trailer && out.len() - len >= GZIP_TRAILER {
      let trailer = &mut out[len..len + GZIP_TRAILER];
      trailer[..4].copy_from_slice(&self.crc.sum().to_le_bytes());
      trailer[4..].copy_from_slice(&self.crc.amount().to_le_bytes());
      len += GZIP_TRAILER;
      self.stage = Stage::Done;
    }
    self.pending = self.stage != Stage::Done && (self.finishing || !self.input.is_empty() || len == out.len());
    Ok(len)
  }

  /// The next piece of decompressed output into `out`; its length.
  fn decompress(&mut self, engine: &mut Decompress, out: &mut [u8]) -> Result<usize, String> {
    self.pending = false;
    if self.ignoring {
      self.input.clear();
      return Ok(0);
    }
    if self.lenient && self.format == Format::Deflate && !self.zlib_checked {
      if self.input.len() < ZLIB_HEADER && !self.finishing {
        return Ok(0);
      }
      self.zlib_checked = true;
      if !is_zlib_header(&self.input) {
        // Named deflate, sent raw: what the browsers accept too.
        engine.reset(false);
        self.format = Format::DeflateRaw;
      }
    }
    let name = self.format.name();
    let cut_short = || format!("the {name} data is cut short");
    if self.stage == Stage::Header {
      match self.header.advance(&self.input) {
        Ok(Some(header)) => {
          self.input.drain(..header);
          self.header = HeaderRead::default();
          self.stage = Stage::Body;
        }
        Ok(None) if !self.finishing => return Ok(0),
        // After a member, bytes that only start like one: trailing bytes,
        // ignored as the others are.
        Ok(None) | Err(_) if self.later_member => {
          self.input.clear();
          self.ignoring = true;
          self.stage = Stage::Done;
          return Ok(0);
        }
        Ok(None) => return Err(cut_short()),
        Err(e) => return Err(format!("the gzip data is corrupt ({e})")),
      }
    }
    let mut len = 0;
    let mut body_pending = false;
    if self.stage == Stage::Body {
      let flush = if self.finishing { FlushDecompress::Finish } else { FlushDecompress::None };
      let (before_in, before_out) = (engine.total_in(), engine.total_out());
      let status =
        engine.decompress(&self.input, out, flush).map_err(|e| format!("the {name} data is corrupt ({e})"))?;
      let consumed = (engine.total_in() - before_in) as usize;
      len = (engine.total_out() - before_out) as usize;
      if self.format == Format::Gzip {
        self.crc.update(&out[..len]);
      }
      self.input.drain(..consumed);
      match status {
        Status::StreamEnd => self.stage = if self.format == Format::Gzip { Stage::Trailer } else { Stage::Done },
        // The piece filled up, or input waits that the engine stopped short
        // of: more may come without new input.
        Status::Ok => body_pending = len == out.len() || !self.input.is_empty(),
        // No progress: the engine needs more input.
        Status::BufError => {}
      }
    }
    if self.stage == Stage::Trailer && self.input.len() >= GZIP_TRAILER {
      let crc = u32::from_le_bytes([self.input[0], self.input[1], self.input[2], self.input[3]]);
      let size = u32::from_le_bytes([self.input[4], self.input[5], self.input[6], self.input[7]]);
      if crc != self.crc.sum() {
        return Err("the gzip data is corrupt (CRC mismatch)".to_string());
      }
      if size != self.crc.amount() {
        return Err("the gzip data is corrupt (size mismatch)".to_string());
      }
      self.input.drain(..GZIP_TRAILER);
      self.stage = Stage::Done;
    }
    if self.stage == Stage::Done {
      if self.input.is_empty() {
        return Ok(len);
      }
      if !self.lenient {
        return Err(format!("trailing data after the end of the {name} stream"));
      }
      if self.format == Format::Gzip && self.input.len() < GZIP_ID.len() && !self.finishing {
        // Too few bytes to tell another member from trailing bytes yet.
        return Ok(len);
      }
      if self.format == Format::Gzip && self.input.starts_with(&GZIP_ID) {
        // Another member, when a header follows: decoded as the first was.
        engine.reset(false);
        self.crc = Crc::new();
        self.stage = Stage::Header;
        self.header = HeaderRead::default();
        self.later_member = true;
        self.pending = true;
        return Ok(len);
      }
      // Bytes after the last member: ignored, as the browsers do.
      self.input.clear();
      self.ignoring = true;
      return Ok(len);
    }
    self.pending = body_pending;
    if self.finishing && !self.pending {
      return Err(cut_short());
    }
    Ok(len)
  }
}

/// The two bytes of a zlib header (RFC 1950, 2.2).
const ZLIB_HEADER: usize = 2;
/// The compression method a zlib header names in its low nibble: deflate.
const ZLIB_METHOD_DEFLATE: u8 = 8;
/// The low nibble of a byte.
const NIBBLE: u8 = 0x0f;
/// A zlib header, read as a big-endian 16-bit number, is a multiple of 31.
const ZLIB_CHECK_DIVISOR: u16 = 31;

/// Whether `bytes` start with a zlib header: the deflate method and the
/// header check (RFC 1950, 2.2).
fn is_zlib_header(bytes: &[u8]) -> bool {
  match bytes {
    [cmf, flg, ..] => cmf & NIBBLE == ZLIB_METHOD_DEFLATE && u16::from_be_bytes([*cmf, *flg]) % ZLIB_CHECK_DIVISOR == 0,
    _ => false,
  }
}

/// The most bytes a gzip header may have: room for the largest extra field
/// (64 KiB) and a file name and comment far longer than any tool writes. A
/// longer one is corrupt; without a bound, a name with no end would be held
/// in memory for as long as the body lasts.
const GZIP_HEADER_MAX_BYTES: usize = 128 * 1024;

/// The part of a gzip header being read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum HeaderPart {
  /// The fixed part and the extra field: read whole, or not yet.
  #[default]
  Fixed,
  /// The zero-terminated file name, when FLG names one.
  Name,
  /// The zero-terminated comment, when FLG names one.
  Comment,
  /// The header CRC, when FLG names one.
  Crc,
}

/// How far a gzip header that arrives in pieces is read (RFC 1952, 2.3):
/// each `advance` goes on where the last stopped, so every byte of a long
/// name or comment is looked at once.
#[derive(Clone, Copy, Debug, Default)]
struct HeaderRead {
  part: HeaderPart,
  /// The FLG byte, once the fixed part is read.
  flags: u8,
  /// Where the part being read starts, or, in a zero-terminated part, how
  /// far it was searched for its end.
  at: usize,
}

impl HeaderRead {
  /// The length of the gzip header at the start of `bytes` (the same bytes
  /// as the last call, and maybe more): `None` while more bytes are needed
  /// to tell, an error for what is not a gzip header or one longer than
  /// `GZIP_HEADER_MAX_BYTES`. The optional header CRC is skipped, not
  /// checked, as zlib does.
  fn advance(&mut self, bytes: &[u8]) -> Result<Option<usize>, String> {
    let too_long = || format!("the header is longer than {GZIP_HEADER_MAX_BYTES} bytes");
    loop {
      match self.part {
        HeaderPart::Fixed => {
          let Some(end) = gzip_fixed_len(bytes)? else { return Ok(None) };
          if end > GZIP_HEADER_MAX_BYTES {
            return Err(too_long());
          }
          self.flags = bytes[3];
          self.at = end;
          self.part = HeaderPart::Name;
        }
        HeaderPart::Name | HeaderPart::Comment => {
          let flag = if self.part == HeaderPart::Name { FLG_FNAME } else { FLG_FCOMMENT };
          if self.flags & flag != 0 {
            match bytes.get(self.at..).unwrap_or_default().iter().position(|&b| b == 0) {
              Some(end) => self.at += end + 1,
              None => {
                self.at = self.at.max(bytes.len());
                if self.at > GZIP_HEADER_MAX_BYTES {
                  return Err(too_long());
                }
                return Ok(None);
              }
            }
          }
          self.part = if self.part == HeaderPart::Name { HeaderPart::Comment } else { HeaderPart::Crc };
        }
        HeaderPart::Crc => {
          let end = if self.flags & FLG_FHCRC != 0 { self.at + GZIP_HEADER_CRC } else { self.at };
          if end > GZIP_HEADER_MAX_BYTES {
            return Err(too_long());
          }
          return Ok((bytes.len() >= end).then_some(end));
        }
      }
    }
  }
}

/// The bytes of the optional header CRC.
const GZIP_HEADER_CRC: usize = 2;

/// The length of the fixed part and the extra field of the gzip header at
/// the start of `bytes`: `None` while more bytes are needed to tell, an
/// error for what is not a gzip header.
fn gzip_fixed_len(bytes: &[u8]) -> Result<Option<usize>, String> {
  for (at, expected) in GZIP_ID.iter().enumerate() {
    if bytes.get(at).is_some_and(|b| b != expected) {
      return Err("not a gzip stream".to_string());
    }
  }
  if bytes.get(2).is_some_and(|&method| method != GZIP_METHOD_DEFLATE) {
    return Err("unsupported compression method".to_string());
  }
  if bytes.len() < GZIP_HEADER_FIXED {
    return Ok(None);
  }
  let flags = bytes[3];
  if flags & FLG_RESERVED != 0 {
    return Err("reserved header flags set".to_string());
  }
  let mut at = GZIP_HEADER_FIXED;
  if flags & FLG_FEXTRA != 0 {
    let Some(xlen) = bytes.get(at..at + 2) else { return Ok(None) };
    at += 2 + u16::from_le_bytes([xlen[0], xlen[1]]) as usize;
    if bytes.len() < at {
      return Ok(None);
    }
  }
  Ok(Some(at))
}

/// The `br` content coding's decoder (RFC 7932): the steps of `Codec`, each
/// piece at most `OUTPUT_CHUNK_BYTES`, so a tiny body that decodes to
/// gigabytes stays a piece ahead of its reader. The decoder takes the
/// standard's window only (at most 16 MiB, the bound of its ring buffer),
/// not the large-window variant. As the browsers do (Chromium's
/// `BrotliSourceStream`), bytes after the end of the stream are ignored.
/// Corrupt input, and input cut short at `Finish`, fail the step; a failed
/// decoder is not stepped again.
#[cfg(feature = "http")]
pub struct BrotliDecoder {
  state: Box<BrotliState>,
  /// Input not yet consumed: a step stops at `OUTPUT_CHUNK_BYTES` of output.
  input: Vec<u8>,
  /// `Finish` was stepped: the input must have ended the stream.
  finishing: bool,
  /// Another step would produce output without more input.
  pending: bool,
  /// The stream ended; what follows is ignored.
  done: bool,
}

#[cfg(feature = "http")]
type BrotliState = brotli_decompressor::BrotliState<
  brotli_decompressor::StandardAlloc,
  brotli_decompressor::StandardAlloc,
  brotli_decompressor::StandardAlloc,
>;

#[cfg(feature = "http")]
impl Default for BrotliDecoder {
  fn default() -> BrotliDecoder {
    BrotliDecoder::new()
  }
}

#[cfg(feature = "http")]
impl BrotliDecoder {
  pub fn new() -> BrotliDecoder {
    use brotli_decompressor::StandardAlloc;
    // `new_strict`: RFC 7932's window bits only; `new` would also take a
    // large-window stream, whose window (up to 1 GiB) the coding has not.
    let state = BrotliState::new_strict(StandardAlloc::default(), StandardAlloc::default(), StandardAlloc::default());
    BrotliDecoder { state: Box::new(state), input: Vec::new(), finishing: false, pending: false, done: false }
  }

  /// Whether another step would produce output for what the decoder
  /// already holds.
  pub fn pending(&self) -> bool {
    self.pending
  }

  /// Whether the stream has ended: whatever input comes after is ignored,
  /// so its reader can stop reading.
  pub fn ended(&self) -> bool {
    self.done
  }

  /// One step, as `Codec::step`: take `step`, then produce the next piece
  /// of output, at most `OUTPUT_CHUNK_BYTES`.
  pub fn step(&mut self, step: Step) -> Result<Vec<u8>, String> {
    use brotli_decompressor::{BrotliDecompressStream, BrotliResult};
    match step {
      Step::Push(bytes) if self.done => drop(bytes),
      Step::Push(bytes) if self.input.is_empty() => self.input = bytes,
      Step::Push(bytes) => self.input.extend_from_slice(&bytes),
      Step::Next => {}
      Step::Finish => self.finishing = true,
    }
    self.pending = false;
    if self.done {
      return Ok(Vec::new());
    }
    let mut out = vec![0u8; OUTPUT_CHUNK_BYTES];
    let mut available_in = self.input.len();
    let mut input_offset = 0;
    let mut available_out = out.len();
    let mut output_offset = 0;
    let mut total_out = 0;
    let result = BrotliDecompressStream(
      &mut available_in,
      &mut input_offset,
      &self.input,
      &mut available_out,
      &mut output_offset,
      &mut out,
      &mut total_out,
      &mut self.state,
    );
    out.truncate(output_offset);
    self.input.drain(..input_offset);
    match result {
      BrotliResult::ResultSuccess => {
        // Bytes after the end of the stream: ignored, as the browsers do.
        self.input = Vec::new();
        self.done = true;
      }
      // The piece filled up: more comes without new input.
      BrotliResult::NeedsMoreOutput => self.pending = true,
      BrotliResult::NeedsMoreInput if self.finishing => return Err("the br data is cut short".to_string()),
      BrotliResult::NeedsMoreInput => {}
      BrotliResult::ResultFailure => {
        return Err(format!("the br data is corrupt ({:?})", self.state.error_code));
      }
    }
    Ok(out)
  }
}
