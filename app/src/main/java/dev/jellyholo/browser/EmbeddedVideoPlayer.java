package dev.jellyholo.browser;

import android.content.Context;
import android.graphics.SurfaceTexture;
import android.media.AudioAttributes;
import android.media.MediaPlayer;
import android.media.PlaybackParams;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.Surface;
import android.webkit.CookieManager;

import java.util.HashMap;
import java.util.Map;

/**
 * Embedded Holo Video (`video-rs`) playback engine inside Holo Browser:
 * decodes HTTP/HTTPS/HLS/file video streams straight into Rust's GL_TEXTURE_EXTERNAL_OES
 * via SurfaceTexture with zero CPU frame copies.
 */
public final class EmbeddedVideoPlayer {
    private static final String TAG = "HoloVideoEmb";

    public interface Listener {
        void onFrameAvailable();
        void onStatus(boolean playing, long posMs, long durMs, int vw, int vh, String error);
        void onCompleted();
    }

    private final Context ctx;
    private final Listener listener;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Object texLock = new Object();

    private SurfaceTexture surfaceTexture;
    private Surface surface;
    private MediaPlayer mp;
    private boolean prepared = false;
    private boolean active = false;
    private String currentTitle = "";
    private String currentHost = "";
    private float currentSpeed = 1.0f;
    private long pendingSeekMs = 0;
    private String deferredSourceUrl = null;
    private String deferredPageUrl = null;
    private String deferredTitle = null;
    private long deferredStartMs = 0;

    private final Runnable ticker = new Runnable() {
        @Override
        public void run() {
            if (!active) return;
            pushStatus("");
            main.postDelayed(this, 250);
        }
    };

    public EmbeddedVideoPlayer(Context context, Listener listener) {
        this.ctx = context.getApplicationContext();
        this.listener = listener;
    }

    public boolean isActive() {
        return active;
    }

    public String currentTitle() { return currentTitle; }
    public String currentHost() { return currentHost; }
    public float currentSpeed() { return currentSpeed; }

    /** Called once the Rust GL thread creates its GL_TEXTURE_EXTERNAL_OES texture. */
    public void attachOesTexture(int oesTexId) {
        String dSrc;
        String dPage;
        String dTitle;
        long dStart;
        synchronized (texLock) {
            releaseSurfaceLocked();
            surfaceTexture = new SurfaceTexture(oesTexId);
            surfaceTexture.setOnFrameAvailableListener(st -> listener.onFrameAvailable());
            surface = new Surface(surfaceTexture);
            if (mp != null) {
                try { mp.setSurface(surface); } catch (Throwable ignored) {}
            }
            dSrc = deferredSourceUrl;
            dPage = deferredPageUrl;
            dTitle = deferredTitle;
            dStart = deferredStartMs;
            deferredSourceUrl = null;
        }
        if (dSrc != null) {
            open(dSrc, dPage, dTitle, dStart);
        }
    }

    /** Called directly on the Rust GL thread right before VideoPass::draw. */
    public boolean updateTexImage(float[] outMatrix) {
        synchronized (texLock) {
            if (surfaceTexture == null) return false;
            try {
                surfaceTexture.updateTexImage();
                surfaceTexture.getTransformMatrix(outMatrix);
                return true;
            } catch (Throwable t) {
                return false;
            }
        }
    }

