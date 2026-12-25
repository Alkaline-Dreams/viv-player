package systems.alkaline.vivplayer;

import android.app.Activity;
import android.view.HapticFeedbackConstants;

/** Answers to a finger. The Rust side is in src/android.rs. */
public final class Touch {
    private Touch() {}

    /** A short vibration, unless they're turned off in Android's settings. */
    static void feel(Activity activity, boolean strong) {
        int kind = strong
                ? HapticFeedbackConstants.LONG_PRESS
                : HapticFeedbackConstants.CONTEXT_CLICK;
        activity.runOnUiThread(
                () -> activity.getWindow().getDecorView().performHapticFeedback(kind));
    }
}