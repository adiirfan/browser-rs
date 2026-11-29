package dev.jellyholo.browser;

import android.content.Context;

/** Lazy-loaded JNI bridge to the Rust BitTorrent engine (`libjellytorrent.so`, librqbit). */
public final class NativeTorrent {
    private static volatile boolean loaded = false;

    public static synchronized boolean ensureLoaded(Context ctx) {
        if (loaded) return true;
        try {
            System.loadLibrary("jellytorrent");
            nativeInit(ctx.getApplicationContext());
            loaded = true;
            return true;
        } catch (Throwable t) {
            return false;
        }
    }

    public static native boolean nativeInit(Context context);
    public static native String nativeStart(String folder, String stateDir, int port, int downLimit, int upLimit);
    public static native void nativeStop();
    public static native String nativeAddMagnet(String uri);
    public static native String nativeAddUrl(String url);
    public static native String nativeAddBytes(byte[] bytes);
    public static native boolean nativePause(int id);
    public static native boolean nativeResume(int id);
    public static native boolean nativeRemove(int id, boolean deleteFiles);
    public static native boolean nativeSelectFiles(int id, int[] files);
    public static native void nativeSetLimits(int downLimit, int upLimit);
    public static native int nativeListenPort();
    public static native String nativeStats();
}
