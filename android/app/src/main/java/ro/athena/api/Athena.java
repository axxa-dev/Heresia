package ro.athena.api;

import android.content.Context;
import android.content.ContentProviderClient;
import android.content.ComponentName;
import android.content.ServiceConnection;
import android.content.pm.PackageManager;
import android.content.pm.ProviderInfo;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.os.RemoteException;

import java.io.InputStream;
import java.io.OutputStream;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Athena's own privileged service, for an app. Nothing has to be declared in the app's manifest: the library adds the one line
 * Android needs to see the Athena app. The person decides in Athena whether this app may use it, and for how long.
 *
 * <pre>
 * Athena athena = Athena.connect(context);                       // throws when Athena or its service is not there
 * athena.listen(new Athena.Listener() {                          // where this app stands, now and at every change
 *     public void standing(long until) { ... }
 *     public void answered(int code, boolean allowed) { ... }
 * });
 * if (athena.standing() == Athena.NOT_ALLOWED) athena.request(1);
 * // Wait for approval and check allowed() before starting work.
 * </pre>
 */
public final class Athena {
    /** The single native Binder contract shared by the client and the privileged service. */
    public static final int VERSION = 1;
    /** Where the Athena app hands out the service. */
    public static final String AUTHORITY = "ro.athena.api";
    private static final String MANAGER = "ro.athena";

    /** -1: not allowed, and nobody is being asked (never asked, or the person said no): {@link #request(int)} asks. */
    public static final long NOT_ALLOWED = -1;
    /** 0: the person is being asked. */
    public static final long WAITING = 0;
    /** Allowed until revoked. */
    public static final long FOREVER = Long.MAX_VALUE;

    /** What the service tells this app. Called on the main thread. */
    public interface Listener {
        /** Where this app stands: {@link #NOT_ALLOWED}, {@link #WAITING}, or allowed until that moment (ms since the epoch). */
        void standing(long until);

        /** The answer to {@link #request(int)}. */
        void answered(int code, boolean allowed);
    }

    private final Context context;
    private final IAthenaService service;
    private final int serverVersion;
    private IAthenaClient.Stub client;

    private Athena(Context context, IAthenaService service, int serverVersion) {
        this.context = context.getApplicationContext();
        this.service = service;
        this.serverVersion = serverVersion;
    }

    /**
     * The service, from the Athena app. Throws {@link IllegalStateException} with the reason when Athena is not installed, its
     * privileged service is not running, or it does not implement the complete contract. This checks the package name,
     * not the publisher. Use {@link #connect(Context, byte[])} when the publisher is known.
     */
    public static Athena connect(Context context) {
        return connectChecked(context, null);
    }

    /**
     * Require the manager's app signing certificate (32 raw SHA-256 bytes, not the Play upload certificate).
     * Android also accepts a verified signing lineage. A mismatch fails without requesting a Binder.
     */
    public static Athena connect(Context context, byte[] signingSha256) {
        if (signingSha256 == null || signingSha256.length != 32) {
            throw new IllegalArgumentException("Expected a SHA-256 signing certificate digest");
        }
        return connectChecked(context, signingSha256.clone());
    }

    private static void verifyProvider(PackageManager packages, byte[] signingSha256) {
        ProviderInfo owner = packages.resolveContentProvider(AUTHORITY, 0);
        if (owner == null) {
            throw new IllegalStateException("Athena is not installed or not visible");
        }
        if (!MANAGER.equals(owner.packageName) || (signingSha256 != null
                && !packages.hasSigningCertificate(MANAGER, signingSha256, PackageManager.CERT_INPUT_SHA256))) {
            throw new SecurityException("Untrusted Athena provider");
        }
    }

    private static Athena connectChecked(Context context, byte[] signingSha256) {
        Bundle reply;
        PackageManager packages = context.getPackageManager();
        // Acquiring a client can start the provider, even before the first call.
        verifyProvider(packages, signingSha256);
        try (ContentProviderClient provider = context.getContentResolver()
                .acquireContentProviderClient(Uri.parse("content://" + AUTHORITY))) {
            if (provider == null) {
                throw new IllegalStateException("Athena is not installed or not visible");
            }
            // A package can change while Android opens the connection.
            verifyProvider(packages, signingSha256);
            reply = provider.call("service", null, null);
        } catch (RemoteException e) {
            throw new IllegalStateException("Athena's provider went away", e);
        }
        if (reply == null) {
            throw new IllegalStateException("Athena did not answer");
        }
        IBinder binder = reply.getBinder("service");
        if (binder == null) {
            String error = reply.getString("error");
            throw new IllegalStateException(error == null ? "Athena gave no service" : error);
        }
        IAthenaService service = IAthenaService.Stub.asInterface(binder);
        int version;
        try {
            version = service.version();
            // Early development builds also reported 1 before the binding operations existed.
            Bundle about = version == VERSION ? service.describe() : null;
            if (about == null || !about.getBoolean("userServices")) {
                throw new IllegalStateException("Invalid Athena service version: update Athena and restart its service");
            }
        } catch (RemoteException e) {
            throw new IllegalStateException("Athena's service went away", e);
        }
        return new Athena(context, service, version);
    }

    /** The interface itself, for what this class does not wrap. */
    public IAthenaService service() {
        return service;
    }

    /** "uid", "pid", "selinux", "sdk", "version", "userServices". */
    public Bundle describe() throws RemoteException {
        return service.describe();
    }

    /** Where this app stands now, without asking anyone. */
    public long standing() throws RemoteException {
        return service.standing();
    }

    /** Whether this app may use the service now. */
    public boolean allowed() throws RemoteException {
        long until = service.standing();
        return until == FOREVER || until > System.currentTimeMillis();
    }

