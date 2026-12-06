//! Pins the QR decoder's tolerance on camera-realistic frames, so a future
//! decoder upgrade (or swap) cannot silently regress scanning. rxing replaced
//! rqrr precisely because rqrr failed the camera-like fixture; the camera
//! pump's scan path (crate::camera) feeds `decode_qr` the same kind of luma
//! buffer used here.
//!
//! Fixtures are raw 8-bit luma, generated with qrencode + ImageMagick:
//! - data/qr_clean.gray: 232x232, clean render
//! - data/qr_camera.gray: 640x480, 240px code on a grey background, blur + noise

use crate::barcode::decode_qr;

const PAYLOAD: &str = "192.168.1.23:15194";
const QR_CLEAN: &[u8] = include_bytes!("data/qr_clean.gray");
const QR_CAMERA: &[u8] = include_bytes!("data/qr_camera.gray");

#[test]
fn decodes_clean_qr() {
  assert_eq!(decode_qr(QR_CLEAN, 232, 232).as_deref(), Some(PAYLOAD));
}

#[test]
fn decodes_camera_like_qr() {
  assert_eq!(decode_qr(QR_CAMERA, 640, 480).as_deref(), Some(PAYLOAD));
}
