package com.solidrt.app;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.RingtoneManager;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.util.Log;

// Notifications (ore notify.rs, notify/android.rs; SolidRTContext's notify*
// methods forward here): NotificationManager with the application context,
// so a windowless process posts too. One channel per kind and sound, made
// on first use (a channel's importance and sound are fixed once made). A
// notification is posted with its id as the tag, so a second post of the
// same id updates it in place and a cancel finds it. Its body and an
// action with `opens` start MainActivity with ACTION_NOTIFY; any other
// action is a broadcast to SolidRTWakeReceiver with ACTION_NOTIFY. Both
// carry the id and the action as extras and a data URI of the two (so
// two taps of one request code stay two PendingIntents: Intent.filterEquals
// compares the data). Nothing here throws into native.
final class SolidRTNotify {
    private static final String TAG = "SolidRT";

    // The action of a tap: the activity's intent and the wake receiver's
    // broadcast (lattice wake.rs, ACTION_NOTIFY).
    static final String ACTION_NOTIFY = "com.solidrt.app.NOTIFY";
    private static final String NOTIFY_URI_SCHEME = "solidrt-notify";
    private static final String FULL_SCREEN_URI_SCHEME = "solidrt-notify-full-screen";
    // The channel ids: <prefix><kind>.<sound>, the names ore's Kind and
    // Sound use (notify/store.rs).
    private static final String CHANNEL_PREFIX = "solidrt.";
    // The extras of a tap (lattice wake.rs, classify): the notification's
    // id, the action's id (absent for the body), and whether the activity
    // shows over the lock screen (the alarm's full-screen presentation).
    static final String EXTRA_ID = "id";
    static final String EXTRA_ACTION = "action";
    static final String EXTRA_FULL_SCREEN = "full-screen";
    // The activity a body tap starts: the manifest's launch contract,
    // the same class name in every flavor and every packed app.
    private static final String MAIN_ACTIVITY = "com.solidrt.app.MainActivity";

    // ore's Kind and Sound numbers (notify/android.rs, the KIND_* and
    // SOUND_* constants there), and what post() answers (POSTED,
    // NOT_ALLOWED, FAILED there).
    private static final int KIND_NOTIFICATION = 0;
    private static final int KIND_ALARM = 1;
    private static final int SOUND_DEFAULT = 0;
    private static final int SOUND_ALARM = 1;
    private static final int SOUND_NONE = 2;
    static final int POSTED = 0;
    static final int NOT_ALLOWED = 1;
    static final int FAILED = 2;

    // The one notification per tag: the id is the tag, this the number.
    private static final int NOTIFICATION_NUMBER = 0;

    private SolidRTNotify() {
    }

