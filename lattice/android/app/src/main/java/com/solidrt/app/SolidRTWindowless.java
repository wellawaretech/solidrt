package com.solidrt.app;

import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.SystemClock;
import android.util.Log;

import java.util.ArrayList;

import org.libsdl.app.SDL;

// The windowless entry beside SolidRTActivity (okf/design/platform-layering.md,
// "Windowless run mode"): loads the native libraries, sets SDL's JNI up once
// per process, hands the application context to native and runs the app's
// background entry (solidrt.background) on a thread of its own, with no
// window. A wake that arrives while the activity runs goes to the GUI host
// instead (deliver), which runs the background entry beside the window. The
// vendored SDL files stay untouched: SDLActivity still calls SDL.setupJNI()
// itself in onCreate, so this class only avoids a second call of its own
// (the call replaces SDL's lifecycle mutexes while they are in use; probe
// 2026-12-07), and the activity waits for a running windowless run to wind
// down before SDL's setup runs (yieldToActivity). The stop that yield asks
// for holds natively until the GUI host takes the platform, so no
// windowless run starts under the activity's setup.
//
// One windowless run at a time, and none queued: a broadcast that arrives
// while one runs is refused (logged, the broadcast finished at once). A
// queued run could only start once the one going ends, with the rest of its
// own receiver budget, which counts from its receipt; queueing would trade a
// refused wake for one cut at its deadline or an unresponsive receiver. The
// sender retries; a feature that must not lose a wake takes its own policy.
// The wakes and the notification taps do (SolidRTWakeReceiver): their fire
// is acknowledged natively before the run is decided (deliver), so a
// refused wake or tap broadcast only
// asks for a run once the current one ends (SolidRTContext.wakeRedeliver,
// REDELIVER_MS out), and that run drains every fire that waits.
public final class SolidRTWindowless {
    private static final String TAG = "SolidRT";

    // The run's budget from a broadcast: under the 10 s the system gives a
    // receiver that called goAsync() before it reports it unresponsive.
    static final long BROADCAST_RUN_BUDGET_MS = 9000;
    // How long onCreate waits on the UI thread for a running windowless run
    // to wind down before SDL's own setup runs: under the 5 s input dispatch
    // budget.
    static final long ACTIVITY_YIELD_MS = 3000;
    // How far out a refused wake broadcast asks for its run again: the fire
    // already waits natively; this only asks for a run once the current one
    // ends.
    static final long REDELIVER_MS = 2000;

    // What deliver answers (lattice android.rs, the DELIVERED_* constants there):
    // a GUI host took the wake; no windowless run needed (a boot or a
    // permission change with no scheduled fire waiting, a tap native
    // delivered already, its own log line says where); no host took it, run
    // the windowless host.
    static final int DELIVERED_GUI = 0;
    static final int DELIVERED_HANDLED = 1;
    static final int DELIVERED_NONE = 2;

    private static boolean librariesLoaded;
    private static boolean sdlJniReady;
    private static Thread running;
    // Whether yieldToActivity asked native for the stop, and no release
    // followed yet (releaseFromActivity).
    private static boolean stopRequested;

    private SolidRTWindowless() {
    }

    // SolidRTActivity.onCreate, after super.onCreate: SDLActivity ran
    // SDL.setupJNI() for this process.
    static synchronized void noteSdlJniReady() {
        sdlJniReady = true;
    }

    // Load the libraries once, and set SDL's JNI up once per process (never
    // a second time: an activity that ran before already did).
    static synchronized void prepare(Context application) {
        if (!librariesLoaded) {
            System.loadLibrary("SDL3");
            System.loadLibrary("main");
            librariesLoaded = true;
        }
        if (!sdlJniReady) {
            SDL.setupJNI();
            sdlJniReady = true;
        }
    }

    // Tell native what the intent means (a scheduled fire is recorded, a boot
    // re-arms the wakes), then hand the wake to the GUI host when one holds
    // the process: DELIVERED_GUI, DELIVERED_HANDLED (no windowless run) or
    // DELIVERED_NONE, and the caller runs the windowless host instead.
    static int deliver(Context application, Intent intent) {
        String[][] extras = extrasOf(intent);
        int delivered = nativeDeliver(application, SolidRTContext.class, reasonOf(intent), extras[0], extras[1]);
        if (delivered == DELIVERED_GUI) {
            Log.i(TAG, "Wake " + reasonOf(intent) + " delivered to the running app");
        } else if (delivered == DELIVERED_HANDLED) {
            Log.i(TAG, "Wake " + reasonOf(intent) + ": no windowless run needed");
        }
        return delivered;
    }

