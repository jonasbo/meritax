package io.github.jonasbo.meritax;

import android.app.job.JobParameters;
import android.app.job.JobService;
import android.util.Log;
import java.io.IOException;

/** Updates the prices for the widget, once there is a connection. */
public class WidgetJob extends JobService {
    static final int ID = 1;

    @Override
    public boolean onStartJob(JobParameters parameters) {
        Widget.WORK.execute(() -> {
            // the connection may only be back when the phone is no longer in use
            if (Widget.inUse(this)) {
                refresh();
            }
            Widget.update(this);
            jobFinished(parameters, false);
        });
        return true;
    }

    /** The connection is gone. The widget has already planned another try. */
    @Override
    public boolean onStopJob(JobParameters parameters) {
        return false;
    }

    private void refresh() {
        String database = Portfolio.database(this);
        try {
            String file = Portfolio.sharedFile(database);
            byte[] shared = null;
            try {
                shared = file == null ? null : SharedFile.read(this, file);
            } catch (IOException | RuntimeException e) {
                // the app explains this; the prices can still be updated
                Log.w("meritax", "the shared file can't be read", e);
            }
            Portfolio.refresh(database, shared);
        } catch (RuntimeException e) {
            Log.w("meritax", "the widget can't update the prices", e);
        }
    }
}
