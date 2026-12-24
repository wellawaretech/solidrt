---
title: lattice's wake tests race on the process-wide windowless stop
description: Two tests in lattice/src/tests/wake.rs set and clear the process-wide windowless stop across a gap in which they hold no lease, so another test that takes the lease in that gap changes the flag under them; seen as one failure in four runs of the suite. Every test that takes the lease, or runs the windowless host, needs one test lock above it.
created: 2026-12-23
---

# lattice's wake tests race on the process-wide windowless stop

Seen on 2026-12-23: `cargo test -p lattice --features go` failed once in
four runs at `lattice/src/tests/wake.rs:76`
(`the_windowless_stop_holds_until_a_gui_host_takes_the_lease`, "assertion
failed: wake::windowless_stopped()"), and passed alone.

## Why

The tests rely on the platform lease to keep them apart ("each test holds
it for its whole run"). That test drops the lease between its steps, on
purpose: it checks that a run queued behind a stopped one still sees the
stop. In the gap another test runs. A GUI lease clears the stop
(`wake::lease`), and `a_stop_released_without_a_gui_lease_lets_windowless_runs_proceed`
releases it, so the second step reads a flag another test wrote. The
reverse holds too: a test that runs the windowless host
(`lattice/src/tests/windowless.rs`) while the stop is set ends its run at
once.

## Done looks like

- One test lock above the lease: every test that takes the lease (19 in
  `tests/wake.rs`, 4 in `tests/windowless.rs`) or runs the windowless host
  holds it for its whole body, the gapped test across its three leases.
- The suite passes 50 runs in a row.

Not folded into the item that found it
(okf/done/platform-cfg-remainder-outside-ore.md): it is test isolation in
the wake registry, and the fix touches every test of two files.
