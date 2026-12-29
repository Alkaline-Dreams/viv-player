package systems.alkaline.vivplayer;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.util.Log;

/**
 * Keeps the music going while the app isn't open, and shows it in the
 * notifications and on the lock screen.
 *
 * The player itself runs in Rust, and calls the static methods here from its
 * own thread. All else happens on Android's main thread.
 */
public final class PlaybackService extends Service {
    private static final String TAG = "viv-player";
    private static final String CHANNEL = "playback";
    private static final int NOTIFICATION = 1;

    /** What the player is doing. Same numbers as in media_keys.rs. */
    private static final int STOPPED = 0;
    private static final int PAUSED = 1;
    private static final int PLAYING = 2;

    /** What it's asked to do. Same numbers as in media_keys.rs. */
    private static final int PLAY = 0;
    private static final int PAUSE = 1;
    private static final int STOP = 2;
    private static final int NEXT = 3;
    private static final int PREVIOUS = 4;
    private static final int SEEK = 5;

    /** One song can take this long to follow another. */
    private static final long BETWEEN_SONGS_MS = 5_000;
    /** Paused for longer than this, Android may put the app to sleep. */
    private static final long PATIENCE_MS = 10 * 60_000;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    // Only used on the main thread.
    private static Context context;
    private static PlaybackService service;
    private static MediaSession session;
    private static int state = STOPPED;
    private static String title = "";
    private static String artist = "";
    private static Bitmap cover;
    private static PowerManager.WakeLock wakeLock;
    private static AudioFocusRequest focus;
    /** Something else, such as a call, needed silence for a moment. */
    private static boolean interrupted;
    private static boolean listeningForUnplugging;

    // From Rust.

