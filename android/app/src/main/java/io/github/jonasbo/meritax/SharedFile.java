package io.github.jonasbo.meritax;

import android.content.Context;
import android.net.Uri;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;

/** The file that the PC shares. */
final class SharedFile {
    /** Far more than a portfolio needs; keeps a wrong choice from filling the memory. */
    private static final int LARGEST = 64 * 1024 * 1024;

    private SharedFile() {}

    /** The content of a chosen file. A cloud drive downloads it first. */
    static byte[] read(Context context, String uri) throws IOException {
        try (InputStream in = context.getContentResolver().openInputStream(Uri.parse(uri))) {
            if (in == null) {
                return null;
            }
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[64 * 1024];
            int count;
            while ((count = in.read(buffer)) >= 0) {
                if (out.size() + count > LARGEST) {
                    throw new IOException("too large");
                }
                out.write(buffer, 0, count);
            }
            return out.toByteArray();
        }
    }
}