    // Whether the user lets this app post notifications (the app's switch,
    // and from Android 13 the POST_NOTIFICATIONS grant).
    static boolean enabled(Context context) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        return manager != null && manager.areNotificationsEnabled();
    }

    // Whether POST_NOTIFICATIONS is a runtime permission here (Android 13
    // and later).
    static boolean isRuntimePermission() {
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU;
    }

    // Whether a notification may show its full-screen intent over the lock
    // screen: the user's switch from Android 14, the declaration from
    // Android 10, always below.
    static boolean canUseFullScreen(Context context) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            NotificationManager manager = context.getSystemService(NotificationManager.class);
            return manager != null && manager.canUseFullScreenIntent();
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            return context.checkSelfPermission(Manifest.permission.USE_FULL_SCREEN_INTENT) == PackageManager.PERMISSION_GRANTED;
        }
        return true;
    }

    // Start the settings screen where the user allows full-screen
    // notifications for this app. False when it cannot start (or below
    // Android 14, where there is nothing to ask). No resolveActivity check,
    // as for the exact wake's screen (SolidRTContext.wakeRequestExact).
    static boolean requestFullScreen(Activity activity) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            return false;
        }
        Intent intent = new Intent(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT, Uri.fromParts("package", activity.getPackageName(), null));
        try {
            activity.startActivity(intent);
            return true;
        } catch (ActivityNotFoundException e) {
            Log.w(TAG, "No full-screen notification settings screen: " + e);
            return false;
        } catch (Exception e) {
            Log.w(TAG, "Cannot open the full-screen notification settings: " + e);
            return false;
        }
    }

    // Post the notification `id`, replacing the one shown with the same id:
    // on the channel of `kind` and `sound`, with the actions (three parallel
    // arrays), and as the alarm's full-screen presentation when
    // `fullScreen`. NOT_ALLOWED when the user turned notifications off for
    // the app (Android would drop the post silently), FAILED on any other
    // failure (logged).
    static int post(Context context, String id, String title, String body, int sound, int kind, boolean fullScreen,
            String[] actionIds, String[] actionLabels, boolean[] actionOpens) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) {
            return FAILED;
        }
        if (!manager.areNotificationsEnabled()) {
            return NOT_ALLOWED;
        }
        try {
            Notification.Builder builder = new Notification.Builder(context, channel(context, manager, kind, sound))
                    .setSmallIcon(context.getApplicationInfo().icon)
                    .setContentTitle(title)
                    .setContentText(body)
                    .setContentIntent(tapIntent(context, id, null, true, false))
                    .setAutoCancel(true);
            for (int i = 0; i < actionIds.length; i++) {
                PendingIntent pending = tapIntent(context, id, actionIds[i], actionOpens[i], false);
                builder.addAction(new Notification.Action.Builder((Icon) null, actionLabels[i], pending).build());
            }
            if (fullScreen) {
                builder.setCategory(Notification.CATEGORY_ALARM)
                        .setFullScreenIntent(tapIntent(context, id, null, true, true), true);
            }
            manager.notify(id, NOTIFICATION_NUMBER, builder.build());
            return POSTED;
        } catch (SecurityException e) {
            Log.w(TAG, "Notification " + id + " not allowed: " + e);
            return NOT_ALLOWED;
        } catch (Exception e) {
            Log.w(TAG, "Cannot post notification " + id + ": " + e);
            return FAILED;
        }
    }

    // Take the notification `id` down, if shown.
    static void cancel(Context context, String id) {
        NotificationManager manager = context.getSystemService(NotificationManager.class);
        if (manager == null) {
            return;
        }
        try {
            manager.cancel(id, NOTIFICATION_NUMBER);
        } catch (Exception e) {
            Log.w(TAG, "Cannot cancel notification " + id + ": " + e);
        }
    }

    // What the alarm clock shows when the user taps its time in the
    // status bar (AlarmManager.AlarmClockInfo): the notification's body tap.
    static PendingIntent showIntent(Context context, String id) {
        return tapIntent(context, id, null, true, false);
    }

    // The channel of `kind` and `sound`, made on first use: the alarm kind
    // at high importance on the alarm stream (through silent mode), the
    // notification kind at default importance (low when silent).
    private static String channel(Context context, NotificationManager manager, int kind, int sound) {
        String kindName = kind == KIND_ALARM ? "alarm" : "notification";
        String soundName = sound == SOUND_ALARM ? "alarm" : sound == SOUND_NONE ? "none" : "default";
        String id = CHANNEL_PREFIX + kindName + "." + soundName;
        if (manager.getNotificationChannel(id) != null) {
            return id;
        }
        int importance = kind == KIND_ALARM
                ? NotificationManager.IMPORTANCE_HIGH
                : sound == SOUND_NONE ? NotificationManager.IMPORTANCE_LOW : NotificationManager.IMPORTANCE_DEFAULT;
        NotificationChannel channel = new NotificationChannel(id, channelName(kind, sound), importance);
        if (sound == SOUND_NONE) {
            channel.setSound(null, null);
        } else {
            Uri uri = RingtoneManager.getDefaultUri(sound == SOUND_ALARM ? RingtoneManager.TYPE_ALARM : RingtoneManager.TYPE_NOTIFICATION);
            AudioAttributes attributes = new AudioAttributes.Builder()
                    .setUsage(kind == KIND_ALARM ? AudioAttributes.USAGE_ALARM : AudioAttributes.USAGE_NOTIFICATION)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                    .build();
            channel.setSound(uri, attributes);
        }
        manager.createNotificationChannel(channel);
        return id;
    }

    // What the system settings list the channel as.
    private static String channelName(int kind, int sound) {
        String name = kind == KIND_ALARM ? "Alarms" : "Notifications";
        if (sound == SOUND_NONE) {
            return name + " (silent)";
        }
        if (kind == KIND_ALARM && sound == SOUND_DEFAULT) {
            return name + " (notification sound)";
        }
        if (kind == KIND_NOTIFICATION && sound == SOUND_ALARM) {
            return name + " (alarm sound)";
        }
        return name;
    }

    // The PendingIntent of a tap on `id`'s body (`action` null) or on an
    // action: the activity when it `opens`, else the wake receiver.
    private static PendingIntent tapIntent(Context context, String id, String action, boolean opens, boolean fullScreen) {
        String key = "notify:" + id + (action == null ? "" : "#" + action) + (fullScreen ? "#" + EXTRA_FULL_SCREEN : "");
        int requestCode = SolidRTContext.requestCode(key);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        if (opens) {
            return PendingIntent.getActivity(context, requestCode, activityIntent(context, id, action, fullScreen), flags);
        }
        Intent intent = new Intent(ACTION_NOTIFY)
                .setClass(context, SolidRTWakeReceiver.class)
                .setData(tapUri(id, action, false))
                .putExtra(EXTRA_ID, id)
                .putExtra(EXTRA_ACTION, action);
        return PendingIntent.getBroadcast(context, requestCode, intent, flags);
    }

    private static Intent activityIntent(Context context, String id, String action, boolean fullScreen) {
        Intent intent = new Intent(ACTION_NOTIFY)
                .setComponent(new ComponentName(context, MAIN_ACTIVITY))
                .setData(tapUri(id, action, fullScreen))
                .putExtra(EXTRA_ID, id)
                .putExtra(EXTRA_ACTION, action)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (fullScreen) {
            intent.putExtra(EXTRA_FULL_SCREEN, true);
        }
        return intent;
    }

    // solidrt-notify:<id>#<action>, no fragment for the body; the
    // full-screen presentation has a scheme of its own, so it stays apart
    // from the body's tap.
    private static Uri tapUri(String id, String action, boolean fullScreen) {
        return Uri.fromParts(fullScreen ? FULL_SCREEN_URI_SCHEME : NOTIFY_URI_SCHEME, id, action);
    }

    // Whether `intent` is a tap (ACTION_NOTIFY).
    static boolean isTap(Intent intent) {
        return intent != null && ACTION_NOTIFY.equals(intent.getAction());
    }
}
