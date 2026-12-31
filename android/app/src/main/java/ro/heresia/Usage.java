package ro.heresia;

import android.app.usage.NetworkStats;
import android.app.usage.NetworkStatsManager;
import android.app.usage.UsageEvents;
import android.app.usage.UsageStatsManager;
import android.content.Context;
import android.content.ContextWrapper;
import android.net.ConnectivityManager;
import android.os.Looper;
import java.lang.reflect.Field;
import java.util.Calendar;
import java.util.HashSet;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * How one application was used, read with the rights of the shell: how long it was on the screen on each of the last seven
 * days, how often it was opened today, and what it sent and received. What Android would not say is left out, never zero.
 */
final class Usage {
    private static final int DAYS = 7;

    private Usage() {}

    static String of(int profile, String name, int uid) throws ReflectiveOperationException, JSONException {
        Context context = context(profile);
        JSONObject told = new JSONObject();
        try {
            screen(context, name, told);
        } catch (RuntimeException refused) {
            // A profile that is locked, or an Android that asks for more.
        }
        try {
            network(context, uid, told);
        } catch (RuntimeException refused) {
            // The same.
        }
        return told.toString();
    }

    /** The managers want a Context, and a program of the shell has to make its own. */
    private static Context context(int profile) throws ReflectiveOperationException {
        return in(system(), profile);
    }

    /** The context of the system, made once in a program. */
    static Context system() throws ReflectiveOperationException {
        if (Looper.getMainLooper() == null) Looper.prepareMainLooper();
        Class<?> thread = Class.forName("android.app.ActivityThread");
        return (Context) thread.getMethod("getSystemContext").invoke(thread.getMethod("systemMain").invoke(null));
    }

    /** The shell's context in a profile. */
    static Context in(Context system, int profile) throws ReflectiveOperationException {
        Object user = Class.forName("android.os.UserHandle").getMethod("of", int.class).invoke(null, profile);
        // Under the name of the shell: Android checks that the name belongs to who asks.
        return (Context) Context.class
            .getMethod("createPackageContextAsUser", String.class, int.class, android.os.UserHandle.class)
            .invoke(system, "com.android.shell", 0, user);
    }

    /** The first moment of the day so many days ago. */
    private static long midnight(int ago) {
        Calendar day = Calendar.getInstance();
        day.set(Calendar.HOUR_OF_DAY, 0);
        day.set(Calendar.MINUTE, 0);
        day.set(Calendar.SECOND, 0);
        day.set(Calendar.MILLISECOND, 0);
        day.add(Calendar.DAY_OF_MONTH, -ago);
        return day.getTimeInMillis();
    }

    private static void screen(Context context, String name, JSONObject told) throws JSONException {
        UsageStatsManager manager = (UsageStatsManager) context.getSystemService(Context.USAGE_STATS_SERVICE);
        long now = System.currentTimeMillis();
        long[] starts = new long[DAYS + 1];
        for (int i = 0; i < DAYS; i++) starts[i] = midnight(DAYS - 1 - i);
        starts[DAYS] = now;
        UsageEvents events = manager.queryEvents(starts[0], now);
        if (events == null || !events.hasNextEvent()) return;
        long[] shown = new long[DAYS];
        int launches = 0;
        String front = null;
        Set<String> open = new HashSet<>();
        long since = 0;
        UsageEvents.Event event = new UsageEvents.Event();
        while (events.getNextEvent(event)) {
            long at = event.getTimeStamp();
            int kind = event.getEventType();
            boolean before = !open.isEmpty();
            if (kind == UsageEvents.Event.ACTIVITY_RESUMED) {
                boolean ours = name.equals(event.getPackageName());
                // From one page of the application to another is not a new start.
                if (ours && !name.equals(front) && at >= starts[DAYS - 1]) launches++;
                front = event.getPackageName();
                if (ours) open.add(String.valueOf(event.getClassName()));
            } else if (kind == UsageEvents.Event.ACTIVITY_PAUSED || kind == UsageEvents.Event.ACTIVITY_STOPPED) {
                if (name.equals(event.getPackageName())) open.remove(String.valueOf(event.getClassName()));
            } else if (kind == UsageEvents.Event.SCREEN_NON_INTERACTIVE || kind == UsageEvents.Event.DEVICE_SHUTDOWN) {
                open.clear();
            }
            boolean after = !open.isEmpty();
            if (!before && after) since = at;
            if (before && !after) add(shown, starts, since, at);
        }
        if (!open.isEmpty()) add(shown, starts, since, now);
        JSONArray days = new JSONArray();
        for (int i = 0; i < DAYS; i++) {
            Calendar day = Calendar.getInstance();
            day.setTimeInMillis(starts[i]);
            days.put(new JSONObject().put("weekday", day.get(Calendar.DAY_OF_WEEK)).put("seconds", shown[i] / 1000));
        }
        told.put("days", days).put("launches", launches);
    }

    /** Gives each day its part of a stay on the screen. */
    private static void add(long[] shown, long[] starts, long from, long to) {
        for (int i = 0; i < DAYS; i++) {
            shown[i] += Math.max(0, Math.min(to, starts[i + 1]) - Math.max(from, starts[i]));
        }
    }

    private static void network(Context context, int uid, JSONObject told) throws JSONException {
        NetworkStatsManager manager = (NetworkStatsManager) context.getSystemService(Context.NETWORK_STATS_SERVICE);
        try {
            // It gives the name of its context, which is still the system's own, and Android refuses that from the shell.
            Field asks = NetworkStatsManager.class.getDeclaredField("mContext");
            asks.setAccessible(true);
            asks.set(manager, new ContextWrapper(context) {
                @Override
                public String getOpPackageName() {
                    return "com.android.shell";
                }
            });
        } catch (ReflectiveOperationException changed) {
            return;
        }
        // The hidden setter: what the last minutes carried is counted now, not at Android's next round.
        try {
            NetworkStatsManager.class.getMethod("setPollForce", boolean.class).invoke(manager, true);
        } catch (ReflectiveOperationException older) {
            // The numbers are a few minutes behind, no more.
        }
        long now = System.currentTimeMillis();
        long[] from = {midnight(0), midnight(6), midnight(29)};
        JSONArray wifi = carried(manager, ConnectivityManager.TYPE_WIFI, uid, from, now);
        JSONArray mobile = carried(manager, ConnectivityManager.TYPE_MOBILE, uid, from, now);
        told.put("wifi", wifi).put("mobile", mobile);
    }

    /** Sent and received since each moment, as pairs; null where Android would not say. */
    private static JSONArray carried(NetworkStatsManager manager, int type, int uid, long[] from, long now) {
        long[][] sums = new long[from.length][2];
        try (NetworkStats stats = manager.queryDetailsForUid(type, null, from[from.length - 1], now, uid)) {
            if (stats == null) return null;
            NetworkStats.Bucket bucket = new NetworkStats.Bucket();
            while (stats.getNextBucket(bucket)) {
                for (int i = 0; i < from.length; i++) {
                    // A bucket is two hours long: it belongs to the day it ends in.
                    if (bucket.getEndTimeStamp() <= from[i]) continue;
                    sums[i][0] += bucket.getTxBytes();
                    sums[i][1] += bucket.getRxBytes();
                }
            }
        } catch (RuntimeException refused) {
            return null;
        }
        JSONArray all = new JSONArray();
        for (long[] sum : sums) all.put(new JSONArray().put(sum[0]).put(sum[1]));
        return all;
    }
}