    /** Hear where this app stands, now and at every change, and the answers to {@link #request(int)}. */
    public synchronized void listen(Listener listener) throws RemoteException {
        Handler main = new Handler(Looper.getMainLooper());
        client = new IAthenaClient.Stub() {
            @Override
            public void standing(long until) {
                main.post(() -> listener.standing(until));
            }

            @Override
            public void answered(int code, boolean allowed) {
                main.post(() -> listener.answered(code, allowed));
            }
        };
        service.attach(context.getPackageName(), client);
    }

    /** Ask the person to allow this app; the answer comes to the listener. Call {@link #listen} first. */
    public void request(int code) throws RemoteException {
        service.request(code);
    }

    /** Run `command` with the service's rights; no shell unless asked for ("sh", "-c", "…"). */
    public Process exec(String... command) throws RemoteException {
        return exec(command, null, null);
    }

    public Process exec(String[] command, String[] environment, String directory) throws RemoteException {
        return new RemoteProcess(service.exec(command, environment, directory));
    }

    /** Version reported by the connected service, for diagnostics. */
    public int serverVersion() {
        return serverVersion;
    }

    /**
     * Bind a public Binder class in this app's APK after listen() and explicit approval. It must
     * have a public Context or no-argument constructor. Callbacks arrive on the main thread.
     * Hold the returned binding until done and close it even if startup is still pending.
     */
    public Binding bindUserService(Class<? extends Binder> type, ServiceConnection connection)
            throws RemoteException {
        if (type == null || connection == null) throw new IllegalArgumentException("Missing service or connection");
        Binding binding = new Binding(service, new ComponentName(context, type), connection);
        binding.bind();
        return binding;
    }

    /** A single registration. Explicit close is idempotent and suppresses queued callbacks. */
    public static final class Binding implements AutoCloseable {
        private final IAthenaService service;
        private final ComponentName component;
        private final ServiceConnection listener;
        private final Handler main = new Handler(Looper.getMainLooper());
        private final AtomicBoolean closed = new AtomicBoolean();
        private boolean connected;
        private final IBinder.DeathRecipient death = this::lost;
        private final IAthenaUserServiceConnection.Stub callback = new IAthenaUserServiceConnection.Stub() {
            @Override public void connected(IBinder binder) {
                main.post(() -> {
                    if (closed.get() || connected) return;
                    connected = true;
                    listener.onServiceConnected(component, binder);
                });
            }

            @Override public void disconnected() {
                lost();
            }
        };

        private Binding(IAthenaService service, ComponentName component, ServiceConnection listener) {
            this.service = service;
            this.component = component;
            this.listener = listener;
        }

        private void bind() throws RemoteException {
            service.asBinder().linkToDeath(death, 0);
            try {
                service.bindUserService(component.getClassName(), callback);
            } catch (RemoteException | RuntimeException error) {
                detach();
                throw error;
            }
        }

        private void lost() {
            main.post(() -> {
                if (!detach()) return;
                if (connected) listener.onServiceDisconnected(component);
                else listener.onNullBinding(component);
            });
        }

        private boolean detach() {
            if (!closed.compareAndSet(false, true)) return false;
            service.asBinder().unlinkToDeath(death, 0);
            return true;
        }

        @Override public void close() throws RemoteException {
            if (detach()) service.unbindUserService(component.getClassName(), callback);
        }
    }

    /** The system service `name`, every call on it made by the service: use it as the real one. */
    public IBinder systemService(String name) throws RemoteException {
        return service.systemService(name);
    }

    /** Any Binder this app holds, every call on it made by the service. */
    public IBinder wrap(IBinder target) throws RemoteException {
        return service.wrap(target);
    }

    public String systemProperty(String name, String fallback) throws RemoteException {
        return service.systemProperty(name, fallback);
    }

    public void setSystemProperty(String name, String value) throws RemoteException {
        service.setSystemProperty(name, value);
    }

    /** A process the service runs, as a {@link Process}. */
    private static final class RemoteProcess extends Process {
        private final IAthenaProcess remote;
        private final OutputStream input;
        private final InputStream output;
        private final InputStream error;

        RemoteProcess(IAthenaProcess remote) throws RemoteException {
            this.remote = remote;
            this.input = new ParcelFileDescriptor.AutoCloseOutputStream(remote.input());
            this.output = new ParcelFileDescriptor.AutoCloseInputStream(remote.output());
            this.error = new ParcelFileDescriptor.AutoCloseInputStream(remote.error());
        }

        @Override
        public OutputStream getOutputStream() {
            return input;
        }

        @Override
        public InputStream getInputStream() {
            return output;
        }

        @Override
        public InputStream getErrorStream() {
            return error;
        }

        @Override
        public int waitFor() throws InterruptedException {
            try {
                return remote.waitFor();
            } catch (RemoteException e) {
                throw new IllegalStateException(e);
            }
        }

        @Override
        public boolean waitFor(long timeout, TimeUnit unit) throws InterruptedException {
            try {
                return remote.waitForMillis(unit.toMillis(timeout));
            } catch (RemoteException e) {
                throw new IllegalStateException(e);
            }
        }

        @Override
        public int exitValue() {
            try {
                return remote.exitValue();
            } catch (RemoteException e) {
                throw new IllegalStateException(e);
            }
        }

        @Override
        public boolean isAlive() {
            try {
                return remote.alive();
            } catch (RemoteException e) {
                return false;
            }
        }

        @Override
        public void destroy() {
            try {
                remote.destroy();
            } catch (RemoteException e) {
                // Gone already.
            }
        }
    }
}
