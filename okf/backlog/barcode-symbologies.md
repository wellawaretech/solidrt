---
title: Barcodes beyond QR - the retail and 2D symbologies, and generating a code
description: forge's barcode module asks its decoder for QR codes only and has no encoder, so an app cannot scan a product's EAN, a ticket's PDF417 or Aztec code or a DataMatrix label, and cannot show a QR code of its own without shipping an encoder in JavaScript.
created: 2026-12-23
---

# Barcodes beyond QR - the retail and 2D symbologies, and generating a code

From the forge review of 2026-12-10 in [okf/review/](../review/forge.md):
Missing 11. Filed by the triage of 2026-12-23.

## Problem

`forge/src/barcode.rs` passes `BarcodeFormat::QR_CODE` to the detector and
filters the results to it. The library behind it decodes the ZXing set.
Nothing generates a code.

## Prior art

The web's Barcode Detection API: `new BarcodeDetector({ formats })`,
`BarcodeDetector.getSupportedFormats()`, and results with `format`,
`rawValue`, `boundingBox` and `cornerPoints`. Its format names (`qr_code`,
`ean_13`, `code_128`, `data_matrix`, `pdf417`, `aztec`, ...) are the names
to keep. ML Kit and AVFoundation offer the same set natively.

## What it involves

- A `formats` option with the standard's names; the default stays QR
  alone, so today's scan cost does not change unasked (each added format
  costs decode time per frame: measure it on the low-end device and
  document it).
- `getSupportedFormats()` as the observable.
- Generation: QR first (a module matrix out, drawn by the app or as a
  texture), since that is what apps show.
- The decoder is one of the crates
  [single-publisher-dependencies](single-publisher-dependencies.md) asks
  about: settle that before widening its use.

## Done looks like

- A scan with `formats` answers each listed symbology from a test image
  set, with the standard's result shape.
- The per-frame decode time per format on the release build, recorded.
- A QR code generated from a string round-trips through the decoder.