    // Run the background entry for `intent` on a thread of its own, then
    // `done`, within the broadcast's budget counted from `receivedAt`
    // (SystemClock.elapsedRealtime() at onReceive). False, with nothing
    // started, while another run goes (see the class comment).
    static synchronized boolean run(final Context application, Intent intent, final long receivedAt, final Runnable done) {
        final String reason = reasonOf(intent);
        if (running != null && running.isAlive()) {
            Log.w(TAG, "Wake " + reason + " refused: a windowless run is going");
            if (SolidRTContext.ACTION_WAKE.equals(reason) || SolidRTNotify.ACTION_NOTIFY.equals(reason)) {
                SolidRTContext.wakeRedeliver(application, REDELIVER_MS);
            }
            return false;
        }
        final String[][] extras = extrasOf(intent);
        Thread thread = new Thread(() -> {
            long budget = Math.max(0, BROADCAST_RUN_BUDGET_MS - (SystemClock.elapsedRealtime() - receivedAt));
            Log.i(TAG, "Windowless run for " + reason + " started, " + budget + " ms left");
            int code = nativeRun(application, SolidRTContext.class, reason, extras[0], extras[1], budget);
            Log.i(TAG, "Windowless run for " + reason + " ended with code " + code);
            done.run();
        }, "SolidRTWindowless");
        running = thread;
        thread.start();
        return true;
    }

    // SolidRTActivity.onCreate, before super.onCreate: a windowless run
    // still going is asked to stop and waited for, bounded.
    static void yieldToActivity() {
        Thread thread;
        synchronized (SolidRTWindowless.class) {
            thread = running;
        }
        if (thread == null || !thread.isAlive()) {
            return;
        }
        Log.i(TAG, "Activity start: yield of the windowless run");
        synchronized (SolidRTWindowless.class) {
            stopRequested = true;
        }
        nativeStop();
        try {
            thread.join(ACTIVITY_YIELD_MS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        if (thread.isAlive()) {
            Log.w(TAG, "The windowless run did not end within " + ACTIVITY_YIELD_MS + " ms");
        }
    }

    // SolidRTActivity.onDestroy, and onCreate when SDL does not run main:
    // the activity that yielded goes away. The stop it asked for holds
    // natively until a GUI host takes the platform; when none did (the
    // start aborted before a surface existed), the windowless runs may run
    // again. Native ignores it while a GUI host holds the platform.
    static void releaseFromActivity() {
        synchronized (SolidRTWindowless.class) {
            if (!stopRequested) {
                return;
            }
            stopRequested = false;
        }
        nativeStopEnded();
    }

    // The wake's reason: the intent's action, "" without one.
    private static String reasonOf(Intent intent) {
        String action = intent != null ? intent.getAction() : null;
        return action != null ? action : "";
    }

    // The wake's data: the intent's String, Number and Boolean extras as
    // strings, as two parallel arrays (keys, values); other extras skipped.
    private static String[][] extrasOf(Intent intent) {
        ArrayList<String> keys = new ArrayList<>();
        ArrayList<String> values = new ArrayList<>();
        Bundle bundle = intent != null ? intent.getExtras() : null;
        if (bundle != null) {
            for (String key : bundle.keySet()) {
                Object value = bundle.get(key);
                if (value instanceof String || value instanceof Number || value instanceof Boolean) {
                    keys.add(key);
                    values.add(String.valueOf(value));
                }
            }
        }
        return new String[][] { keys.toArray(new String[0]), values.toArray(new String[0]) };
    }

    private static native int nativeDeliver(Context context, Class<?> helpers, String reason, String[] keys, String[] values);

    private static native int nativeRun(Context context, Class<?> helpers, String reason, String[] keys, String[] values, long deadlineMs);

    private static native void nativeStop();

    private static native void nativeStopEnded();
}
