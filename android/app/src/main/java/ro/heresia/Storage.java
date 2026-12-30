package ro.heresia;

import android.app.usage.StorageStats;
import android.os.IBinder;
import java.io.BufferedOutputStream;
import java.io.BufferedReader;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.io.PrintStream;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.zip.Deflater;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

/**
 * Not a part of the application while it runs: Heresia's helper starts it with the rights of the shell, for what Android
 * offers only to Java. {@code sizes} reads lines of a profile and a package and answers each with the bytes of the
 * application, its data and its cache; {@code pack FILE APK…} puts the pieces of one package into one file; {@code usage
 * PROFILE PACKAGE UID} says how one application was used, see {@link Usage}; {@code installed PROFILE NAME …} tells what
 * is installed in other profiles, see {@link Installed}.
 */
public final class Storage {
    private Storage() {}

    public static void main(String[] words) {
        int code = 1;
        try {
            if (words.length == 1 && words[0].equals("sizes")) {
                sizes();
                code = 0;
            } else if (words.length > 2 && words[0].equals("pack")) {
                pack(words);
                code = 0;
            } else if (words.length > 2 && words[0].equals("installed")) {
                System.out.println(Installed.beside(words));
                code = 0;
            } else if (words.length == 4 && words[0].equals("usage")) {
                System.out.println(Usage.of(Integer.parseInt(words[1]), words[2], Integer.parseInt(words[3])));
                code = 0;
            }
        } catch (ReflectiveOperationException | IOException | org.json.JSONException | RuntimeException refused) {
            System.err.println(refused);
        }
        System.exit(code);
    }

    private static void sizes() throws ReflectiveOperationException, IOException {
        // What the public class asks needs a Context, and a program of the shell has none.
        IBinder binder = (IBinder) Class.forName("android.os.ServiceManager")
            .getMethod("getService", String.class).invoke(null, "storagestats");
        Object stats = Class.forName("android.app.usage.IStorageStatsManager$Stub")
            .getMethod("asInterface", IBinder.class).invoke(null, binder);
        Method query = Class.forName("android.app.usage.IStorageStatsManager")
            .getMethod("queryStatsForPackage", String.class, String.class, int.class, String.class);
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        PrintStream out = new PrintStream(new BufferedOutputStream(System.out, 1 << 16), false);
        for (String line = in.readLine(); line != null; line = in.readLine()) {
            int space = line.indexOf(' ');
            String answer = "-";
            try {
                int profile = Integer.parseInt(line.substring(0, space));
                // No volume is the one inside the phone.
                StorageStats found = (StorageStats) query.invoke(stats, null, line.substring(space + 1), profile, "com.android.shell");
                answer = found.getAppBytes() + " " + found.getDataBytes() + " " + found.getCacheBytes();
            } catch (ReflectiveOperationException | RuntimeException unknown) {
                // Gone since it was listed, or in a profile that is locked.
            }
            out.println(answer);
        }
        out.flush();
    }

    private static void pack(String[] words) throws IOException {
        try (OutputStream file = new BufferedOutputStream(new FileOutputStream(words[1]), 1 << 20);
             ZipOutputStream zip = new ZipOutputStream(file)) {
            // A package is packed already.
            zip.setLevel(Deflater.NO_COMPRESSION);
            byte[] buffer = new byte[1 << 20];
            for (int i = 2; i < words.length; i++) {
                File piece = new File(words[i]);
                zip.putNextEntry(new ZipEntry(piece.getName()));
                try (InputStream in = new FileInputStream(piece)) {
                    for (int read = in.read(buffer); read > 0; read = in.read(buffer)) zip.write(buffer, 0, read);
                }
                zip.closeEntry();
            }
        }
    }
}
