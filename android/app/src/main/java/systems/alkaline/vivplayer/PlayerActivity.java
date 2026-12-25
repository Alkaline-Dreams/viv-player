package systems.alkaline.vivplayer;

import android.os.Process;

import dev.gpui.mobile.GpuiActivity;

/** The player's one screen. */
public final class PlayerActivity extends GpuiActivity {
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