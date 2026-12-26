package systems.alkaline.vivplayer;

import android.Manifest;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.util.Log;
import android.widget.Toast;

import java.io.File;
import java.io.IOException;

/**
 * Access to files other than songs, such as lyrics and pictures next to them,
 * and to changing any. The Rust side is in src/android/files.rs.
 */
public final class PhoneFiles {
    private static final String TAG = "viv-player";
    private static final String ASKED = "asked_for_all_files";

    private PhoneFiles() {}

    static boolean allAllowed(Context context) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return Environment.isExternalStorageManager();
        }
        return context.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                == PackageManager.PERMISSION_GRANTED;
    }

    /** Ask the first time the app is opened. After that it's up to the user. */
    static void askOnce(Activity activity) {
        SharedPreferences asked = activity.getPreferences(Context.MODE_PRIVATE);
        if (allAllowed(activity) || asked.getBoolean(ASKED, false)) {
            return;
        }
        asked.edit().putBoolean(ASKED, true).apply();
        ask(activity);
    }

    /** Android only lets the user allow this on a page of its settings. */
    static void ask(Activity activity) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            activity.requestPermissions(
                    new String[] {Manifest.permission.WRITE_EXTERNAL_STORAGE}, 1);
            return;
        }
        Uri app = Uri.parse("package:" + activity.getPackageName());
        try {
            activity.startActivity(
                    new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, app));
        } catch (ActivityNotFoundException e) {
            // Some phones only have the list of all apps.
            try {
                activity.startActivity(
                        new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
            } catch (ActivityNotFoundException e2) {
                Log.w(TAG, "No settings page for access to all files", e2);
                return;
            }
        }
        activity.runOnUiThread(() -> Toast.makeText(
                activity,
                "Allow this to use lyrics files and save song tags",
                Toast.LENGTH_LONG).show());
    }

    /** Open a folder in the phone's file manager. False if that can't be done. */
    static boolean showFolder(Activity activity, String path) {
        String id = documentId(path);
        if (id == null) {
            return false;
        }
        Uri folder = DocumentsContract.buildDocumentUri(
                "com.android.externalstorage.documents", id);
        Intent view = new Intent(Intent.ACTION_VIEW)
                .setDataAndType(folder, DocumentsContract.Document.MIME_TYPE_DIR)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            activity.startActivity(view);
            return true;
        } catch (ActivityNotFoundException | SecurityException e) {
            Log.w(TAG, "Couldn't show " + path, e);
            return false;
        }
    }

    /** Where a folder picked in Android's file manager is. Null if it's not on the phone. */
    static String folderPath(Uri folder) {
        return path(folder.getAuthority(), DocumentsContract.getTreeDocumentId(folder));
    }

    /** The folder that a file picked there is in. Null if it's not on the phone. */
    static String folderOf(Context context, Uri file) {
        if (!DocumentsContract.isDocumentUri(context, file)) {
            return null;
        }
        String path = path(file.getAuthority(), DocumentsContract.getDocumentId(file));
        return path == null ? null : new File(path).getParent();
    }

    private static String path(String provider, String id) {
        if ("com.android.providers.downloads.documents".equals(provider)) {
            return id.startsWith("raw:") ? id.substring(4) : null;
        }
        int colon = id.indexOf(':');
        if (!"com.android.externalstorage.documents".equals(provider) || colon < 0) {
            return null;
        }
        String storage = id.substring(0, colon);
        File start;
        if (storage.equals("primary")) {
            start = Environment.getExternalStorageDirectory();
        } else if (storage.equals("home")) {
            start = Environment.getExternalStoragePublicDirectory(
                    Environment.DIRECTORY_DOCUMENTS);
        } else {
            start = new File("/storage", storage);
        }
        String path = id.substring(colon + 1);
        return path.isEmpty() ? start.getPath() : new File(start, path).getPath();
    }

    /** What Android's file manager calls a folder: the storage it's on, then the path there. */
    private static String documentId(String path) {
        try {
            path = new File(path).getCanonicalPath();
        } catch (IOException e) {
            return null;
        }
        String own = Environment.getExternalStorageDirectory().getPath();
        if (path.equals(own) || path.startsWith(own + "/")) {
            return "primary:" + path.substring(Math.min(own.length() + 1, path.length()));
        }
        // A memory card: /storage/1234-ABCD/Music
        String[] parts = path.split("/", 4);
        if (parts.length < 3 || !parts[1].equals("storage")) {
            return null;
        }
        return parts[2] + ":" + (parts.length == 4 ? parts[3] : "");
    }
}