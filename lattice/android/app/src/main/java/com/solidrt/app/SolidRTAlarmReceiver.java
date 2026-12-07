package com.solidrt.app;

// The receiver of the OS's own broadcasts: the app's alarms
// (SolidRTContext.ACTION_ALARM, from its own PendingIntents), the boot
// (BOOT_COMPLETED, to re-arm what AlarmManager forgot) and the exact-alarm
// permission change. SolidRTReceiver's body, with another declaration:
// SolidRTReceiver demands android.permission.DUMP of its sender, and a
// broadcast sent from a PendingIntent is checked against the app that made
// it, which never holds DUMP. This one is not exported: the system's
// broadcasts and the app's own PendingIntents reach it, nothing else does.
public class SolidRTAlarmReceiver extends SolidRTReceiver {
}
