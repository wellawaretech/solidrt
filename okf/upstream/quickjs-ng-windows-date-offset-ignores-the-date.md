---
title: quickjs-ng uses the current UTC offset for every date on Windows
description: On Windows, QuickJS computes the local offset of a Date from GetTimeZoneInformation, which answers for the present moment only, so a date in the other half of the daylight saving year reads one hour off in getHours, toString and the local-time constructor; on every platform the offset of an instant before 1970 is read at the second after it, so in the second before a change the offset is the one after the change.
project: quickjs-ng (github.com/quickjs-ng/quickjs)
versions: quickjs-ng 0.18.0 as vendored by rquickjs-sys 0.15.0 (our pin); the OS fallback unchanged in 0.19.0 (read 2026-12-25), which adds an embedder callback for the offset
status: unfiled
link:
created: 2026-12-22
---

# quickjs-ng: the local offset ignores the date on Windows

Read in the source on 2026-12-22 (`quickjs.c`, `getTimezoneOffset`), not
run on a Windows machine.

`getTimezoneOffset(int64_t time)` is what every local-time method of
`Date` stands on. On POSIX it calls `localtime_r` on the given time and
returns `tm_gmtoff`, so the offset is the zone's offset at that date. On
Windows it does not use its argument:

```c
r = GetTimeZoneInformation(&t);
if (r == TIME_ZONE_ID_DAYLIGHT)
     return (int)(t.Bias + t.DaylightBias);
return (int)t.Bias;
```

`GetTimeZoneInformation` reports whether daylight saving time is in
effect now. A date in July, read in January in a zone with daylight
saving time, gets the winter offset.

## What it breaks for us

`Intl.DateTimeFormat`'s default zone ([intl-en-us](../done/intl-en-us.md))
takes its offsets from the same call (`ore::timezone::local_offset_at`
reads `GetTimeZoneInformation` as `getTimezoneOffset` does), so
`new Intl.DateTimeFormat().format(d)` and `d.getHours()` agree on Windows
too, and both are off by the daylight saving shift for a date in the
other half of the year. The default zone's name is therefore checked
against its rules at the present moment only on Windows (elsewhere also
half a year either side), the one instant where `Date` is right. A fix
here fixes both.

On every platform `getTimezoneOffset` takes the offset in whole minutes
toward zero (`-tm_gmtoff / 60`): a zone file's offset with seconds (local
mean time, before about 1900) loses its seconds. The default zone of
`Intl` truncates the same way, to agree with `Date`; a named `timeZone`
option keeps the seconds (jiff's rules).

## Also: before 1970, the second after

`getTimezoneOffset` turns milliseconds into seconds with `time /= 1000`,
which truncates toward zero, so an instant before 1970 is read at the
second after it. In the second before a change the offset is the one
after the change: `TZ=America/New_York`,
`new Date(Date.UTC(1969, 3, 27, 7) - 500).getHours()` is 2 (02:59:59.5
EDT), where the instant is 01:59:59.5 EST. Seen in the source, run on
Linux. Intl's default zone reads its offset with the same truncation
(`forge::intl::zone::local_offset`), so the two agree there too; a named
`timeZone` of the same zone gives the true offset. A fix is
`floor`-division (`time = floor(time / 1000)`).

## What a fix looks like

The offset at the given time: `GetTimeZoneInformationForYear` with
`SystemTimeToTzSpecificLocalTimeEx`, or the dynamic time zone functions.
Before anything is reported upstream, read the project's contribution
policy (GUARDRAILS.md section 7).

## Upstream, 2026-12-25

quickjs-ng 0.19.0 (2026-12-23) keeps both faults in its OS fallback
(`os_timezone_offset`: `GetTimeZoneInformation` on Windows, `time /= 1000`
elsewhere), but it adds a way around them: #2040 ("Let the embedder supply
the clock and time zone") puts a `timezone_offset` callback in
`JSRuntimeOptions`, `int (void *opaque, int64_t time)` with the time in
milliseconds since 1970 and the result in minutes west of UTC, as
`getTimezoneOffset` answers. With it, flux can answer from
`ore::timezone::local_offset_at`, flooring the milliseconds itself: that
fixes the Windows offset and the second before 1970 together, for `Date`
and for `Intl`'s default zone, and nothing needs reporting upstream.

It is not reachable yet: rquickjs 0.15.0, our pin and the newest release,
vendors quickjs-ng 0.18.0 and exposes no runtime options, and we do not
reach beneath rquickjs's safe API (CLAUDE.md "Dependencies"). The route is
an rquickjs release on quickjs-ng 0.19 with the option exposed.
