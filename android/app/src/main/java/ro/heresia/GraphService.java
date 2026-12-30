package ro.heresia;

import android.app.ActivityManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

/** Measures for the graphs on the home screen, only while the screen is on and only while there are any. */
public final class GraphService extends Service {
    static {
        System.loadLibrary("heresia_android");
    }

    static final GraphWidget.History HISTORY = new GraphWidget.History();
    private static final long EVERY = 2_000;
    private static final int NOTE = 1;
    private static final String CHANNEL = "graphs";

    private HandlerThread thread;
    private Handler beside;
    private final Runnable measure = this::measure;
    private final BroadcastReceiver screen = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            beside.removeCallbacks(measure);
            if (Intent.ACTION_SCREEN_ON.equals(intent.getAction())) beside.post(measure);
        }
    };

    static void start(Context context) {
        try {
            context.startForegroundService(new Intent(context, GraphService.class));
        } catch (IllegalStateException refused) {
            // Android starts none from the background; a press on the widget opens the application, which does.
            Log.i("Heresia", "the graphs wait until Heresia is opened");
        }
    }

    static void stop(Context context) {
        context.stopService(new Intent(context, GraphService.class));
    }

    @Override public void onCreate() {
        super.onCreate();
        NotificationManager notes = getSystemService(NotificationManager.class);
        NotificationChannel channel = new NotificationChannel(CHANNEL, "Graphs on the home screen", NotificationManager.IMPORTANCE_MIN);
        channel.setShowBadge(false);
        notes.createNotificationChannel(channel);
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, HeresiaActivity.class), PendingIntent.FLAG_IMMUTABLE);
        Notification note = new Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.note).setContentTitle("Graphs on the home screen")
                .setContentText("They end when the widget is removed.").setContentIntent(open).setOngoing(true).build();
        startForeground(NOTE, note);
        // The processor of the whole phone is told only to the rights of a service.
        Rights.of(getApplicationContext()).look(false);
        thread = new HandlerThread("heresia-graphs");
        thread.start();
        beside = new Handler(thread.getLooper());
        IntentFilter turns = new IntentFilter(Intent.ACTION_SCREEN_ON);
        turns.addAction(Intent.ACTION_SCREEN_OFF);
        registerReceiver(screen, turns);
        if (getSystemService(PowerManager.class).isInteractive()) {
            // The first answer is of no time at all; it only begins the next one.
            beside.post(GraphService::processor);
            beside.postDelayed(measure, EVERY);
        }
    }

    @Override public int onStartCommand(Intent intent, int flags, int id) {
        if (GraphWidget.shown(this).length == 0) stopSelf();
        return START_STICKY;
    }

    @Override public void onDestroy() {
        unregisterReceiver(screen);
        thread.quitSafely();
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) {
        return null;
    }

    private void measure() {
        // The processor in thousandths, or -1.
        int processor = processor();
        ActivityManager.MemoryInfo memory = new ActivityManager.MemoryInfo();
        getSystemService(ActivityManager.class).getMemoryInfo(memory);
        HISTORY.add(processor < 0 ? -1 : processor / 1000f, 1 - (float) memory.availMem / memory.totalMem, memory.totalMem >> 20);
        GraphWidget.draw(this, HISTORY);
        beside.postDelayed(measure, EVERY);
    }

    private static native int processor();
}
