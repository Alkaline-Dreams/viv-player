package systems.alkaline.vivplayer;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.webkit.MimeTypeMap;

import java.io.IOException;
import java.io.OutputStream;
import java.util.concurrent.CountDownLatch;

/**
 * Opens Android's pages for picking a folder, and a place to save a file. GPUI
 * has neither.
 */
public final class Picker extends Activity {
    private static final int PICK = 1;

    /** What to do with the picked place, on a thread that may wait. */
    private interface Use {
        Object of(Activity picker, Uri picked) throws Exception;
    }

    /** Someone waiting for the user to pick. */
    private static final class Request {
        final CountDownLatch done = new CountDownLatch(1);
        final Intent page;
        final Use use;
        Object result;
        Exception problem;

        Request(Intent page, Use use) {
            this.page = page;
            this.use = use;
        }

        synchronized void finish(Object result, Exception problem) {
            if (done.getCount() > 0) {
                this.result = result;
                this.problem = problem;
                done.countDown();
            }
        }
    }

    /** A file to save, open and still empty. */
    static final class NewFile {
        private final String folder;
        private final OutputStream out;

        NewFile(String folder, OutputStream out) {
            this.folder = folder;
            this.out = out;
        }

        /** Null if it isn't in a folder on this phone. */
        String folder() {
            return folder;
        }

        void write(byte[] contents) throws IOException {
            try (OutputStream out = this.out) {
                out.write(contents);
            }
        }
    }

    private static Request waiting;
    private Request request;

    /** The path of a folder. Null if the user went back instead. */
    static String folder(Activity activity) throws Exception {
        Intent page = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        return (String) pick(activity, page, (picker, picked) -> {
            String path = PhoneFiles.folderPath(picked);
            if (path == null) {
                throw new IllegalStateException("Only folders on this phone can be added");
            }
            return path;
        });
    }

    /** A new file, or one to replace. Null if the user went back instead. */
    static NewFile newFile(Activity activity, String name) throws Exception {
        // With another type than the name's, Android would add an extension.
        String extension = name.substring(name.lastIndexOf('.') + 1);
        String type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension);
        Intent page = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(type == null ? "application/octet-stream" : type)
                .putExtra(Intent.EXTRA_TITLE, name);
        return (NewFile) pick(activity, page, (picker, picked) -> {
            OutputStream out = picker.getContentResolver().openOutputStream(picked, "wt");
            if (out == null) {
                throw new IOException("The file couldn't be opened");
            }
            return new NewFile(PhoneFiles.folderOf(picker, picked), out);
        });
    }

    /**
     * Waits for the user, so never call this from the thread of the player or
     * of the screen.
     */
    private static Object pick(Activity activity, Intent page, Use use) throws Exception {
        Request request = new Request(page, use);
        synchronized (Picker.class) {
            if (waiting != null) {
                return null;
            }
            waiting = request;
        }
        try {
            activity.runOnUiThread(
                    () -> activity.startActivity(new Intent(activity, Picker.class)));
            request.done.await();
        } finally {
            synchronized (Picker.class) {
                waiting = null;
            }
        }
        if (request.problem != null) {
            throw request.problem;
        }
        return request.result;
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        synchronized (Picker.class) {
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
            startActivityForResult(request.page, PICK);
        } catch (ActivityNotFoundException e) {
            request.finish(null, new IllegalStateException("This phone has no file manager"));
            finish();
        }
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        Uri picked = result == RESULT_OK && data != null ? data.getData() : null;
        if (request == null || picked == null) {
            // This can take a moment to close, and the next one may be asked for by then.
            if (request != null) {
                request.finish(null, null);
            }
            finish();
            return;
        }
        // The place may be online. It can only be opened while this is here.
        new Thread(() -> {
            try {
                request.finish(request.use.of(this, picked), null);
            } catch (Exception e) {
                request.finish(null, e);
            }
            runOnUiThread(this::finish);
        }, "picked").start();
    }

    @Override
    protected void onDestroy() {
        if (isFinishing() && request != null) {
            request.finish(null, null);
        }
        super.onDestroy();
    }
}