    public void open(String sourceUrl, String pageUrl, String title, long startMs) {
        main.post(() -> {
            closeInternal();
            if (sourceUrl == null || sourceUrl.isEmpty()) {
                listener.onStatus(false, 0, 0, 0, 0, "Empty stream URL");
                return;
            }
            synchronized (texLock) {
                if (surface == null || !surface.isValid()) {
                    deferredSourceUrl = sourceUrl;
                    deferredPageUrl = pageUrl;
                    deferredTitle = title;
                    deferredStartMs = startMs;
                    return;
                }
            }
            active = true;
            prepared = false;
            currentSpeed = 1.0f;
            pendingSeekMs = Math.max(0, startMs);
            currentTitle = title != null && !title.isEmpty() ? title : "Holo Video";
            currentHost = "";
            try {
                Uri u = Uri.parse(pageUrl != null && !pageUrl.isEmpty() ? pageUrl : sourceUrl);
                if (u.getHost() != null) currentHost = u.getHost();
            } catch (Throwable ignored) {}

            try {
                MediaPlayer p = new MediaPlayer();
                mp = p;
                p.setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build());
                synchronized (texLock) {
                    if (surface != null && surface.isValid()) {
                        p.setSurface(surface);
                    }
                }
                if (sourceUrl.startsWith("http://") || sourceUrl.startsWith("https://")) {
                    Map<String, String> headers = new HashMap<>();
                    headers.put("User-Agent", "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 Chrome/131.0.0.0 Mobile Safari/537.36");
                    if (pageUrl != null && (pageUrl.startsWith("http://") || pageUrl.startsWith("https://"))) {
                        headers.put("Referer", pageUrl);
                        try {
                            Uri pu = Uri.parse(pageUrl);
                            if (pu.getScheme() != null && pu.getHost() != null) {
                                headers.put("Origin", pu.getScheme() + "://" + pu.getHost());
                            }
                        } catch (Throwable ignored) {}
                    }
                    try {
                        String ck = CookieManager.getInstance().getCookie(sourceUrl);
                        if (ck != null && !ck.isEmpty()) headers.put("Cookie", ck);
                    } catch (Throwable ignored) {}
                    p.setDataSource(ctx, Uri.parse(sourceUrl), headers);
                } else {
                    String path = sourceUrl.startsWith("file://") ? Uri.parse(sourceUrl).getPath() : sourceUrl;
                    p.setDataSource(path != null ? path : sourceUrl);
                }

                p.setOnPreparedListener(m -> {
                    if (mp != m) return;
                    prepared = true;
                    if (pendingSeekMs > 0) {
                        seekInternal(m, pendingSeekMs);
                    }
                    m.start();
                    pushStatus("");
                    main.removeCallbacks(ticker);
                    main.postDelayed(ticker, 250);
                });
                p.setOnVideoSizeChangedListener((m, w, h) -> {
                    if (mp == m) pushStatus("");
                });
                p.setOnCompletionListener(m -> {
                    if (mp == m) {
                        pushStatus("");
                        listener.onCompleted();
                    }
                });
                p.setOnErrorListener((m, what, extra) -> {
                    if (mp == m) {
                        Log.w(TAG, "MediaPlayer error what=" + what + " extra=" + extra);
                        prepared = false;
                        listener.onStatus(false, 0, 0, 0, 0, "Playback error (" + what + "/" + extra + ")");
                    }
                    return true;
                });
                p.prepareAsync();
            } catch (Throwable t) {
                Log.w(TAG, "open failed", t);
                listener.onStatus(false, 0, 0, 0, 0, t.getMessage() != null ? t.getMessage() : "Could not open stream");
            }
        });
    }

    public void togglePlay() {
        main.post(() -> {
            if (mp == null || !prepared) return;
            try {
                if (mp.isPlaying()) {
                    mp.pause();
                } else {
                    int dur = mp.getDuration();
                    int pos = mp.getCurrentPosition();
                    if (dur > 0 && pos >= dur - 300) {
                        seekInternal(mp, 0);
                    }
                    mp.start();
                }
                pushStatus("");
            } catch (Throwable ignored) {}
        });
    }

    public void replay() {
        main.post(() -> {
            if (mp == null || !prepared) return;
            try {
                seekInternal(mp, 0);
                mp.start();
                pushStatus("");
            } catch (Throwable ignored) {}
        });
    }

    public void seekTo(long posMs) {
        main.post(() -> {
            if (mp == null || !prepared) return;
            seekInternal(mp, Math.max(0, posMs));
            pushStatus("");
        });
    }

    public void seekBy(long deltaMs) {
        main.post(() -> {
            if (mp == null || !prepared) return;
            long target = Math.max(0, mp.getCurrentPosition() + deltaMs);
            long dur = mp.getDuration();
            if (dur > 0) target = Math.min(target, dur);
            seekInternal(mp, target);
            pushStatus("");
        });
    }

    public void setSpeed(float speed) {
        main.post(() -> {
            currentSpeed = Math.max(0.25f, Math.min(3.0f, speed));
            if (mp == null || !prepared) return;
            try {
                boolean wasPlaying = mp.isPlaying();
                PlaybackParams pp = mp.getPlaybackParams();
                pp.setSpeed(currentSpeed);
                mp.setPlaybackParams(pp);
                if (!wasPlaying) mp.pause();
                pushStatus("");
            } catch (Throwable ignored) {}
        });
    }

    public void close() {
        main.post(this::closeInternal);
    }

    private void closeInternal() {
        active = false;
        prepared = false;
        synchronized (texLock) { deferredSourceUrl = null; }
        main.removeCallbacks(ticker);
        if (mp != null) {
            try { mp.stop(); } catch (Throwable ignored) {}
            try { mp.reset(); } catch (Throwable ignored) {}
            try { mp.release(); } catch (Throwable ignored) {}
            mp = null;
        }
    }

    public void release() {
        close();
        synchronized (texLock) {
            releaseSurfaceLocked();
        }
    }

    private void releaseSurfaceLocked() {
        if (surface != null) {
            try { surface.release(); } catch (Throwable ignored) {}
            surface = null;
        }
        if (surfaceTexture != null) {
            try { surfaceTexture.release(); } catch (Throwable ignored) {}
            surfaceTexture = null;
        }
    }

    private void seekInternal(MediaPlayer m, long posMs) {
        try {
            if (Build.VERSION.SDK_INT >= 26) {
                m.seekTo(posMs, MediaPlayer.SEEK_CLOSEST);
            } else {
                m.seekTo((int) posMs);
            }
        } catch (Throwable ignored) {}
    }

    private void pushStatus(String err) {
        if (mp == null || !prepared) return;
        try {
            listener.onStatus(
                    mp.isPlaying(),
                    mp.getCurrentPosition(),
                    mp.getDuration(),
                    mp.getVideoWidth(),
                    mp.getVideoHeight(),
                    err
            );
        } catch (Throwable ignored) {}
    }
}
