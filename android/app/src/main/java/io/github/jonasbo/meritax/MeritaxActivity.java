package io.github.jonasbo.meritax;

import android.annotation.TargetApi;
import android.app.KeyguardManager;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.res.Configuration;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.net.Uri;
import android.os.Build;
import android.os.CancellationSignal;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import java.io.IOException;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;

/**
 * Runs the Rust library, and does for it what only Java can. crates/app/src/platform/android.rs
 * calls these methods by name, from other threads than that of the activity.
 */
public class MeritaxActivity extends NativeActivity {
    private static final int PICK_FILE = 1;
    private static final int UNLOCK = 2;
    private static final String NOTHING = "";

    private final BlockingQueue<Boolean> unlocked = new ArrayBlockingQueue<>(1);
    private final BlockingQueue<String> picked = new ArrayBlockingQueue<>(1);

    /** Shows the system's file chooser. Returns the chosen file, or null. */
    public String pickFile() throws InterruptedException {
        picked.clear();
        runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    // cloud drives do not know our kind of file
                    .setType("*/*");
            try {
                startActivityForResult(intent, PICK_FILE);
            } catch (ActivityNotFoundException e) {
                picked.offer(NOTHING);
            }
        });
        String uri = picked.take();
        return uri.equals(NOTHING) ? null : uri;
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == UNLOCK) {
            unlocked.offer(result == RESULT_OK);
        }
        if (request != PICK_FILE) {
            return;
        }
        Uri uri = result == RESULT_OK && data != null ? data.getData() : null;
        if (uri == null) {
            picked.offer(NOTHING);
            return;
        }
        try {
            // so that it can be read again after a restart
            getContentResolver()
                    .takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } catch (SecurityException e) {
            // this provider only allows it now, and the user will have to choose again
        }
        picked.offer(uri.toString());
    }

    public byte[] readFile(String uri) throws IOException {
        return SharedFile.read(this, uri);
    }

    /** Shows new data in the widget. */
    public void updateWidget() {
        Widget.update(this);
    }

    /** Whether the phone has a screen lock. */
    public boolean canUnlock() {
        return getSystemService(KeyguardManager.class).isDeviceSecure();
    }

    /** Asks for a fingerprint or face, or else the phone's PIN, pattern or password. */
    public boolean unlock() throws InterruptedException {
        unlocked.clear();
        runOnUiThread(() -> {
            String title = getString(R.string.unlock);
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
                askOnOwnScreen(title);
            } else {
                askOnTop(title);
            }
        });
        return unlocked.take();
    }

    @TargetApi(Build.VERSION_CODES.R)
    private void askOnTop(String title) {
        new BiometricPrompt.Builder(this)
                .setTitle(title)
                .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK
                        | BiometricManager.Authenticators.DEVICE_CREDENTIAL)
                // a recognised face is enough, without another tap
                .setConfirmationRequired(false)
                .build()
                .authenticate(new CancellationSignal(), getMainExecutor(),
                        new BiometricPrompt.AuthenticationCallback() {
                            @Override
                            public void onAuthenticationSucceeded(
                                    BiometricPrompt.AuthenticationResult result) {
                                unlocked.offer(true);
                            }

                            @Override
                            public void onAuthenticationError(int code, CharSequence message) {
                                unlocked.offer(false);
                            }
                        });
    }

    @SuppressWarnings("deprecation") // only for the versions that have nothing better
    private void askOnOwnScreen(String title) {
        Intent intent = getSystemService(KeyguardManager.class)
                .createConfirmDeviceCredentialIntent(title, null);
        if (intent == null) {
            // the screen lock was just removed
            unlocked.offer(true);
        } else {
            startActivityForResult(intent, UNLOCK);
        }
    }

    /** Keeps the list of recent apps from showing the portfolio. */
    public void hideFromRecents(boolean hide) {
        runOnUiThread(() -> {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                setRecentsScreenshotEnabled(!hide);
            } else if (hide) {
                // also prevents screenshots, but there is no other way here
                getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
            } else {
                getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
            }
        });
    }

    public void openLink(String url) {
        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
    }

    /** Leaves the app as it is instead of ending it, also when only a list was open. */
    @Override
    @SuppressWarnings("deprecation") // the replacement needs a newer Android than we support
    public void onBackPressed() {
        moveTaskToBack(true);
    }

    /** The theme sets this at the start; this keeps it right when the phone turns dark. */
    @Override
    public void onConfigurationChanged(Configuration configuration) {
        super.onConfigurationChanged(configuration);
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            return;
        }
        WindowInsetsController bars = getWindow().getInsetsController();
        if (bars != null) {
            int night = configuration.uiMode & Configuration.UI_MODE_NIGHT_MASK;
            int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            bars.setSystemBarsAppearance(night == Configuration.UI_MODE_NIGHT_YES ? 0 : light, light);
        }
    }
}
