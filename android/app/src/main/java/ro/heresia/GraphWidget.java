package ro.heresia;

import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.os.Bundle;
import android.util.DisplayMetrics;
import android.widget.RemoteViews;

/**
 * The quick graphs on the home screen: the processor and the memory of the last minutes. {@link GraphService} draws them
 * while the screen is on; a press opens Heresia.
 */
public final class GraphWidget extends AppWidgetProvider {
    /** What the graphs are drawn in, as in the window: the accent, and the colour of the memory. */
    private static final int CPU = 0xFFA5DD62, MEMORY = 0xFF7F9CF5;
    private static final int GROUND = 0xF2050705, TEXT = 0xFFE8EDE6, MUTED = 0xFF8E978B, GRID = 0x22FFFFFF;

    @Override public void onReceive(Context context, Intent intent) {
        super.onReceive(context, intent);
        // After the phone started nobody updates a widget that has no period of its own.
        if (Intent.ACTION_BOOT_COMPLETED.equals(intent.getAction()) && shown(context).length > 0) GraphService.start(context);
    }

    @Override public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        draw(context, GraphService.HISTORY);
        GraphService.start(context);
    }

    @Override public void onAppWidgetOptionsChanged(Context context, AppWidgetManager manager, int id, Bundle options) {
        draw(context, GraphService.HISTORY);
    }

    @Override public void onDisabled(Context context) {
        GraphService.stop(context);
    }

    private static int within(int value, int least, int most) {
        return Math.max(least, Math.min(value, most));
    }

    static int[] shown(Context context) {
        return AppWidgetManager.getInstance(context).getAppWidgetIds(new ComponentName(context, GraphWidget.class));
    }

    /** Has the launcher ask the person where to put one; false where it takes none from an application. */
    static boolean offer(Context context) {
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        return manager.isRequestPinAppWidgetSupported() && manager.requestPinAppWidget(new ComponentName(context, GraphWidget.class), null, null);
    }

    /** Draws the widgets there are, each at its own size. */
    static void draw(Context context, History history) {
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        DisplayMetrics screen = context.getResources().getDisplayMetrics();
        PendingIntent open = PendingIntent.getActivity(context, 0, new Intent(context, HeresiaActivity.class), PendingIntent.FLAG_IMMUTABLE);
        for (int id : shown(context)) {
            Bundle size = manager.getAppWidgetOptions(id);
            // As it is held upright. A picture goes to the launcher whole, so it is kept small.
            int width = within(Math.round(size.getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, 180) * screen.density), 160, 1200);
            int height = within(Math.round(size.getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, 110) * screen.density), 80, 700);
            RemoteViews view = new RemoteViews(context.getPackageName(), R.layout.graphs);
            Bitmap picture = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
            paint(new Canvas(picture), width, height, screen.density, history);
            view.setImageViewBitmap(R.id.graphs, picture);
            view.setContentDescription(R.id.graphs, history.words());
            view.setOnClickPendingIntent(R.id.graphs, open);
            manager.updateAppWidget(id, view);
            picture.recycle();
        }
    }

    private static void paint(Canvas canvas, int width, int height, float unit, History history) {
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setColor(GROUND);
        canvas.drawRoundRect(0, 0, width, height, 20 * unit, 20 * unit, paint);
        float edge = 12 * unit, gap = 8 * unit;
        boolean cpu = history.knowsCpu();
        float each = cpu ? (height - 2 * edge - gap) / 2 : height - 2 * edge;
        float top = edge;
        if (cpu) {
            graph(canvas, paint, edge, top, width - 2 * edge, each, unit, "CPU", history.last(0), history.cpu, history.count, CPU);
            top += each + gap;
        }
        graph(canvas, paint, edge, top, width - 2 * edge, each, unit, "Memory", history.memoryWords(), history.memory, history.count, MEMORY);
    }

    private static void graph(Canvas canvas, Paint paint, float x, float y, float width, float height, float unit, String name, String value,
            float[] values, int count, int color) {
        float words = Math.min(15 * unit, height / 3);
        paint.setShader(null);
        paint.setStyle(Paint.Style.FILL);
        paint.setTextSize(words * 0.85f);
        paint.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        paint.setTextAlign(Paint.Align.LEFT);
        paint.setColor(MUTED);
        canvas.drawText(name, x, y + words * 0.85f, paint);
        paint.setTextAlign(Paint.Align.RIGHT);
        paint.setColor(TEXT);
        canvas.drawText(value, x + width, y + words * 0.85f, paint);
        float top = y + words * 1.35f, bottom = y + height;
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(Math.max(1, unit * 0.75f));
        paint.setColor(GRID);
        canvas.drawLine(x, bottom, x + width, bottom, paint);
        canvas.drawLine(x, top, x + width, top, paint);
        if (count < 2) return;
        // The newest at the right edge, as in the window.
        float step = width / (values.length - 1);
        Path line = new Path();
        float at = 0;
        boolean open = false;
        for (int n = 0; n < count; n++) {
            float share = values[n];
            if (share < 0) continue;
            at = x + width - (count - 1 - n) * step;
            float level = bottom - Math.min(1, share) * (bottom - top);
            if (open) line.lineTo(at, level);
            else line.moveTo(at, level);
            open = true;
        }
        if (!open) return;
        paint.setStrokeWidth(1.8f * unit);
        paint.setStrokeJoin(Paint.Join.ROUND);
        paint.setColor(color);
        canvas.drawPath(line, paint);
        Path under = new Path(line);
        under.lineTo(at, bottom);
        under.lineTo(x + width - (count - 1) * step, bottom);
        under.close();
        paint.setStyle(Paint.Style.FILL);
        paint.setShader(new LinearGradient(0, top, 0, bottom, color & 0x55FFFFFF, color & 0x08FFFFFF, Shader.TileMode.CLAMP));
        canvas.drawPath(under, paint);
        paint.setShader(null);
    }

    /** The last measurements, the oldest first. */
    static final class History {
        private static final int MOST = 60;
        /** Shares of all there is, from 0 to 1; less than 0 where it is not known. */
        final float[] cpu = new float[MOST], memory = new float[MOST];
        int count;
        private long total;

        synchronized void add(float processor, float used, long megabytes) {
            if (count == MOST) {
                System.arraycopy(cpu, 1, cpu, 0, MOST - 1);
                System.arraycopy(memory, 1, memory, 0, MOST - 1);
                count--;
            }
            cpu[count] = processor;
            memory[count++] = used;
            total = megabytes;
        }

        boolean knowsCpu() {
            for (int n = 0; n < count; n++) if (cpu[n] >= 0) return true;
            return false;
        }

        String last(int least) {
            return count == 0 || cpu[count - 1] < least ? "–" : Math.round(cpu[count - 1] * 100) + "%";
        }

        String memoryWords() {
            if (count == 0 || memory[count - 1] < 0) return "–";
            return String.format(java.util.Locale.getDefault(), "%.1f / %.1f GiB", memory[count - 1] * total / 1024f, total / 1024f);
        }

        String words() {
            return (knowsCpu() ? "CPU " + last(0) + ", " : "") + "Memory " + memoryWords();
        }
    }
}
