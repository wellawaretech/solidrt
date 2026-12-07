---
title: "flux:notify: what the OS shows the user"
description: "Local notifications at a time, the user-facing alarm clock (AlarmKit on iOS 26, the alarm-clock API with a full-screen notification on Android), displayed push, with the permission, channels, sounds and actions, and the hand-off to flux:wake when the user acts. The other half of the split made 2026-12-07: flux:wake is the OS running the app's code, flux:notify is the OS presenting something to the person."
created: 2026-12-07
---

# flux:notify: what the OS shows the user

The split, decided 2026-12-07 while building scheduled wakes
(okf/plans/scheduled-wakes.md): two modules, cut along what the OS does.
`flux:wake` is "the OS runs your code" (time, push, sync, boot: one `wake`
event, one background entry, one pending queue). `flux:notify` is "the OS
shows something to the person": a notification, a user-facing alarm, a
displayed push. Here the app's code does not run at the moment; the OS
presents, and the app learns what the person did. The word "alarm" is
reserved for this module; a timed run of the app's code is a scheduled
wake.

## Why it is its own module

A scheduled notification and a scheduled wake take nearly the same
arguments and mean the opposite: one shows, one runs. Side by side in one
module they invite the confusion that renamed the wake facility. Apart,
each contract is one sentence. The two meet in one place: when the person
acts on a notification, the app gets a `wake` (reason `notify`, with the
notification's id and the action) or a launch link, which is `flux:wake`'s
and okf/backlog/deep-links.md's territory.

## The contract, kept small

```ts
import { notify, cancelNotification, notifications } from "flux:notify"
await notify("reminder", { title, body, at, every, sound, actions, kind: "alarm" })
```

- A notification has an app-chosen `id` (a second call replaces), `title`,
  `body`, an optional time `at` (epoch ms; absent means now) and repeat
  `every`, an optional `sound`, optional `actions` (id and label), and a
  `kind`: `"notification"` (default) or `"alarm"`.
- `kind: "alarm"` is the alarm clock: the OS presents it full screen on
  the lock screen with the alarm sound, breaking through silent mode and
  Focus, with snooze and stop. It rings with the app killed. The record
  reports what the platform gave (`kind` as presented, see below), as the
  wake record reports `exact`.
- When the person taps the notification or one of its actions, the app is
  woken or launched with `{ reason: "notify", id, action }`: the
  background entry gets it as a `wake`, a window as the launch payload or
  a `wake` notification, the same paths scheduled wakes use.
- `Flux.availability("notify")`; the permission `notify` (the OS prompt),
  and `alarm` for the alarm-clock kind where the OS gates it.
- The window may show nothing itself: a notification posted while the
  app's window is in front still shows, unless the app asks `quiet: true`.

## Platforms

- **Android.** `NotificationManager` with a channel per `sound`/kind, the
  `POST_NOTIFICATIONS` runtime permission (Android 13), a `PendingIntent`
  back into the app with the id and action. `kind: "alarm"`:
  `AlarmManager.setAlarmClock` with `USE_EXACT_ALARM` (alarm-clock apps,
  Play policy restricted) or the `exact-wake` grant, a full-screen intent
  notification on the alarm channel (`USE_FULL_SCREEN_INTENT`, Android 14
  gates it to alarm and call apps) with the alarm audio stream, and the
  app's own activity for the ringing screen where no system one exists.
  The timed delivery of a plain notification is a scheduled wake that
  posts the notification, so it shares `flux:wake`'s receiver and queue.
- **iOS.** `UNUserNotificationCenter` for notifications (a calendar or
  interval trigger fires at the second; sound at most 30 s; critical
  alerts need Apple's entitlement). `kind: "alarm"`: AlarmKit (iOS 26):
  the system presents the alarm with its own sound and buttons, with the
  app killed; the person grants an alarm permission once; the app learns
  the outcome through its intent. Below iOS 26 the alarm kind degrades to
  a notification chain and the record says `kind: "notification"`.
- **Desktop.** Linux: the `org.freedesktop.Notifications` D-Bus interface
  (actions supported). Windows: WinRT toast notifications, with the
  app's AUMID. macOS: `UNUserNotificationCenter` from a bundle. No desktop
  has an alarm clock for third-party apps; the kind degrades to a
  notification with the sound, while the process runs (the scheduled
  wake's desktop rule). All of it in ore, one facility.

## Done looks like

- A packed app posts a notification with an action; the person taps it;
  the app, killed, starts with the `notify` wake carrying id and action.
- A notification set for a time shows at that time with the app killed,
  on Android and iOS.
- `kind: "alarm"` rings through silent mode on an Android with the grant
  and on an iOS 26; the record reports the kind the platform gave.
- The design doc's test-set rows "Local notifications" and the alarm-clock
  half of "Scheduled wakes" point here; push's displayed half reuses it.
