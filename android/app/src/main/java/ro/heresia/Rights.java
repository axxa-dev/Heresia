package ro.heresia;

import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.IBinder;
import android.os.ParcelFileDescriptor;
import android.os.RemoteException;
import android.os.SystemClock;
import android.util.Log;
import java.io.IOException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import moe.shizuku.server.IRemoteProcess;
import moe.shizuku.server.IShizukuService;
import rikka.shizuku.Shizuku;
import ro.athena.api.Athena;
import ro.athena.api.IAthenaProcess;

/**
 * The rights to see and end every process. Android shows an application only its own, so a program of Heresia is started by
 * a service that has the shell's rights and samples for the window: Athena, or Shizuku where Athena is not there or the
 * person refused it. One for the process; everything of it happens on one thread of its own.
 */
final class Rights implements Athena.Listener {
    /** As `heresia_app::phone::Access` numbers them. */
    private static final int NO_SERVICE = 0, NOT_ALLOWED = 1, ASKED = 2, ATHENA = 3, SHIZUKU = 4;
    private static final int CODE = 1;
    private static final String TAG = "Heresia";
    private static Rights one;

    private final Context context;
    private final ExecutorService work = Executors.newSingleThreadExecutor(todo -> new Thread(todo, "heresia-rights"));
    private final String program;
    private Athena athena;
    /** What the service gave: the program runs for as long as somebody holds it. */
    private Object process;
    private long began;
    /** A program that ends sooner than this would end again: the service that ran it is not asked again by itself. */
    private static final long LASTS = 10_000;
    /** The service whose program answers now, or did last, and those whose program ended too soon, as bits by number. */
    private int by, passed;

    static synchronized Rights of(Context context) {
        if (one == null) one = new Rights(context);
        return one;
    }

    private Rights(Context context) {
        this.context = context;
        program = context.getApplicationInfo().nativeLibraryDir + "/libheresia_sampler.so";
        // Its service comes to the application when it starts, not when it is asked for.
        Shizuku.addBinderReceivedListenerSticky(() -> look(false));
        Shizuku.addRequestPermissionResultListener((code, result) -> look(false));
    }

    /** Get them, if they can be had now. */
    void look(boolean ask) {
        work.execute(() -> {
            // The person is back, or a service has something new to say: both are worth asking again.
            passed = 0;
            seek(ask);
        });
    }

    private void seek(boolean pressed) {
        if (attached()) return;
        process = null;
        // The first time a service is there the person is asked at once: without it there is little to see. After that, only
        // when they press for it.
        SharedPreferences kept = context.getSharedPreferences("rights", Context.MODE_PRIVATE);
        boolean ask = pressed || !kept.getBoolean("asked", false);
        int state = passedBy(ATHENA) ? NO_SERVICE : throughAthena(ask);
        // Refused there, or nothing there: the other one may have been allowed.
        if (state == NO_SERVICE || state == NOT_ALLOWED) {
            int other = passedBy(SHIZUKU) ? NO_SERVICE : throughShizuku(ask && state == NO_SERVICE);
            if (other != NO_SERVICE) state = other;
        }
        if (state == ATHENA || state == SHIZUKU) by = state;
        if (state != NO_SERVICE && state != NOT_ALLOWED) kept.edit().putBoolean("asked", true).apply();
        access(state);
    }

    private boolean passedBy(int service) {
        return (passed & 1 << service) != 0;
    }

    /** The program ended: the permission ran out or was taken back, or the service is another one now. */
    void lost() {
        work.execute(() -> {
            if (attached()) return;
            // The other service may still be there; when both have failed so, it is said and nothing is tried again.
            if (SystemClock.elapsedRealtime() - began < LASTS) passed |= 1 << by;
            else passed = 0;
            seek(false);
        });
    }

    private int throughAthena(boolean ask) {
        try {
            if (athena == null || !athena.service().asBinder().pingBinder()) {
                athena = null;
                Athena found = Athena.connect(context);
                found.listen(this);
                athena = found;
            }
            if (athena.allowed()) {
                IAthenaProcess started = athena.service().exec(new String[] {program}, null, null);
                return begin(started, started.input(), started.output(), started.error()) ? ATHENA : NO_SERVICE;
            }
            if (athena.standing() == Athena.WAITING) return ASKED;
            if (!ask) return NOT_ALLOWED;
            athena.request(CODE);
            return ASKED;
        } catch (RemoteException | RuntimeException none) {
            Log.i(TAG, "not through Athena: " + none.getMessage());
            return NO_SERVICE;
        }
    }

    private int throughShizuku(boolean ask) {
        try {
            if (!Shizuku.pingBinder() || Shizuku.isPreV11()) return NO_SERVICE;
            if (Shizuku.checkSelfPermission() != PackageManager.PERMISSION_GRANTED) {
                if (!ask) return NOT_ALLOWED;
                Shizuku.requestPermission(CODE);
                return ASKED;
            }
            IBinder binder = Shizuku.getBinder();
            IRemoteProcess started = IShizukuService.Stub.asInterface(binder).newProcess(new String[] {program}, null, null);
            return begin(started, started.getOutputStream(), started.getInputStream(), started.getErrorStream()) ? SHIZUKU : NO_SERVICE;
        } catch (RemoteException | RuntimeException none) {
            Log.i(TAG, "not through Shizuku: " + none.getMessage());
            return NO_SERVICE;
        }
    }

    /** Whether the program at the other end of these answers. */
    private boolean begin(Object started, ParcelFileDescriptor input, ParcelFileDescriptor output, ParcelFileDescriptor error) {
        try {
            error.close();
        } catch (IOException gone) {
            // Nothing is read from it either way.
        }
        int uid = attach(input.detachFd(), output.detachFd());
        if (uid < 0) return false;
        Log.i(TAG, "every process is seen, as " + uid);
        process = started;
        began = SystemClock.elapsedRealtime();
        return true;
    }

    /** Athena says it at once and at every change: allowed, refused, taken back, or run out. */
    @Override public void standing(long until) {
        look(false);
    }

    @Override public void answered(int code, boolean allowed) {
        look(false);
    }

    /** Sample through the program that reads and writes these, which are given away. The user it runs as, or -1. */
    private static native int attach(int input, int output);
    /** Whether one answers. */
    private static native boolean attached();
    private static native void access(int state);
}
