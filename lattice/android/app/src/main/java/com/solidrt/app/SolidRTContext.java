package com.solidrt.app;

import android.Manifest;
import android.app.Activity;
import android.app.AlarmManager;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.media.AudioAttributes;
import android.net.Uri;
import android.os.BatteryManager;
import android.os.Build;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;
import android.os.VibrationAttributes;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.os.VibratorManager;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.provider.Settings;
import android.util.Log;
import android.view.HapticFeedbackConstants;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;

import org.libsdl.app.SDL;

// The helpers native calls with the application context (ore android.rs,
// with_context): every one static, taking the Context first, so they work
// with no activity, in a windowless process (SolidRTWindowless) as under
// the activity. The content providers behind content:// URIs, the
// permission bits, the document picker's presence, haptic feedback, the
// battery, the app's files dir, the wakes and the notifications. What needs the activity itself (dialogs,
// the share sheet, the video plane) stays on SolidRTActivity.
public final class SolidRTContext {
    private static final String TAG = "SolidRT";

    private SolidRTContext() {
    }

    // Whether a document picker exists on this device, for ore's dialog
    // availability (ore dialog.rs, the CONTEXT_* constants there):
    // DIALOGS_UNAVAILABLE when nothing resolves the open intent, or only the
    // TV framework's stub package does (it answers every request with a
    // cancel, so it is no picker); DIALOGS_AVAILABLE when a picker resolves.
    private static final int DIALOGS_UNAVAILABLE = 0;
    private static final int DIALOGS_AVAILABLE = 1;
    private static final String TV_FRAMEWORK_STUBS = "com.google.android.tv.frameworkpackagestubs";

