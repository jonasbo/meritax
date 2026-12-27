package io.github.jonasbo.meritax;

import android.app.AlarmManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;
import android.view.View;
import android.widget.RemoteViews;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * The day's result on the home screen.
 *
 * <p>Prices are only updated while the phone is in use. The alarm for that does not wake the
 * phone: when it is asleep, Android holds the alarm until the screen goes on.
 */
public class Widget extends AppWidgetProvider {
    private static final String CHECK = "io.github.jonasbo.meritax.CHECK";
    private static final String TAG = "meritax";
    private static final long MINUTE = 60_000;
    /** If an update never ends, for instance because the app is closed halfway. */
    private static final long RETRY = 15 * MINUTE;
    /** The time of the prices needs this much height, in dp. */
    private static final int THREE_LINES = 56;

    /** One thread, so that nothing is updated twice at the same time. */
    static final ExecutorService WORK = Executors.newSingleThreadExecutor();

    @Override
    public void onReceive(Context context, Intent intent) {
        if (CHECK.equals(intent.getAction())) {
            if (inUse(context)) {
                work(context);
            } else {
                // something else woke the phone up
                setAlarm(context, MINUTE);
            }
        } else {
            super.onReceive(context, intent);
        }
    }

    /** A widget was added, the phone started or the app was updated. */
    @Override
    public void onUpdate(Context context, AppWidgetManager manager, int[] ids) {
        work(context);
    }

    @Override
    public void onAppWidgetOptionsChanged(
            Context context, AppWidgetManager manager, int id, Bundle options) {
        work(context);
    }

    @Override
    public void onDisabled(Context context) {
        context.getSystemService(AlarmManager.class).cancel(alarm(context));
        context.getSystemService(JobScheduler.class).cancel(WidgetJob.ID);
    }

    private void work(Context context) {
        PendingResult pending = goAsync();
        Context app = context.getApplicationContext();
        WORK.execute(() -> {
            try {
                show(app);
            } finally {
                pending.finish();
            }
        });
    }

    /** Shows what is in the database now. */
    static void update(Context context) {
        Context app = context.getApplicationContext();
        WORK.execute(() -> show(app));
    }

    static boolean inUse(Context context) {
        return context.getSystemService(PowerManager.class).isInteractive();
    }

    /** Draws the widgets and plans the next update. Only for the thread of WORK. */
    private static void show(Context context) {
        AppWidgetManager manager = AppWidgetManager.getInstance(context);
        int[] ids = manager.getAppWidgetIds(new ComponentName(context, Widget.class));
        if (ids.length == 0) {
            return;
        }
        String[] glance;
        try {
            glance = Portfolio.glance(Portfolio.database(context));
        } catch (RuntimeException e) {
            Log.w(TAG, "the widget can't read the portfolio", e);
            setAlarm(context, RETRY);
            return;
        }
        for (int id : ids) {
            int height = manager.getAppWidgetOptions(id)
                    .getInt(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, THREE_LINES);
            manager.updateAppWidget(id, draw(context, glance, height >= THREE_LINES));
        }
        if (glance[4].isEmpty()) {
            return;
        }
        long wait = Long.parseLong(glance[4]) * 1000;
        if (wait > 0) {
            setAlarm(context, wait);
        } else if (inUse(context)) {
            setAlarm(context, RETRY);
            context.getSystemService(JobScheduler.class).schedule(
                    new JobInfo.Builder(WidgetJob.ID, new ComponentName(context, WidgetJob.class))
                            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                            .build());
        } else {
            setAlarm(context, MINUTE);
        }
    }

    private static RemoteViews draw(Context context, String[] glance, boolean withTime) {
        RemoteViews views = new RemoteViews(context.getPackageName(), R.layout.widget);
        views.setTextViewText(R.id.percent, glance[0]);
        views.setTextViewText(R.id.amount, glance[1]);
        views.setTextViewText(R.id.time, glance[2]);
        views.setViewVisibility(
                R.id.time, withTime && !glance[2].isEmpty() ? View.VISIBLE : View.GONE);
        int color = glance[3].equals("+") ? R.color.gain
                : glance[3].equals("-") ? R.color.loss : R.color.text;
        for (int text : new int[] {R.id.percent, R.id.amount}) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                // follows along when the phone turns dark
                views.setColor(text, "setTextColor", color);
            } else {
                views.setTextColor(text, context.getColor(color));
            }
        }
        Intent open = new Intent(context, MeritaxActivity.class)
                .setAction(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        views.setOnClickPendingIntent(R.id.widget,
                PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE));
        return views;
    }

    private static PendingIntent alarm(Context context) {
        Intent check = new Intent(context, Widget.class).setAction(CHECK);
        return PendingIntent.getBroadcast(context, 0, check, PendingIntent.FLAG_IMMUTABLE);
    }

    /**
     * Looks again within this many milliseconds of use. Android may be late by three quarters of
     * the time asked for, so this asks for a little over half. Looking early costs next to
     * nothing: it plans another look.
     */
    static void setAlarm(Context context, long wait) {
        long at = SystemClock.elapsedRealtime() + Math.max(MINUTE, wait * 4 / 7);
        context.getSystemService(AlarmManager.class)
                .set(AlarmManager.ELAPSED_REALTIME, at, alarm(context));
    }
}
