package ro.heresia;

import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Rect;
import android.graphics.drawable.Drawable;
import android.net.Uri;
import android.os.Bundle;
import android.os.Process;
import android.provider.OpenableColumns;
import android.util.Log;
import android.view.Display;
import dev.xen.ui.XenActivity;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;

/** The window, and what the program asks of Android around it. Called from Rust, on threads of its own. */
public final class HeresiaActivity extends XenActivity {
    static {
        // Before the engine calls what it declares as native.
        System.loadLibrary("heresia_android");
    }

    /** The side of the picture of an application, in pixels: a row is some 30 units high at up to 3 pixels each. */
    private static final int ICON = 96;

    private Rights rights;

    @Override protected void onCreate(Bundle state) {
        rights = Rights.of(getApplicationContext());
        super.onCreate(state);
    }

    @Override protected void onStart() {
        super.onStart();
        shown(true);
        // From the background Android may have refused to start it.
        if (GraphWidget.shown(this).length > 0) GraphService.start(this);
    }

    @Override protected void onStop() {
        shown(false);
        super.onStop();
    }

    /** Whether the window is on the screen: nothing is sampled for one that is not. */
    private static native void shown(boolean now);

    @Override protected void onResume() {
        super.onResume();
        // The service may have been started, or have allowed this application, since it was last looked at.
        rights.look(false);
    }

    /** Ask the person for the rights to see every process. */
    public void askRights() {
        rights.look(true);
    }

    /** The program that sampled with the rights of a service answers no more. */
    public void rightsLost() {
        rights.lost();
    }

    /** Opens an address of the web, in whatever the person uses for them. */
    public void browse(String url) {
        runOnUiThread(() -> {
            try {
                startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
            } catch (ActivityNotFoundException none) {
                Log.w("Heresia", "nothing here opens an address");
            }
        });
    }

    /** What `pickFile` asked for. */
    private static final int PICK = 1;

    /** The copy of the file that was chosen last. */
    private static volatile String picked;

    /** A file was chosen, or none: `pickedFile` says. */
    private static native void picked();

    public String pickedFile() {
        return picked;
    }

    /** Shows the files of the phone, to choose one of. */
    public void pickFile() {
        runOnUiThread(() -> {
            try {
                Intent files = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
                startActivityForResult(files, PICK);
            } catch (ActivityNotFoundException none) {
                Log.w("Heresia", "nothing here shows files");
                chosen(null);
            }
        });
    }

