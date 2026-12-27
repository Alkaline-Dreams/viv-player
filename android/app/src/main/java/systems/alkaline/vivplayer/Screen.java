package systems.alkaline.vivplayer;

import android.app.Activity;
import android.content.pm.ActivityInfo;
import android.os.Build;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

/** The player with the whole screen to itself. The Rust side is in src/android.rs. */
public final class Screen {
    private static boolean sidewaysAllowed;

    private Screen() {}

    /** Whether the player turns along with the phone, or stays upright. */
    static void allowSideways(Activity activity, boolean allowed) {
        activity.runOnUiThread(() -> {
            sidewaysAllowed = allowed;
            turn(activity);
        });
    }

    /** Tablets have room for everything either way, so they always turn. */
    static void turn(Activity activity) {
        boolean tablet = activity.getResources().getConfiguration().smallestScreenWidthDp >= 600;
        int wanted = tablet || sidewaysAllowed
                ? ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                : ActivityInfo.SCREEN_ORIENTATION_PORTRAIT;
        if (activity.getRequestedOrientation() != wanted) {
            activity.setRequestedOrientation(wanted);
        }
    }

    /**
     * Whether to hide Android's own bars and keep the screen on. The bars come
     * back for a moment when swiping in from an edge.
     */
    static void take(Activity activity, boolean whole) {
        activity.runOnUiThread(() -> {
            Window window = activity.getWindow();
            if (whole) {
                window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            } else {
                window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                WindowInsetsController bars = window.getInsetsController();
                if (bars == null) {
                    return;
                }
                if (whole) {
                    bars.setSystemBarsBehavior(
                            WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    bars.hide(WindowInsets.Type.systemBars());
                } else {
                    bars.show(WindowInsets.Type.systemBars());
                }
                return;
            }
            int hidden = View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY;
            View decor = window.getDecorView();
            int now = decor.getSystemUiVisibility();
            decor.setSystemUiVisibility(whole ? now | hidden : now & ~hidden);
        });
    }
}
