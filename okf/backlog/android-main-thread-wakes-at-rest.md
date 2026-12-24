---
title: An Android app at rest wakes its main Java thread 50 times a second
description: With a packed app's window open and nothing moving, the activity's main Java thread wakes about 50 times a second on the tablet, beside the pump and the UI thread; the log has a sensor line for the accelerometer at a 20 ms rate, which may be the source; find what wakes it and whether an app that uses no sensor needs it.
created: 2026-12-24
---

# An Android app at rest wakes its main Java thread 50 times a second

Seen on 2026-12-24 on the SM-T500 (Android 12), with a packed copy of the
wake example open and at rest, no pad, 60 Hz, no frames drawn: the
process's main thread (`SDLActivity`) had 670 run slices in 13.4 s, about
50 a second, and 2.5% of a core in an earlier read. The pump thread
(55 a second) and the UI thread (the idle Tick) are known and are not
this. On the TV (Android 8) the main Java thread wakes 0 times a second
in the same state.

## A lead, not checked

The tablet's log has, at the app's start, a line for the accelerometer
registered at a 20000 microsecond rate
(`registerListener ... bmi26x Accelerometer Non-wakeup, 20000`). 20 ms is
50 Hz. SDL's activity registers sensors; the runtime uses none of them
for an app that asks for none. The TV has no accelerometer.

## Done looks like

- What wakes the thread is named, with a read that shows it (the thread's
  wake rate with the source on and off).
- If it is a sensor listener nothing reads, it is not registered, or only
  while an app uses the sensor, and the main thread is at 0 wakes a
  second at rest on the tablet.
- The read is in this item's findings, before and after.

## Why it is not part of the pump item

It was seen while measuring
[pump-wait-and-pad-sampling](../done/pump-wait-and-pad-sampling.md). It
is another thread and another mechanism (a listener in the Java
activity), and it needs its own investigation.