    private static void chosen(String file) {
        picked = file;
        picked();
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICK) return;
        Uri file = result == RESULT_OK && data != null ? data.getData() : null;
        if (file == null) {
            chosen(null);
        } else {
            // It may be large, or come over the network.
            new Thread(() -> chosen(copy(file)), "heresia-file-pick").start();
        }
    }

    /** A copy of a document: the program reads files, and a document need not be one. Only the last is kept. */
    private String copy(Uri document) {
        File folder = new File(getCacheDir(), "inspect");
        File[] old = folder.listFiles();
        if (old != null) for (File file : old) file.delete();
        folder.mkdirs();
        try (InputStream in = getContentResolver().openInputStream(document)) {
            if (in == null) return null;
            File file = new File(folder, name(document));
            Files.copy(in, file.toPath(), StandardCopyOption.REPLACE_EXISTING);
            return file.getPath();
        } catch (IOException | RuntimeException unread) {
            Log.w("Heresia", "the chosen file could not be read", unread);
            return null;
        }
    }

    /** What a document calls itself, as the name of a file. */
    private String name(Uri document) {
        String name = null;
        try (Cursor row = getContentResolver().query(document, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (row != null && row.moveToFirst()) name = row.getString(0);
        }
        name = name == null ? "" : name.replaceAll("[/\\p{Cntrl}]", "_");
        if (name.length() > 60) name = name.substring(name.length() - 60);
        return name.isEmpty() || name.equals(".") || name.equals("..") ? "file" : name;
    }

    /**
     * What the application that runs under a uid, with the name of a process, calls itself, the name of that profile (empty for this one), and its picture: each text
     * in UTF-8 after its length in two bytes, then a PNG. Null where nothing is known.
     */
    public byte[] describe(int uid, String name) {
        PackageManager packages = getPackageManager();
        int profile = Profiles.of(uid);
        boolean here = profile == Profiles.number(Process.myUserHandle());
        ApplicationInfo info = here ? null : Profiles.application(this, profile, name);
        try {
            // The same package of this profile, or what is left of one, has the same name and picture.
            if (info == null) info = packages.getApplicationInfo(name, here ? 0 : PackageManager.MATCH_UNINSTALLED_PACKAGES);
        } catch (PackageManager.NameNotFoundException absent) {
            info = Profiles.runs(packages, uid, name);
            if (here && info == null) return null;
        }
        ByteArrayOutputStream out = new ByteArrayOutputStream(8192);
        text(out, info == null ? "" : packages.getApplicationLabel(info).toString());
        text(out, here ? "" : Profiles.name(this, profile));
        if (info == null) return out.toByteArray();
        // One the thread draws on alone: the one of the package may be shared.
        Drawable icon = packages.getApplicationIcon(info).mutate();
        Bitmap picture = Bitmap.createBitmap(ICON, ICON, Bitmap.Config.ARGB_8888);
        icon.setBounds(0, 0, ICON, ICON);
        icon.draw(new Canvas(picture));
        picture.compress(Bitmap.CompressFormat.PNG, 100, out);
        picture.recycle();
        return out.toByteArray();
    }

    private static void text(ByteArrayOutputStream out, String text) {
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        // Longer than any name: none, rather than a letter cut in two.
        int length = bytes.length > 512 ? 0 : bytes.length;
        out.write(length >> 8);
        out.write(length);
        out.write(bytes, 0, length);
    }

    /** What is installed, as JSON; null where Android would not say. */
    public String installed() {
        try {
            return Installed.list(this);
        } catch (org.json.JSONException | RuntimeException refused) {
            return null;
        }
    }

    /** What Android tells of one package, as JSON; null where it is gone or Android would not say. */
    public String installedDetail(int profile, String name) {
        try {
            return Detail.of(this, Profiles.handle(profile), name);
        } catch (org.json.JSONException | RuntimeException refused) {
            return null;
        }
    }

    /** Opens a package, or Android's own page about it; false where it cannot. */
    public boolean openInstalled(int profile, String name, boolean page) {
        return Detail.open(this, Profiles.handle(profile), name, page);
    }

    /** A secret of an extension; null where there is none. */
    public String secret(String name) {
        return Secrets.read(getApplicationContext(), name);
    }

    /** Keeps a secret of an extension, or forgets it when it is empty; whether it is so now. */
    public boolean keepSecret(String name, String value) {
        return Secrets.write(getApplicationContext(), name, value);
    }

    /** Has the launcher ask where to put the graphs; false where it takes none from an application. */
    public boolean pinGraphs() {
        return GraphWidget.offer(this);
    }

    /** The size of the screen in pixels and the most often it is drawn in a second. */
    public String screen() {
        Rect size = getWindowManager().getMaximumWindowMetrics().getBounds();
        float most = 0;
        Display display = getDisplay();
        if (display != null) for (Display.Mode mode : display.getSupportedModes()) most = Math.max(most, mode.getRefreshRate());
        return size.width() + " × " + size.height() + (most > 0 ? " · " + Math.round(most) + " Hz" : "");
    }

    /** The language this application is shown in: the phone's, or the one chosen for it in Settings. */
    public String language() {
        return getResources().getConfiguration().getLocales().get(0).toLanguageTag();
    }

    /** Where Android unpacked the programs that came with the application. */
    public String programs() {
        return getApplicationInfo().nativeLibraryDir;
    }
}
