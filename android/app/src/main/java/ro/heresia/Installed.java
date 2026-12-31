package ro.heresia;

import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.LauncherActivityInfo;
import android.content.pm.LauncherApps;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.os.Process;
import android.os.UserHandle;
import java.io.File;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The packages of this phone, as {@code heresia_core::installed} reads them. It takes a second or two: not on the main thread. */
final class Installed {
    private Installed() {}

    static String list(Context context) throws JSONException {
        JSONArray all = new JSONArray();
        int here = Profiles.number(Process.myUserHandle());
        everything(all, context.getPackageManager(), here, null);
        PackageManager packages = context.getPackageManager();
        // Of the other profiles Android tells an application only what can be opened there.
        LauncherApps others = context.getSystemService(LauncherApps.class);
        for (UserHandle profile : others.getProfiles()) {
            int number = Profiles.number(profile);
            if (number == here) continue;
            Set<String> seen = new HashSet<>();
            try {
                for (LauncherActivityInfo one : others.getActivityList(null, profile)) {
                    ApplicationInfo info = one.getApplicationInfo();
                    if (!seen.add(info.packageName)) continue;
                    all.put(entry(packages, info, number, Profiles.name(context, number), true)
                        .put("installed", one.getFirstInstallTime()));
                }
            } catch (SecurityException | IllegalStateException locked) {
                // A profile that is closed is not looked into.
            }
        }
        return all.toString();
    }

    /** With the rights of the shell: all that is installed in each of the profiles named, {@code installed PROFILE NAME …}. */
    static String beside(String[] words) throws ReflectiveOperationException, JSONException {
        JSONArray all = new JSONArray();
        Context system = Usage.system();
        for (int at = 1; at + 1 < words.length; at += 2) {
            int profile = Integer.parseInt(words[at]);
            try {
                everything(all, Usage.in(system, profile).getPackageManager(), profile, words[at + 1]);
            } catch (ReflectiveOperationException | RuntimeException refused) {
                // Closed meanwhile, or forbidden to the shell: the others are still told.
                System.err.println(refused);
            }
        }
        return all.toString();
    }

    private static void everything(JSONArray all, PackageManager packages, int profile, String called) throws JSONException {
        Set<String> opens = new HashSet<>();
        Intent launcher = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER);
        for (ResolveInfo one : packages.queryIntentActivities(launcher, PackageManager.MATCH_DISABLED_COMPONENTS)) {
            opens.add(one.activityInfo.packageName);
        }
        Map<String, String> stores = new HashMap<>();
        for (PackageInfo one : packages.getInstalledPackages(PackageManager.MATCH_DISABLED_COMPONENTS)) {
            if (one.applicationInfo == null) continue;
            all.put(entry(packages, one.applicationInfo, profile, called, opens.contains(one.packageName))
                .put("version", one.versionName)
                .put("store", store(packages, stores, one.packageName))
                .put("installed", one.firstInstallTime)
                .put("updated", one.lastUpdateTime));
        }
    }

    private static JSONObject entry(PackageManager packages, ApplicationInfo info, int profile, String called, boolean opens)
        throws JSONException {
        long bytes = new File(info.sourceDir).length();
        if (info.splitSourceDirs != null) for (String piece : info.splitSourceDirs) bytes += new File(piece).length();
        return new JSONObject()
            .put("package", info.packageName)
            .put("name", packages.getApplicationLabel(info).toString())
            .put("profile", profile)
            .put("profile_name", called)
            .put("system", (info.flags & ApplicationInfo.FLAG_SYSTEM) != 0)
            .put("category", info.category)
            .put("enabled", info.enabled)
            .put("opens", opens)
            // Nothing is what a file that may not be read has.
            .put("bytes", bytes > 0 ? bytes : null);
    }

    /** What the store that installed a package calls itself; null where a person did, or nobody says. */
    private static String store(PackageManager packages, Map<String, String> known, String name) {
        try {
            String from = packages.getInstallSourceInfo(name).getInstallingPackageName();
            if (from == null || from.equals("com.android.shell") || from.endsWith("packageinstaller")) return null;
            if (!known.containsKey(from)) {
                known.put(from, packages.getApplicationLabel(packages.getApplicationInfo(from, 0)).toString());
            }
            return known.get(from);
        } catch (PackageManager.NameNotFoundException gone) {
            return null;
        }
    }
}
