package ro.heresia;

import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.LauncherApps;
import android.content.pm.LauncherUserInfo;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Process;
import android.os.UserHandle;
import android.os.UserManager;

/** The other profiles of the person: work, private space, cloned applications. Android numbers them. */
final class Profiles {
    /** Uids of one profile: {@code uid = profile * PER_PROFILE + application}. */
    private static final int PER_PROFILE = 100_000;

    private Profiles() {}

    static int number(UserHandle profile) {
        // What Android has for this is hidden; a handle's hash is its number, and is written so.
        return profile.hashCode();
    }

    static int of(int uid) {
        return uid / PER_PROFILE;
    }

    /**
     * The package behind a process with a name of its own, found by who runs it: the one that says its processes are
     * called so, or the only one there is. An application has the same number in every profile; null where it is not here.
     */
    static ApplicationInfo runs(PackageManager packages, int uid, String process) {
        int number = uid % PER_PROFILE;
        if (number == 0) return null;
        String[] names = packages.getPackagesForUid(number(Process.myUserHandle()) * PER_PROFILE + number);
        if (names == null) return null;
        ApplicationInfo prefix = null;
        for (String name : names) {
            try {
                ApplicationInfo one = packages.getApplicationInfo(name, 0);
                if (process.equals(one.processName) || names.length == 1) return one;
                // "com.example.app.background" is of "com.example.app".
                if (process.startsWith(name + ".") && (prefix == null || name.length() > prefix.packageName.length())) prefix = one;
            } catch (PackageManager.NameNotFoundException absent) {
                // Taken away meanwhile.
            }
        }
        // Null where several packages share it and none claims the process: any name would be a guess.
        return prefix;
    }

    static UserHandle handle(int profile) {
        return UserHandle.getUserHandleForUid(profile * PER_PROFILE);
    }

    /** A package as it is in another profile; null where Android does not let this application look there. */
    static ApplicationInfo application(Context context, int profile, String name) {
        try {
            return context.getSystemService(LauncherApps.class).getApplicationInfo(name, 0, handle(profile));
        } catch (PackageManager.NameNotFoundException | RuntimeException hidden) {
            return null;
        }
    }

    /** What a person calls it. */
    static String name(Context context, int profile) {
        UserHandle handle = handle(profile);
        if (Build.VERSION.SDK_INT >= 35) {
            try {
                LauncherUserInfo info = context.getSystemService(LauncherApps.class).getLauncherUserInfo(handle);
                String type = info == null ? "" : info.getUserType();
                if (type.equals(UserManager.USER_TYPE_PROFILE_MANAGED)) return "Work";
                if (type.equals(UserManager.USER_TYPE_PROFILE_PRIVATE)) return "Private";
                if (type.equals(UserManager.USER_TYPE_PROFILE_CLONE)) return "Clone";
            } catch (RuntimeException hidden) {
                // Named by its number below.
            }
        }
        boolean related = context.getSystemService(UserManager.class).getUserProfiles().contains(handle);
        // The first is the one the others belong to.
        if (related && profile == 0) return "Personal";
        // Before Android 15 a work profile is the only one an application is told about.
        if (related && Build.VERSION.SDK_INT < 35) return "Work";
        return "Profile " + profile;
    }
}
