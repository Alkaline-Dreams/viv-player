package systems.alkaline.vivplayer;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;

import java.util.concurrent.CountDownLatch;

/** Opens Android's folder picker. GPUI's own can only pick files. */
public final class FolderPicker extends Activity {
    private static final int PICK = 1;

    /** Someone waiting for a folder. */
    private static final class Request {
        final CountDownLatch done = new CountDownLatch(1);
        String path;
        String problem;

        void finish(String path, String problem) {
            if (done.getCount() > 0) {
                this.path = path;
                this.problem = problem;
                done.countDown();
            }
        }
    }

    private static Request waiting;
    private Request request;

    /**
     * Waits for the user to pick a folder, so never call this from the thread
     * of the player or of the screen. Null if they went back instead.
     */
    static String pick(Activity activity) throws InterruptedException {
        Request request = new Request();
        synchronized (FolderPicker.class) {
            if (waiting != null) {
                return null;
            }
            waiting = request;
        }
        try {
            activity.runOnUiThread(
                    () -> activity.startActivity(new Intent(activity, FolderPicker.class)));
            request.done.await();
        } finally {
            synchronized (FolderPicker.class) {
                waiting = null;
            }
        }
        if (request.problem != null) {
            throw new IllegalStateException(request.problem);
        }
        return request.path;
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        synchronized (FolderPicker.class) {
            request = waiting;
        }
        if (request == null) {
            // Left over from before the player was closed.
            finish();
            return;
        }
        if (state != null) {
            return;
        }
        try {
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), PICK);
        } catch (ActivityNotFoundException e) {
            request.finish(null, "This phone has no app for picking a folder");
            finish();
        }
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        Uri folder = result == RESULT_OK && data != null ? data.getData() : null;
        if (request != null && folder != null) {
            String path = PhoneFiles.folderPath(folder);
            request.finish(path, path == null ? "Only folders on this phone can be added" : null);
        }
        finish();
    }

    @Override
    protected void onDestroy() {
        if (isFinishing() && request != null) {
            request.finish(null, null);
        }
        super.onDestroy();
    }
}