    /** `picture` is an image file, or null. */
    static void showSong(
            Context from,
            String newTitle,
            String newArtist,
            String album,
            long lengthMs,
            byte[] picture) {
        Context app = from.getApplicationContext();
        Bitmap decoded =
                picture == null ? null : BitmapFactory.decodeByteArray(picture, 0, picture.length);
        MAIN.post(() -> {
            prepare(app);
            title = newTitle;
            artist = newArtist;
            cover = decoded;
            MediaMetadata.Builder about = new MediaMetadata.Builder()
                    .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                    .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
                    .putString(MediaMetadata.METADATA_KEY_ALBUM, album);
            // Without a length there's no seek bar.
            if (lengthMs > 0) {
                about.putLong(MediaMetadata.METADATA_KEY_DURATION, lengthMs);
            }
            if (cover != null) {
                about.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cover);
            }
            session.setMetadata(about.build());
            showNotification();
        });
    }

    static void showState(Context from, int newState, long positionMs) {
        Context app = from.getApplicationContext();
        MAIN.post(() -> {
            prepare(app);
            boolean changed = state != newState;
            state = newState;
            session.setPlaybackState(new PlaybackState.Builder()
                    .setActions(PlaybackState.ACTION_PLAY
                            | PlaybackState.ACTION_PAUSE
                            | PlaybackState.ACTION_PLAY_PAUSE
                            | PlaybackState.ACTION_STOP
                            | PlaybackState.ACTION_SKIP_TO_NEXT
                            | PlaybackState.ACTION_SKIP_TO_PREVIOUS
                            | PlaybackState.ACTION_SEEK_TO)
                    .setState(
                            state == PLAYING
                                    ? PlaybackState.STATE_PLAYING
                                    : state == PAUSED
                                            ? PlaybackState.STATE_PAUSED
                                            : PlaybackState.STATE_STOPPED,
                            positionMs,
                            state == PLAYING ? 1f : 0f)
                    .build());
            if (!changed) {
                return;
            }
            MAIN.removeCallbacks(REST);
            MAIN.removeCallbacks(LEAVE);
            if (state == STOPPED) {
                // There's nothing to go on with.
                interrupted = false;
            }
            if (state == PLAYING) {
                start();
            } else {
                MAIN.postDelayed(REST, BETWEEN_SONGS_MS);
                // Once it left, Android wouldn't let it back in after a long call.
                if (!interrupted) {
                    MAIN.postDelayed(LEAVE, state == PAUSED ? PATIENCE_MS : BETWEEN_SONGS_MS);
                }
            }
            showNotification();
        });
    }

    // Into Rust.

    private static native void nativeAsk(int what, long positionMs);

    private static void ask(int what) {
        ask(what, 0);
    }

    private static void ask(int what, long positionMs) {
        try {
            nativeAsk(what, positionMs);
        } catch (UnsatisfiedLinkError e) {
            Log.w(TAG, "The player isn't running", e);
        }
    }

    // On the main thread.

    private static void prepare(Context app) {
        if (context != null) {
            return;
        }
        context = app;
        NotificationChannel channel = new NotificationChannel(
                CHANNEL, "Playback", NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        notifications().createNotificationChannel(channel);

        session = new MediaSession(app, TAG);
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                ask(PLAY);
            }

            @Override
            public void onPause() {
                stayPaused();
                ask(PAUSE);
            }

            @Override
            public void onStop() {
                stayPaused();
                ask(STOP);
            }

            @Override
            public void onSkipToNext() {
                ask(NEXT);
            }

            @Override
            public void onSkipToPrevious() {
                ask(PREVIOUS);
            }

            @Override
            public void onSeekTo(long positionMs) {
                ask(SEEK, positionMs);
            }
        });

        wakeLock = app.getSystemService(PowerManager.class)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "viv-player:playback");
        wakeLock.setReferenceCounted(false);

        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build())
                .setOnAudioFocusChangeListener(PlaybackService::onFocus, MAIN)
                .build();
    }

    private static NotificationManager notifications() {
        return context.getSystemService(NotificationManager.class);
    }

    private static AudioManager audio() {
        return context.getSystemService(AudioManager.class);
    }

    /** Music plays: stay awake, and be something Android leaves running. */
    private static void start() {
        interrupted = false;
        wakeLock.acquire();
        session.setActive(true);
        if (!listeningForUnplugging) {
            context.registerReceiver(
                    UNPLUGGED, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
            listeningForUnplugging = true;
        }
        if (audio().requestAudioFocus(focus) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            // Such as during a call.
            ask(PAUSE);
        }
        try {
            context.startForegroundService(new Intent(context, PlaybackService.class));
        } catch (IllegalStateException e) {
            // Android refuses if the app has been in the background for a while.
            Log.w(TAG, "Playing without the service", e);
        }
    }

    /** It doesn't go on by itself any more when the interruption is over. */
    private static void stayPaused() {
        if (interrupted) {
            interrupted = false;
            MAIN.removeCallbacks(REST);
            REST.run();
            MAIN.removeCallbacks(LEAVE);
            MAIN.postDelayed(LEAVE, PATIENCE_MS);
        }
    }

    private static void onFocus(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN:
                if (interrupted) {
                    interrupted = false;
                    // In case nothing plays after all.
                    if (state != PLAYING) {
                        MAIN.postDelayed(REST, BETWEEN_SONGS_MS);
                        MAIN.postDelayed(LEAVE, PATIENCE_MS);
                    }
                    ask(PLAY);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
                if (state == PLAYING) {
                    interrupted = true;
                    ask(PAUSE);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS:
                stayPaused();
                ask(PAUSE);
                break;
            default:
                // Android itself turns the music down for a notification.
                break;
        }
    }

    private static final BroadcastReceiver UNPLUGGED = new BroadcastReceiver() {
        @Override
        public void onReceive(Context from, Intent intent) {
            stayPaused();
            ask(PAUSE);
        }
    };

    /** No other song followed. */
    private static final Runnable REST = () -> {
        wakeLock.release();
        if (interrupted) {
            // It still waits for its turn, unless headphones are unplugged by then.
            return;
        }
        if (listeningForUnplugging) {
            context.unregisterReceiver(UNPLUGGED);
            listeningForUnplugging = false;
        }
        audio().abandonAudioFocusRequest(focus);
    };

    private static final Runnable LEAVE = () -> {
        session.setActive(false);
        if (service != null) {
            service.stopForeground(STOP_FOREGROUND_REMOVE);
            service.stopSelf();
        }
    };

    /** The app is closing. */
    static void close() {
        MAIN.removeCallbacksAndMessages(null);
        if (context == null) {
            return;
        }
        interrupted = false;
        REST.run();
        LEAVE.run();
        session.release();
    }

    private static void showNotification() {
        if (service != null) {
            notifications().notify(NOTIFICATION, notification());
        }
    }

    private static Notification notification() {
        boolean playing = state == PLAYING;
        Intent open = context.getPackageManager()
                .getLaunchIntentForPackage(context.getPackageName());
        return new Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_playback)
                .setLargeIcon(cover)
                .setContentTitle(title)
                .setContentText(artist)
                .setContentIntent(
                        PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setOngoing(playing)
                .setShowWhen(false)
                // Newer versions of Android make their own buttons.
                .addAction(button(android.R.drawable.ic_media_previous, "Previous", PREVIOUS))
                .addAction(playing
                        ? button(android.R.drawable.ic_media_pause, "Pause", PAUSE)
                        : button(android.R.drawable.ic_media_play, "Play", PLAY))
                .addAction(button(android.R.drawable.ic_media_next, "Next", NEXT))
                .setStyle(new Notification.MediaStyle()
                        .setMediaSession(session.getSessionToken())
                        .setShowActionsInCompactView(0, 1, 2))
                .build();
    }

    private static final String ASKED = "asked";

    private static Notification.Action button(int icon, String name, int what) {
        Intent press = new Intent(context, PlaybackService.class).putExtra(ASKED, what);
        PendingIntent pressed =
                PendingIntent.getService(context, what, press, PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Action.Builder(Icon.createWithResource(context, icon), name, pressed)
                .build();
    }

    @Override
    public void onCreate() {
        super.onCreate();
        service = this;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (context == null) {
            // The app is gone, and there's nothing to play without it.
            stopSelf();
            return START_NOT_STICKY;
        }
        // Android expects this each time it's started, even if there's no
        // need for it any more.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION, notification(),
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        } else {
            startForeground(NOTIFICATION, notification());
        }
        int asked = intent == null ? -1 : intent.getIntExtra(ASKED, -1);
        if (asked >= 0) {
            stayPaused();
            ask(asked);
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        service = null;
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
