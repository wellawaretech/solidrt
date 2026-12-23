//! No codec facility behind `video_codec` on this platform: the predicates
//! are false, every constructor answers `Unsupported`, and the codec types
//! are uninhabited, so nothing past a constructor can run.

use std::convert::Infallible;
use std::marker::PhantomData;
use std::time::Duration;

use super::{CodecError, DecodeTarget, EncoderConfig, Packet, Planes, VideoCodec};

const NO_CODEC: &str = "video codec: not on this platform";

pub(super) fn decoder_supported() -> bool {
  false
}

pub(super) fn encoder_supported() -> bool {
  false
}

pub(super) fn has_encoder(_codec: VideoCodec) -> bool {
  false
}

pub(super) struct Decoder(Infallible);

impl Decoder {
  pub(super) fn open(
    _codec: VideoCodec,
    _width: u32,
    _height: u32,
    _target: DecodeTarget,
  ) -> Result<Decoder, CodecError> {
    Err(CodecError::unsupported(NO_CODEC))
  }

  pub(super) fn input(&self, _wait: Duration) -> Result<Option<Input<'_>>, CodecError> {
    match self.0 {}
  }

  pub(super) fn output(&self, _wait: Duration) -> Result<Option<Output<'_>>, CodecError> {
    match self.0 {}
  }

  pub(super) fn flush(&self) -> Result<(), CodecError> {
    match self.0 {}
  }
}

pub(super) struct Input<'d>(Infallible, PhantomData<&'d ()>);

impl Input<'_> {
  pub(super) fn capacity(&self) -> usize {
    match self.0 {}
  }

  pub(super) fn queue(self, _data: &[u8], _pts_us: i64) -> Result<(), CodecError> {
    match self.0 {}
  }

  pub(super) fn end(self) -> Result<(), CodecError> {
    match self.0 {}
  }
}

pub(super) struct Output<'d>(Infallible, PhantomData<&'d ()>);

impl Output<'_> {
  pub(super) fn pts_us(&self) -> i64 {
    match self.0 {}
  }

  pub(super) fn end_of_stream(&self) -> bool {
    match self.0 {}
  }

  pub(super) fn has_picture(&self) -> bool {
    match self.0 {}
  }

  pub(super) fn planes(&self) -> Result<Planes<'_>, CodecError> {
    match self.0 {}
  }

  pub(super) fn release_at(self, _at_ns: i64) -> Result<(), CodecError> {
    match self.0 {}
  }

  pub(super) fn discard(self) -> Result<(), CodecError> {
    match self.0 {}
  }
}

pub(super) struct Encoder(Infallible);

impl Encoder {
  pub(super) fn open(_codec: VideoCodec, _config: &EncoderConfig) -> Result<Encoder, CodecError> {
    Err(CodecError::unsupported(NO_CODEC))
  }

  pub(super) fn encode(
    &mut self,
    _i420: &[u8],
    _pts_us: i64,
    _force_keyframe: bool,
    _out: &mut dyn FnMut(Packet<'_>),
  ) -> Result<(), CodecError> {
    match self.0 {}
  }

  pub(super) fn flush(&mut self, _out: &mut dyn FnMut(Packet<'_>)) -> Result<(), CodecError> {
    match self.0 {}
  }

  pub(super) fn set_bitrate(&mut self, _bitrate_bps: u32) -> Result<(), CodecError> {
    match self.0 {}
  }
}
