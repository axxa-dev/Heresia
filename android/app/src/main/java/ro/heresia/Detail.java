package ro.heresia;

import android.content.ActivityNotFoundException;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.LauncherActivityInfo;
import android.content.pm.LauncherApps;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.PermissionInfo;
import android.content.pm.Signature;
import android.content.pm.SigningInfo;
import android.net.Uri;
import android.os.PowerManager;
import android.os.Process;
import android.os.UserHandle;
import android.provider.Settings;
import java.io.File;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * All that Android tells of one package without any rights, as {@code heresia_core::installed::Detail} reads it. What it
 * does not tell is left out. Of a package in another profile it tells only where it is and what it was built for.
 */
final class Detail {
    private Detail() {}

    static String of(Context context, UserHandle user, String name) throws JSONException {
        PackageManager packages = context.getPackageManager();
        JSONObject told = new JSONObject();
        ApplicationInfo app;
        try {
            if (user.equals(Process.myUserHandle())) {
                PackageInfo info = packages.getPackageInfo(name, PackageManager.GET_PERMISSIONS | PackageManager.GET_ACTIVITIES
                    | PackageManager.GET_SERVICES | PackageManager.GET_RECEIVERS | PackageManager.GET_PROVIDERS
                    | PackageManager.GET_SIGNING_CERTIFICATES | PackageManager.MATCH_DISABLED_COMPONENTS);
                app = info.applicationInfo;
                own(context, packages, info, told);
            } else {
                app = context.getSystemService(LauncherApps.class).getApplicationInfo(name, 0, user);
            }
        } catch (PackageManager.NameNotFoundException gone) {
            return null;
        }
        if (app == null) return null;
        told.put("uid", app.uid).put("target", app.targetSdkVersion).put("minimum", app.minSdkVersion);
        JSONObject folders = new JSONObject()
            .put("package", app.sourceDir == null ? null : new File(app.sourceDir).getParent())
            .put("data", app.dataDir)
            .put("protected", app.deviceProtectedDataDir)
            .put("libraries", app.nativeLibraryDir);
        told.put("folders", folders);
        told.put("pieces", 1 + (app.splitSourceDirs == null ? 0 : app.splitSourceDirs.length));
        String[] libraries = app.nativeLibraryDir == null ? null : new File(app.nativeLibraryDir).list();
        if (libraries != null) {
            Arrays.sort(libraries);
            JSONArray all = new JSONArray();
            for (String library : libraries) all.put(library);
            told.put("libraries", all);
        }
        return told.toString();
    }

    private static void own(Context context, PackageManager packages, PackageInfo info, JSONObject told) throws JSONException {
        told.put("code", info.getLongVersionCode());
        told.put("unrestricted", context.getSystemService(PowerManager.class).isIgnoringBatteryOptimizations(info.packageName));
        told.put("components", new JSONObject()
            .put("activities", count(info.activities))
            .put("services", count(info.services))
            .put("receivers", count(info.receivers))
            .put("providers", count(info.providers)));
        JSONArray permissions = new JSONArray();
        for (int i = 0; info.requestedPermissions != null && i < info.requestedPermissions.length; i++) {
            String name = info.requestedPermissions[i];
            JSONObject one = new JSONObject().put("name", name)
                .put("granted", (info.requestedPermissionsFlags[i] & PackageInfo.REQUESTED_PERMISSION_GRANTED) != 0);
            try {
                PermissionInfo known = packages.getPermissionInfo(name, 0);
                CharSequence label = known.loadLabel(packages);
                // Android gives the name back where a permission has no words of its own.
                if (label != null && !name.contentEquals(label)) one.put("label", label.toString());
                one.put("asked", known.getProtection() == PermissionInfo.PROTECTION_DANGEROUS);
            } catch (PackageManager.NameNotFoundException unknown) {
                // Of an application that is not here, or of another Android.
            }
            permissions.put(one);
        }
        told.put("permissions", permissions);
        told.put("certificate", certificate(info.signingInfo));
    }

    static boolean open(Context context, UserHandle user, String name, boolean page) {
        LauncherApps launcher = context.getSystemService(LauncherApps.class);
        try {
            List<LauncherActivityInfo> all = launcher.getActivityList(name, user);
            if (!all.isEmpty()) {
                ComponentName first = all.get(0).getComponentName();
                if (page) launcher.startAppDetailsActivity(first, user, null, null);
                else launcher.startMainActivity(first, user, null, null);
                return true;
            }
            // One without an icon has a page only in this profile.
            if (!page || !user.equals(Process.myUserHandle())) return false;
            context.startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", name, null))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            return true;
        } catch (ActivityNotFoundException | SecurityException | IllegalStateException refused) {
            return false;
        }
    }

    private static int count(Object[] some) {
        return some == null ? 0 : some.length;
    }

    /** The SHA-256 of what it is signed with now. */
    private static String certificate(SigningInfo signing) {
        if (signing == null) return null;
        Signature[] all = signing.hasMultipleSigners() ? signing.getApkContentsSigners() : signing.getSigningCertificateHistory();
        if (all == null || all.length == 0) return null;
        try {
            // The history begins with the oldest.
            byte[] sum = MessageDigest.getInstance("SHA-256").digest(all[all.length - 1].toByteArray());
            StringBuilder text = new StringBuilder();
            for (byte one : sum) text.append(text.length() == 0 ? "" : ":").append(String.format("%02X", one));
            return text.toString();
        } catch (NoSuchAlgorithmException never) {
            return null;
        }
    }
}