    public static int dialogsAvailable(Context context) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        ComponentName picker = intent.resolveActivity(context.getPackageManager());
        if (picker == null || TV_FRAMEWORK_STUBS.equals(picker.getPackageName())) {
            return DIALOGS_UNAVAILABLE;
        }
        return DIALOGS_AVAILABLE;
    }

    // The asked-before bit of a runtime permission, for ore's permission
    // states (ore permission.rs): Android answers "not granted, no
    // rationale" both before the first request and after a final denial,
    // so ore notes that it asked (true before a request or a camera open)
    // and clears the bit once the permission is granted (false). One
    // preferences file, keyed by the Android permission name
    // ("android.permission.CAMERA"). Called by native over JNI on any
    // thread.
    private static final String PERMISSION_PREFERENCES = "ore.permissions";

    public static boolean permissionAsked(Context context, String permission) {
        return context.getSharedPreferences(PERMISSION_PREFERENCES, Context.MODE_PRIVATE).getBoolean(permission, false);
    }

    public static void notePermissionAsked(Context context, String permission, boolean asked) {
        SharedPreferences.Editor editor = context.getSharedPreferences(PERMISSION_PREFERENCES, Context.MODE_PRIVATE).edit();
        if (asked) {
            editor.putBoolean(permission, true);
        } else {
            editor.remove(permission);
        }
        editor.apply();
    }

    // The battery for ore's power state (ore power.rs, the POWER_* constants
    // there): { state, percent }, from the ACTION_BATTERY_CHANGED sticky
    // intent, read with a null receiver (no registration is kept). SDL's own
    // query registers on the activity and aborts without one. Percent is
    // -1 when the platform does not say.
    private static final int POWER_UNKNOWN = 0;
    private static final int POWER_ON_BATTERY = 1;
    private static final int POWER_CHARGING = 2;
    private static final int POWER_CHARGED = 3;
    private static final int POWER_NO_BATTERY = 4;
    private static final int PERCENT_UNKNOWN = -1;
    private static final int PERCENT_FULL = 100;

    public static int[] powerInfo(Context context) {
        Intent battery = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (battery == null) {
            return new int[] { POWER_UNKNOWN, PERCENT_UNKNOWN };
        }
        int percent = PERCENT_UNKNOWN;
        int level = battery.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
        int scale = battery.getIntExtra(BatteryManager.EXTRA_SCALE, -1);
        if (level >= 0 && scale > 0) {
            percent = level * PERCENT_FULL / scale;
        }
        int state;
        if (!battery.getBooleanExtra(BatteryManager.EXTRA_PRESENT, true)) {
            state = POWER_NO_BATTERY;
        } else {
            switch (battery.getIntExtra(BatteryManager.EXTRA_STATUS, BatteryManager.BATTERY_STATUS_UNKNOWN)) {
                case BatteryManager.BATTERY_STATUS_CHARGING:
                    state = POWER_CHARGING;
                    break;
                case BatteryManager.BATTERY_STATUS_FULL:
                    state = POWER_CHARGED;
                    break;
                case BatteryManager.BATTERY_STATUS_DISCHARGING:
                case BatteryManager.BATTERY_STATUS_NOT_CHARGING:
                    state = POWER_ON_BATTERY;
                    break;
                default:
                    state = POWER_UNKNOWN;
                    break;
            }
        }
        return new int[] { state, percent };
    }

    // The app's internal files dir, as SDL's pref path reads it
    // (SDL_GetAndroidInternalStoragePath: getFilesDir().getCanonicalPath()),
    // so ore's pref path names the same folder SDL did. Null when it cannot
    // be read.
    public static String filesDir(Context context) {
        File dir = context.getFilesDir();
        if (dir == null) {
            return null;
        }
        try {
            return dir.getCanonicalPath();
        } catch (IOException e) {
            Log.w(TAG, "No canonical files dir: " + e);
            return null;
        }
    }

    // Scheduled wakes (ore wake.rs, wake/android.rs; Android calls them
    // alarms): AlarmManager with the application context, so a windowless
    // process arms too. The
    // PendingIntent targets SolidRTWakeReceiver (not exported; the app's
    // own PendingIntent reaches it) with ACTION_WAKE, the wake's id, at
    // and data as extras, a data URI of the id (so two ids of one request
    // code stay two PendingIntents: Intent.filterEquals compares the data)
    // and requestCode(id). The results of wakeSet are ore's (ARMED_EXACT,
    // ARMED_INEXACT, FAILED there). Nothing here throws into native.
    public static final String ACTION_WAKE = "com.solidrt.app.WAKE";
    private static final String WAKE_URI_SCHEME = "solidrt-wake";
    private static final int WAKE_ARMED_EXACT = 0;
    private static final int WAKE_ARMED_INEXACT = 1;
    private static final int WAKE_FAILED = 2;
    // The drain intent's request code: it carries no id, and its data URI
    // (none) keeps it apart from every wake's PendingIntent.
    private static final int WAKE_DRAIN_REQUEST_CODE = 0;
    // FNV-1a 32's offset basis and prime (ore wake/schedule.rs,
    // request_code): requestCode("a") is -468965076, requestCode("daily-sync")
    // 841927910, as ore's test asserts.
    private static final int FNV_OFFSET = 0x811c9dc5;
    private static final int FNV_PRIME = 0x01000193;
    private static final int BYTE_MASK = 0xff;
    // The id prefix of ore's internal wakes, a timed notification's
    // delivery (ore notify.rs, WAKE_PREFIX).
    private static final String NOTIFY_WAKE_PREFIX = "notify:";

    // Whether AlarmManager arms exact wakes for this app: always below
    // Android 12, else the user's switch for the app (Android calls
    // these alarms: "Alarms & reminders" in the settings).
    public static boolean wakeCanScheduleExact(Context context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return true;
        }
        AlarmManager manager = context.getSystemService(AlarmManager.class);
        return manager != null && manager.canScheduleExactAlarms();
    }

    // Start the settings screen where the user allows exact wakes for this
    // app. False when it cannot start (or below Android 12, where there is
    // nothing to ask). No resolveActivity check: package visibility (API
    // 30+) hides the settings app from it without a <queries> entry, while
    // startActivity reaches it; a missing screen throws instead.
    public static boolean wakeRequestExact(Activity activity) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return false;
        }
        Intent intent = new Intent(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.fromParts("package", activity.getPackageName(), null));
        try {
            activity.startActivity(intent);
            return true;
        } catch (ActivityNotFoundException e) {
            Log.w(TAG, "No exact wake settings screen: " + e);
            return false;
        } catch (Exception e) {
            Log.w(TAG, "Cannot open the exact wake settings: " + e);
            return false;
        }
    }

    // Arm the wake `id` at `at` (epoch ms, RTC_WAKEUP), replacing the one
    // armed for the same id: exact when asked and allowed, else inexact.
    // As the alarm clock when `alarmClock` (ore only asks it with exact):
    // the status bar's alarm icon shows its time, and a tap on that shows
    // the notification's body tap; a refusal falls through to the exact
    // and inexact branches.
    public static int wakeSet(Context context, String id, long at, String data, boolean exact, boolean alarmClock) {
        AlarmManager manager = context.getSystemService(AlarmManager.class);
        if (manager == null) {
            return WAKE_FAILED;
        }
        try {
            PendingIntent pending = PendingIntent.getBroadcast(context, requestCode(id), wakeIntent(context, id, at, data),
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            if (alarmClock && exact && wakeCanScheduleExact(context)) {
                try {
                    manager.setAlarmClock(new AlarmManager.AlarmClockInfo(at, alarmShowIntent(context, id)), pending);
                    return WAKE_ARMED_EXACT;
                } catch (SecurityException e) {
                    Log.w(TAG, "Alarm clock " + id + " refused, arming it as a wake: " + e);
                }
            }
            if (exact && wakeCanScheduleExact(context)) {
                try {
                    manager.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pending);
                    return WAKE_ARMED_EXACT;
                } catch (SecurityException e) {
                    Log.w(TAG, "Exact wake " + id + " refused, arming it inexact: " + e);
                }
            }
            manager.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pending);
            return WAKE_ARMED_INEXACT;
        } catch (Exception e) {
            Log.w(TAG, "Cannot arm wake " + id + ": " + e);
            return WAKE_FAILED;
        }
    }

    // Cancel the wake `id`, if armed.
    public static void wakeCancel(Context context, String id) {
        AlarmManager manager = context.getSystemService(AlarmManager.class);
        try {
            PendingIntent pending = PendingIntent.getBroadcast(context, requestCode(id), wakeIntent(context, id, 0, ""),
                    PendingIntent.FLAG_NO_CREATE | PendingIntent.FLAG_IMMUTABLE);
            if (pending == null) {
                return;
            }
            if (manager != null) {
                manager.cancel(pending);
            }
            pending.cancel();
        } catch (Exception e) {
            Log.w(TAG, "Cannot cancel wake " + id + ": " + e);
        }
    }

    // Ask for a wake run `delayMs` from now with no fire of its own: the
    // fires already wait natively, and the run drains them
    // (SolidRTWindowless.run, after a refusal).
    public static void wakeRedeliver(Context context, long delayMs) {
        AlarmManager manager = context.getSystemService(AlarmManager.class);
        if (manager == null) {
            Log.w(TAG, "No AlarmManager: the waiting scheduled fires go to the next run");
            return;
        }
        try {
            Intent intent = new Intent(ACTION_WAKE).setClass(context, SolidRTWakeReceiver.class);
            PendingIntent pending = PendingIntent.getBroadcast(context, WAKE_DRAIN_REQUEST_CODE, intent,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
            manager.set(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + delayMs, pending);
        } catch (Exception e) {
            Log.w(TAG, "Cannot ask for the wake redelivery: " + e);
        }
    }

    private static Intent wakeIntent(Context context, String id, long at, String data) {
        return new Intent(ACTION_WAKE)
                .setClass(context, SolidRTWakeReceiver.class)
                .setData(Uri.fromParts(WAKE_URI_SCHEME, id, null))
                .putExtra("id", id)
                .putExtra("at", at)
                .putExtra("data", data);
    }

    // What the status bar's alarm clock shows for the wake `id`: the
    // notification's body tap when the id has ore's internal prefix, else
    // the app's launch.
    private static PendingIntent alarmShowIntent(Context context, String id) {
        if (id.startsWith(NOTIFY_WAKE_PREFIX)) {
            return SolidRTNotify.showIntent(context, id.substring(NOTIFY_WAKE_PREFIX.length()));
        }
        Intent launch = context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        return launch == null ? null : PendingIntent.getActivity(context, requestCode(id), launch,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    // FNV-1a 32 over the id's UTF-8 bytes, the same as ore's request_code.
    static int requestCode(String id) {
        int hash = FNV_OFFSET;
        for (byte b : id.getBytes(StandardCharsets.UTF_8)) {
            hash ^= b & BYTE_MASK;
            hash *= FNV_PRIME;
        }
        return hash;
    }

    // Notifications (ore notify.rs, notify/android.rs; the notify and
    // alarm permissions, ore permission.rs): thin forwards, the bodies are
    // SolidRTNotify's. Native's one helper class stays this one.
    public static boolean notifyEnabled(Context context) {
        return SolidRTNotify.enabled(context);
    }

    public static boolean notifyIsRuntimePermission() {
        return SolidRTNotify.isRuntimePermission();
    }

    public static boolean notifyCanUseFullScreen(Context context) {
        return SolidRTNotify.canUseFullScreen(context);
    }

    public static boolean notifyRequestFullScreen(Activity activity) {
        return SolidRTNotify.requestFullScreen(activity);
    }

    public static int notifyPost(Context context, String id, String title, String body, int sound, int kind,
            boolean fullScreen, String[] actionIds, String[] actionLabels, boolean[] actionOpens) {
        return SolidRTNotify.post(context, id, title, body, sound, kind, fullScreen, actionIds, actionLabels, actionOpens);
    }

    public static void notifyCancel(Context context, String id) {
        SolidRTNotify.cancel(context, id);
    }

    // Haptic feedback (ore haptics.rs): an intent's effect, by SDK level at
    // run time. An intent with a HapticFeedbackConstants constant on this
    // level plays through View.performHapticFeedback on the activity's decor
    // view, on the UI thread: it needs no permission and follows the user's
    // touch feedback setting. With no activity (a windowless process) such
    // an intent plays the Vibrator's tick (selection, alignment) or click
    // (the rest) under VIBRATE, and is unsupported without it. The rest (warning, impact, success and error below
    // API 30) play through the Vibrator with usage TOUCH, which needs
    // VIBRATE (the haptics capability). The intent, weight and level
    // numbers are ore's (Intent::index, Weight::index, Level), and so are
    // the results of haptic(). Nothing here throws into native.
    private static final int HAPTIC_SELECTION = 0;
    private static final int HAPTIC_ALIGNMENT = 1;
    private static final int HAPTIC_THRESHOLD_ON = 2;
    private static final int HAPTIC_THRESHOLD_OFF = 3;
    private static final int HAPTIC_TOGGLE_ON = 4;
    private static final int HAPTIC_TOGGLE_OFF = 5;
    private static final int HAPTIC_LONG_PRESS = 6;
    private static final int HAPTIC_DRAG_START = 7;
    private static final int HAPTIC_SUCCESS = 8;
    private static final int HAPTIC_ERROR = 9;
    private static final int HAPTIC_WARNING = 10;
    private static final int HAPTIC_IMPACT = 11;
    private static final int HAPTIC_INTENT_COUNT = 12;
    private static final int HAPTIC_WEIGHT_LIGHT = 0;
    private static final int HAPTIC_WEIGHT_MEDIUM = 1;
    private static final int HAPTIC_WEIGHT_HEAVY = 2;
    private static final int HAPTIC_LEVEL_NATIVE = 0;
    private static final int HAPTIC_LEVEL_APPROXIMATE = 1;
    private static final int HAPTIC_LEVEL_NONE = 2;
    // What haptic() returns.
    private static final int HAPTIC_PLAYED = 0;
    private static final int HAPTIC_NO_ACTUATOR = 1;
    private static final int HAPTIC_NO_PERMISSION = 2;
    private static final int HAPTIC_UNSUPPORTED = 3;
    // The slots of hapticSupport()'s array: three flags (1 true, 0 false),
    // then one level per intent.
    private static final int HAPTIC_ACTUATOR_SLOT = 0;
    private static final int HAPTIC_IMPACT_INTENSITY_SLOT = 1;
    private static final int HAPTIC_VIBRATE_PERMITTED_SLOT = 2;
    private static final int HAPTIC_FIRST_LEVEL_SLOT = 3;
    // An intent with no view constant (it plays through the Vibrator), and a
    // weight with no supported composition primitive.
    private static final int HAPTIC_NO_CONSTANT = -1;
    // The one-shot an effect plays as on API 26 to 28, which has no
    // predefined effects: a duration and an amplitude (1..255, where the
    // device has amplitude control) per impact weight. An intent other
    // than impact plays the medium one.
    private static final long HAPTIC_ONESHOT_LIGHT_MS = 10;
    private static final long HAPTIC_ONESHOT_MEDIUM_MS = 20;
    private static final long HAPTIC_ONESHOT_HEAVY_MS = 40;
    private static final int HAPTIC_ONESHOT_LIGHT_AMPLITUDE = 80;
    private static final int HAPTIC_ONESHOT_MEDIUM_AMPLITUDE = 160;
    private static final int HAPTIC_ONESHOT_HEAVY_AMPLITUDE = 255;
    // For the UI-thread hop's log line.
    private static final long NANOS_PER_MICROSECOND = 1000;
    // Looked up once: the device's vibrator (null without one) and whether
    // the app holds VIBRATE (a normal permission, fixed at install).
    private static boolean hapticLookedUp;
    private static Vibrator hapticDevice;
    private static boolean hapticVibrateGranted;

    private static synchronized Vibrator hapticVibrator(Context context) {
        if (!hapticLookedUp) {
            hapticLookedUp = true;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                VibratorManager manager = (VibratorManager) context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE);
                hapticDevice = manager != null ? manager.getDefaultVibrator() : null;
            } else {
                hapticDevice = (Vibrator) context.getSystemService(Context.VIBRATOR_SERVICE);
            }
            hapticVibrateGranted = context.checkSelfPermission(Manifest.permission.VIBRATE) == PackageManager.PERMISSION_GRANTED;
        }
        return hapticDevice;
    }

    private static synchronized boolean hapticPermitted(Context context) {
        hapticVibrator(context);
        return hapticVibrateGranted;
    }

    // The HapticFeedbackConstants constant `intent` plays with on this SDK
    // level, or HAPTIC_NO_CONSTANT for the Vibrator path.
    private static int hapticViewConstant(int intent) {
        boolean api34 = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE;
        boolean api30 = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R;
        switch (intent) {
            case HAPTIC_SELECTION:
            case HAPTIC_ALIGNMENT:
                return api34 ? HapticFeedbackConstants.SEGMENT_TICK : HapticFeedbackConstants.CLOCK_TICK;
            case HAPTIC_THRESHOLD_ON:
                return api34 ? HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE : HapticFeedbackConstants.CLOCK_TICK;
            case HAPTIC_THRESHOLD_OFF:
                return api34 ? HapticFeedbackConstants.GESTURE_THRESHOLD_DEACTIVATE : HapticFeedbackConstants.CLOCK_TICK;
            case HAPTIC_TOGGLE_ON:
                return api34 ? HapticFeedbackConstants.TOGGLE_ON : HapticFeedbackConstants.CLOCK_TICK;
            case HAPTIC_TOGGLE_OFF:
                return api34 ? HapticFeedbackConstants.TOGGLE_OFF : HapticFeedbackConstants.CLOCK_TICK;
            case HAPTIC_LONG_PRESS:
                return HapticFeedbackConstants.LONG_PRESS;
            case HAPTIC_DRAG_START:
                return api34 ? HapticFeedbackConstants.DRAG_START : HapticFeedbackConstants.LONG_PRESS;
            case HAPTIC_SUCCESS:
                return api30 ? HapticFeedbackConstants.CONFIRM : HAPTIC_NO_CONSTANT;
            case HAPTIC_ERROR:
                return api30 ? HapticFeedbackConstants.REJECT : HAPTIC_NO_CONSTANT;
            default:
                return HAPTIC_NO_CONSTANT;
        }
    }

    // Whether `intent` plays its own constant or effect on this SDK level
    // (native), rather than another intent's (approximate).
    private static boolean hapticOwnEffect(int intent) {
        switch (intent) {
            case HAPTIC_SELECTION:
            case HAPTIC_THRESHOLD_ON:
            case HAPTIC_THRESHOLD_OFF:
            case HAPTIC_TOGGLE_ON:
            case HAPTIC_TOGGLE_OFF:
            case HAPTIC_DRAG_START:
                return Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE;
            case HAPTIC_LONG_PRESS:
                return true;
            case HAPTIC_SUCCESS:
            case HAPTIC_ERROR:
                return Build.VERSION.SDK_INT >= Build.VERSION_CODES.R;
            case HAPTIC_IMPACT:
                return Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q;
            case HAPTIC_WARNING:
                // Its double click is error's too below API 30, where error
                // has no REJECT yet.
                return Build.VERSION.SDK_INT >= Build.VERSION_CODES.R;
            default:
                // alignment is selection's tick.
                return false;
        }
    }

    // The composition primitive an impact of `weight` plays as, or
    // HAPTIC_NO_CONSTANT where this level or this device has none.
    private static int hapticPrimitive(Vibrator vibrator, int weight) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return HAPTIC_NO_CONSTANT;
        }
        int primitive;
        if (weight == HAPTIC_WEIGHT_LIGHT) {
            primitive = VibrationEffect.Composition.PRIMITIVE_TICK;
        } else if (weight == HAPTIC_WEIGHT_HEAVY && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            primitive = VibrationEffect.Composition.PRIMITIVE_THUD;
        } else {
            primitive = VibrationEffect.Composition.PRIMITIVE_CLICK;
        }
        return vibrator.areAllPrimitivesSupported(primitive) ? primitive : HAPTIC_NO_CONSTANT;
    }

    // The predefined effect `effect` (API 29), else the one-shot of `weight`.
    private static VibrationEffect hapticPredefined(Vibrator vibrator, int effect, int weight) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            return VibrationEffect.createPredefined(effect);
        }
        long durationMs;
        int amplitude;
        if (weight == HAPTIC_WEIGHT_LIGHT) {
            durationMs = HAPTIC_ONESHOT_LIGHT_MS;
            amplitude = HAPTIC_ONESHOT_LIGHT_AMPLITUDE;
        } else if (weight == HAPTIC_WEIGHT_HEAVY) {
            durationMs = HAPTIC_ONESHOT_HEAVY_MS;
            amplitude = HAPTIC_ONESHOT_HEAVY_AMPLITUDE;
        } else {
            durationMs = HAPTIC_ONESHOT_MEDIUM_MS;
            amplitude = HAPTIC_ONESHOT_MEDIUM_AMPLITUDE;
        }
        return VibrationEffect.createOneShot(durationMs,
                vibrator.hasAmplitudeControl() ? amplitude : VibrationEffect.DEFAULT_AMPLITUDE);
    }

    // The Vibrator path's effect for `intent`, or null for an intent that
    // plays through the view.
    private static VibrationEffect hapticEffect(Vibrator vibrator, int intent, int weight, float intensity) {
        switch (intent) {
            case HAPTIC_WARNING:
            case HAPTIC_ERROR:
                return hapticPredefined(vibrator, VibrationEffect.EFFECT_DOUBLE_CLICK, HAPTIC_WEIGHT_MEDIUM);
            case HAPTIC_SUCCESS:
                return hapticPredefined(vibrator, VibrationEffect.EFFECT_CLICK, HAPTIC_WEIGHT_MEDIUM);
            case HAPTIC_IMPACT: {
                int primitive = hapticPrimitive(vibrator, weight);
                if (primitive != HAPTIC_NO_CONSTANT) {
                    return VibrationEffect.startComposition().addPrimitive(primitive, intensity).compose();
                }
                int effect = weight == HAPTIC_WEIGHT_LIGHT ? VibrationEffect.EFFECT_TICK
                        : weight == HAPTIC_WEIGHT_HEAVY ? VibrationEffect.EFFECT_HEAVY_CLICK
                        : VibrationEffect.EFFECT_CLICK;
                return hapticPredefined(vibrator, effect, weight);
            }
            default:
                return null;
        }
    }

    // What this device plays: [actuator, impactIntensity, vibratePermitted,
    // level of each intent], the flags 1 or 0. Hardware and build facts:
    // the user's settings do not change them.
    public static int[] hapticSupport(Context context) {
        int[] facts = new int[HAPTIC_FIRST_LEVEL_SLOT + HAPTIC_INTENT_COUNT];
        try {
            Vibrator vibrator = hapticVibrator(context);
            boolean actuator = vibrator != null && vibrator.hasVibrator();
            boolean permitted = hapticPermitted(context);
            boolean intensity = actuator && permitted
                    && hapticPrimitive(vibrator, HAPTIC_WEIGHT_LIGHT) != HAPTIC_NO_CONSTANT
                    && hapticPrimitive(vibrator, HAPTIC_WEIGHT_MEDIUM) != HAPTIC_NO_CONSTANT
                    && hapticPrimitive(vibrator, HAPTIC_WEIGHT_HEAVY) != HAPTIC_NO_CONSTANT;
            facts[HAPTIC_ACTUATOR_SLOT] = actuator ? 1 : 0;
            facts[HAPTIC_IMPACT_INTENSITY_SLOT] = intensity ? 1 : 0;
            facts[HAPTIC_VIBRATE_PERMITTED_SLOT] = permitted ? 1 : 0;
            for (int intent = 0; intent < HAPTIC_INTENT_COUNT; intent++) {
                int level;
                if (!actuator || (hapticViewConstant(intent) == HAPTIC_NO_CONSTANT && !permitted)) {
                    level = HAPTIC_LEVEL_NONE;
                } else {
                    level = hapticOwnEffect(intent) ? HAPTIC_LEVEL_NATIVE : HAPTIC_LEVEL_APPROXIMATE;
                }
                facts[HAPTIC_FIRST_LEVEL_SLOT + intent] = level;
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "Haptic support query failed: " + e);
            Arrays.fill(facts, 0);
            Arrays.fill(facts, HAPTIC_FIRST_LEVEL_SLOT, facts.length, HAPTIC_LEVEL_NONE);
        }
        return facts;
    }

    // Play `intent` (an impact at `weight` and `intensity` 0..1; both
    // ignored for every other intent). HAPTIC_PLAYED once handed to the
    // platform, or why nothing plays.
    public static int haptic(Context context, int intent, int weight, float intensity) {
        try {
            if (intent < 0 || intent >= HAPTIC_INTENT_COUNT || weight < HAPTIC_WEIGHT_LIGHT || weight > HAPTIC_WEIGHT_HEAVY) {
                return HAPTIC_UNSUPPORTED;
            }
            Vibrator vibrator = hapticVibrator(context);
            if (vibrator == null || !vibrator.hasVibrator()) {
                return HAPTIC_NO_ACTUATOR;
            }
            final int constant = hapticViewConstant(intent);
            // The view path needs the activity's window; SDL's context is
            // the activity while one runs and null in a windowless process.
            final Activity activity = SDL.getContext();
            if (constant != HAPTIC_NO_CONSTANT && activity == null) {
                // No window to play through: the Vibrator's tick or click
                // stands in for the view constant, under VIBRATE.
                if (!hapticPermitted(context)) {
                    return HAPTIC_UNSUPPORTED;
                }
                int effect = intent == HAPTIC_SELECTION || intent == HAPTIC_ALIGNMENT
                        ? VibrationEffect.EFFECT_TICK : VibrationEffect.EFFECT_CLICK;
                hapticVibrate(vibrator, hapticPredefined(vibrator, effect, HAPTIC_WEIGHT_MEDIUM));
                return HAPTIC_PLAYED;
            }
            if (constant != HAPTIC_NO_CONSTANT) {
                // The hop to the UI thread, logged per call: what playing
                // with the frame has to budget for.
                final long posted = SystemClock.elapsedRealtimeNanos();
                activity.runOnUiThread(() -> {
                    long hopUs = (SystemClock.elapsedRealtimeNanos() - posted) / NANOS_PER_MICROSECOND;
                    Log.d(TAG, "Haptic feedback UI-thread hop: " + hopUs + " us");
                    activity.getWindow().getDecorView().performHapticFeedback(constant);
                });
                return HAPTIC_PLAYED;
            }
            if (!hapticPermitted(context)) {
                return HAPTIC_NO_PERMISSION;
            }
            VibrationEffect effect = hapticEffect(vibrator, intent, weight, intensity);
            if (effect == null) {
                return HAPTIC_UNSUPPORTED;
            }
            hapticVibrate(vibrator, effect);
            return HAPTIC_PLAYED;
        } catch (SecurityException e) {
            return HAPTIC_NO_PERMISSION;
        } catch (RuntimeException e) {
            Log.w(TAG, "Haptic feedback failed: " + e);
            return HAPTIC_UNSUPPORTED;
        }
    }

    // Play `effect` on the Vibrator with usage TOUCH.
    private static void hapticVibrate(Vibrator vibrator, VibrationEffect effect) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            vibrator.vibrate(effect, VibrationAttributes.createForUsage(VibrationAttributes.USAGE_TOUCH));
        } else {
            vibrator.vibrate(effect, new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
                    .build());
        }
    }

    // Cancel what the Vibrator plays (a view effect is too short to stop).
    public static void hapticStop(Context context) {
        try {
            Vibrator vibrator = hapticVibrator(context);
            if (vibrator != null && hapticPermitted(context)) {
                vibrator.cancel();
            }
        } catch (RuntimeException e) {
            Log.w(TAG, "Haptic stop failed: " + e);
        }
    }

    // The content helpers behind ore's content URIs (ore/src/content.rs),
    // called by native over JNI on any thread, with the application context.

    // The document behind `uri`, opened in a ContentResolver mode ("r",
    // "wt", "wa"), as a detached descriptor native owns from here; -1 when
    // the provider has no such document or refuses.
    public static int contentOpen(Context context, String uri, String mode) {
        try {
            ParcelFileDescriptor pfd = context.getContentResolver().openFileDescriptor(Uri.parse(uri), mode);
            return pfd != null ? pfd.detachFd() : -1;
        } catch (Exception e) {
            Log.w(TAG, "Cannot open " + uri + " (" + mode + "): " + e);
            return -1;
        }
    }

    // The document URI a stat or listing works on: a tree URI (a picked
    // folder) names no document itself, so its root document is built.
    private static Uri documentUri(Context context, Uri uri) {
        if (DocumentsContract.isTreeUri(uri) && !DocumentsContract.isDocumentUri(context, uri)) {
            return DocumentsContract.buildDocumentUriUsingTree(uri, DocumentsContract.getTreeDocumentId(uri));
        }
        return uri;
    }

    // "size<TAB>lastModifiedMs<TAB>kind" with kind "file" or "directory";
    // "" when the document does not exist or cannot be read.
    public static String contentStat(Context context, String uriString) {
        Uri uri = documentUri(context, Uri.parse(uriString));
        String[] projection = {
            DocumentsContract.Document.COLUMN_SIZE,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
        };
        try (Cursor c = context.getContentResolver().query(uri, projection, null, null, null)) {
            if (c == null || !c.moveToFirst()) {
                return "";
            }
            long size = c.isNull(0) ? 0 : c.getLong(0);
            long modified = c.isNull(1) ? 0 : c.getLong(1);
            String mime = c.isNull(2) ? "" : c.getString(2);
            String kind = DocumentsContract.Document.MIME_TYPE_DIR.equals(mime) ? "directory" : "file";
            return size + "\t" + modified + "\t" + kind;
        } catch (Exception e) {
            Log.w(TAG, "Cannot stat " + uriString + ": " + e);
            return "";
        }
    }

    // The provider's display name for a document; its last path segment
    // when the provider gives none.
    public static String contentDisplayName(Context context, String uriString) {
        Uri uri = Uri.parse(uriString);
        Uri doc = documentUri(context, uri);
        String[] projection = { OpenableColumns.DISPLAY_NAME };
        try (Cursor c = context.getContentResolver().query(doc, projection, null, null, null)) {
            if (c != null && c.moveToFirst() && !c.isNull(0)) {
                String name = c.getString(0);
                if (name != null && !name.isEmpty()) {
                    return name;
                }
            }
        } catch (Exception e) {
            Log.w(TAG, "No display name for " + uriString + ": " + e);
        }
        String last = uri.getLastPathSegment();
        if (last == null) {
            return uriString;
        }
        int slash = last.lastIndexOf('/');
        return slash >= 0 ? last.substring(slash + 1) : last;
    }

    // The children of a folder (a tree URI, or a directory document under
    // one), as flat triples: the child's tree-scoped document URI (what
    // opens it under the same grant), its display name, its kind ("file"
    // or "directory"). Null when the URI is no folder or cannot be listed.
    public static String[] contentChildren(Context context, String uriString) {
        Uri uri = Uri.parse(uriString);
        if (!DocumentsContract.isTreeUri(uri)) {
            return null;
        }
        String docId = DocumentsContract.isDocumentUri(context, uri)
                ? DocumentsContract.getDocumentId(uri)
                : DocumentsContract.getTreeDocumentId(uri);
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(uri, docId);
        String[] projection = {
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
        };
        ArrayList<String> out = new ArrayList<>();
        try (Cursor c = context.getContentResolver().query(children, projection, null, null, null)) {
            if (c == null) {
                return null;
            }
            while (c.moveToNext()) {
                String childId = c.getString(0);
                String name = c.isNull(1) ? "" : c.getString(1);
                String mime = c.isNull(2) ? "" : c.getString(2);
                out.add(DocumentsContract.buildDocumentUriUsingTree(uri, childId).toString());
                out.add(name);
                out.add(DocumentsContract.Document.MIME_TYPE_DIR.equals(mime) ? "directory" : "file");
            }
        } catch (Exception e) {
            Log.w(TAG, "Cannot list " + uriString + ": " + e);
            return null;
        }
        return out.toArray(new String[0]);
    }

    // Delete a document; false when the provider refuses or it is gone.
    public static boolean contentDelete(Context context, String uriString) {
        try {
            return DocumentsContract.deleteDocument(context.getContentResolver(), documentUri(context, Uri.parse(uriString)));
        } catch (Exception e) {
            Log.w(TAG, "Cannot delete " + uriString + ": " + e);
            return false;
        }
    }

    // Service discovery (SolidRTDiscovery; ore discovery/android.rs).

    public static boolean discoveryWatches() {
        return SolidRTDiscovery.watches();
    }

    public static int discoveryAdvertise(Context context, long id, String type, String name, int port, String[] keys, String[] values) {
        return SolidRTDiscovery.advertise(context, id, type, name, port, keys, values);
    }

    public static int discoveryBrowse(Context context, long id, String type) {
        return SolidRTDiscovery.browse(context, id, type);
    }

    public static int discoveryWatch(Context context, long id, String type, String name, long network) {
        return SolidRTDiscovery.watch(context, id, type, name, network);
    }

    // `network` is not used: it is not known where this is called.
    public static int discoveryResolve(Context context, long id, String type, String name, long network) {
        return SolidRTDiscovery.resolve(context, id, type, name);
    }

    public static void discoveryResetResolver() {
        SolidRTDiscovery.resetResolver();
    }

    public static void discoveryStop(long id) {
        SolidRTDiscovery.stop(id);
    }
}
