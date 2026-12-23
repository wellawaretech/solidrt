---
title: Six flux plugins hold logic that belongs to the crate they marshal
description: The camera plugin runs the scanner thread and two poll loops, the spatial plugin decides to unbind an emitter on a failed write, the font plugin chunks requests and orders their landing, the standards layer implements a PRNG, the serve plugin decides routing and the 405 answer, and the isolate plugin holds the call pump's state machine; move each rule to forge or alloy and leave the plugin the marshalling.
created: 2026-12-23
---

# Six flux plugins hold logic that belongs to the crate they marshal

From the flux review of 2026-12-10 in [okf/review/](../review/flux.md):
"Layering and style" (six cases it calls borderline) and recommendation
12. Filed by the triage of 2026-12-23; no item covered them, and none has
changed shape since the review. The rule: CLAUDE.md, "Plugins ... should
be thin FFI layers", and GUARDRAILS section 2, "Each crate holds only its
own concern".

## Findings

1. **Camera** (`flux/src/alloy_plugins/camera.rs`): `spawn_scanner` starts
   the `sol-qr` thread and runs the frame poll loop, and the open path
   polls for the pending state. The thread loop belongs with the camera
   pump, the plugin holding a handle. The polling alone is a line in
   okf/tiny.md ("camera open polling"); do both together.
   [camera-frame-tap](camera-frame-tap.md) reshapes the same code: plan the
   two as one change.
2. **Spatial** (`alloy_plugins/spatial.rs`, `flush_spatial`): applies the
   spatial core's emitter writes to the mixer and unbinds on a failure.
   The two halves meet on a value as they should; the unbind policy is
   domain logic.
3. **Font** (`alloy_plugins/font.rs`): request chunking, per-request
   landing and settle order ("cells land per request") are policy.
4. **Random** (`standards_plugins/random.rs`): a PRNG (xorshift64* over
   splitmix64) written in the standards layer. `forge/src/random.rs` now
   exists for the crypto source; the seeded generator belongs beside it.
5. **Serve** (`forge_plugins/serve.rs`): static-route serving, the 405
   with `Allow`, and "a string return is a 200 text reply". The last is
   the JS shape of a reply and stays; the routing table is forge's.
6. **Isolate** (`forge_plugins/isolate.rs`, about 1100 lines against
   forge's 217): the call pump's state machine is the protocol's parent
   half. forge can own it, with the settle as the one thing the plugin
   supplies.

## Done looks like

- Each rule sits in the owning crate with a unit test there that needs no
  engine.
- Each plugin converts arguments and results and forwards.
- The isolate plugin shrinks to the marshalling and the settle; forge's
  isolate module holds the protocol's two halves.
- No behaviour change: the existing `.test.ts` files pass unchanged.
