package com.solidrt.app;

import android.app.Activity;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.SystemClock;

// The windowless entry's receiver: an explicit broadcast wakes the app.
// With the activity running, the GUI host takes the wake; otherwise the
// app's background entry runs with no window (SolidRTWindowless), and the
// broadcast stays open (goAsync) until that run ends, within the budget
// counted from this receipt. A broadcast that needs no run (a boot with no
// scheduled fire waiting) ends at once. A broadcast that arrives while a run
// goes is refused (SolidRTWindowless's class comment). SolidRTWakeReceiver
// shares this body for the OS's own broadcasts.
public class SolidRTReceiver extends BroadcastReceiver {
    // What a refused broadcast answers its sender.
    private static final String REFUSED = "refused: a windowless run is going";

    @Override
    public void onReceive(Context context, Intent intent) {
        long receivedAt = SystemClock.elapsedRealtime();
        Context application = context.getApplicationContext();
        SolidRTWindowless.prepare(application);
        if (SolidRTWindowless.deliver(application, intent) != SolidRTWindowless.DELIVERED_NONE) {
            return;
        }
        // Read before goAsync, which takes the result this reads.
        boolean ordered = isOrderedBroadcast();
        final PendingResult result = goAsync();
        if (!SolidRTWindowless.run(application, intent, receivedAt, result::finish)) {
            // An ordered broadcast (`am broadcast` is one) carries the refusal
            // back to the sender.
            if (ordered) {
                result.setResultCode(Activity.RESULT_CANCELED);
                result.setResultData(REFUSED);
            }
            result.finish();
        }
    }
}
