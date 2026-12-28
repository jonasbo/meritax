package io.github.jonasbo.meritax;

import android.content.Context;

/** The part of the Rust library that works without the app being open. See crates/android. */
final class Portfolio {
    static {
        System.loadLibrary("meritax");
    }

    private Portfolio() {}

    static String database(Context context) {
        return context.getFilesDir() + "/meritax.db";
    }

    /**
     * The day's result as four texts: percent, amount, whether it is a gain ("+"), a loss ("-"),
     * waiting for newer prices ("?") or none of these (""), and the seconds until prices can be updated, or "" if never.
     */
    static native String[] glance(String database);

    /** The address of the file that the PC shares, or null. */
    static native String sharedFile(String database);

    /** Takes over the content of that file, if any, and gets prices when they are due. */
    static native void refresh(String database, byte[] shared);
}
