package systems.alkaline.vivplayer;

import android.os.Process;
import android.view.View;
import android.widget.EditText;

import dev.gpui.mobile.GpuiActivity;

/** The player's one screen. */
public final class PlayerActivity extends GpuiActivity {
    /** The unseen text box that GPUI has the on-screen keyboard type into. */
    private View typing;

    @Override
    public void gpuiShowKeyboard(int keyboardType, long session) {
        runOnUiThread(() -> {
            if (typing != null) {
                typing.setFocusable(true);
                typing.setFocusableInTouchMode(true);
            }
        });
        super.gpuiShowKeyboard(keyboardType, session);
    }

    /**
     * Android gives the text box its focus right back, as there's nothing else
     * to focus. It would then pass on Back a second time, and the keyboard would
     * open again when coming back to the player.
     */
    @Override
    public void gpuiHideKeyboard(long session) {
        super.gpuiHideKeyboard(session);
        runOnUiThread(() -> {
            View focused = getCurrentFocus();
            if (focused instanceof EditText) {
                typing = focused;
                typing.setFocusable(false);
            }
        });
    }

    /** Only called when the player has nothing to close or go back to. */
    @Override
    public void onBackPressed() {
        // Android 11 and older would close the player, and the music with it.
        moveTaskToBack(true);
    }

    @Override
    protected void onDestroy() {
        PlaybackService.close();
        // Waits for the player to save and stop.
        super.onDestroy();
        // GPUI can start only once in a process, and Android would use this one
        // again the next time the app is opened.
        Process.killProcess(Process.myPid());
    }
}