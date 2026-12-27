package systems.alkaline.vivplayer;

import android.content.Context;
import android.content.res.Configuration;
import android.media.AudioManager;
import android.os.Bundle;
import android.os.Process;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.FrameLayout;

import dev.gpui.mobile.GpuiActivity;

/** The player's one screen. */
public final class PlayerActivity extends GpuiActivity {
    private Keys keys;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Screen.turn(this);
        // Even if nothing plays, when some phones would change the ringtone's.
        setVolumeControlStream(AudioManager.STREAM_MUSIC);
    }

    /** Phones that unfold turn into tablets, and back. */
    @Override
    public void onConfigurationChanged(Configuration now) {
        super.onConfigurationChanged(now);
        Screen.turn(this);
    }

    @Override
    public void setContentView(View view) {
        keys = new Keys(this);
        keys.addView(view);
        super.setContentView(keys);
    }

    /** Only GPUI's unseen text box, which the on-screen keyboard types into. */
    @Override
    public void addContentView(View view, ViewGroup.LayoutParams size) {
        keys.addView(view, size);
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

    /**
     * Gives Android the volume and headphone buttons before GPUI gets them. It
     * has no use for them, but wouldn't pass them on.
     *
     * Keys only come by here while this or something in it has the focus. So it
     * takes the focus whenever nothing else has it, as when the keyboard is
     * closed. The text box could get it back otherwise, pass on Back a second
     * time, and have the keyboard open again when coming back to the player.
     */
    private static final class Keys extends FrameLayout {
        Keys(Context context) {
            super(context);
            setFocusable(true);
            setFocusableInTouchMode(true);
            setDefaultFocusHighlightEnabled(false);
            requestFocus();
            getViewTreeObserver().addOnGlobalFocusChangeListener((before, now) -> {
                if (now == null) {
                    requestFocus();
                }
            });
        }

        @Override
        public void onWindowFocusChanged(boolean focused) {
            super.onWindowFocusChanged(focused);
            if (focused && findFocus() == null) {
                requestFocus();
            }
        }

        @Override
        public boolean dispatchKeyEventPreIme(KeyEvent event) {
            switch (event.getKeyCode()) {
                case KeyEvent.KEYCODE_VOLUME_UP:
                case KeyEvent.KEYCODE_VOLUME_DOWN:
                case KeyEvent.KEYCODE_VOLUME_MUTE:
                    getRootView().dispatchKeyEvent(event);
                    return true;
                case KeyEvent.KEYCODE_HEADSETHOOK:
                case KeyEvent.KEYCODE_MEDIA_PLAY:
                case KeyEvent.KEYCODE_MEDIA_PAUSE:
                case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE:
                case KeyEvent.KEYCODE_MEDIA_STOP:
                case KeyEvent.KEYCODE_MEDIA_NEXT:
                case KeyEvent.KEYCODE_MEDIA_PREVIOUS:
                    getContext().getSystemService(AudioManager.class).dispatchMediaKeyEvent(event);
                    return true;
                default:
                    return super.dispatchKeyEventPreIme(event);
            }
        }
    }
}
