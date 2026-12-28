package dev.jellyholo.browser;

import android.Manifest;
import android.app.Activity;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.SurfaceTexture;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.hardware.display.DisplayManager;
import android.media.AudioManager;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.net.http.SslCertificate;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.Base64;
import android.util.Log;
import android.view.Display;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.webkit.CookieManager;
import android.webkit.GeolocationPermissions;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.URLUtil;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.webkit.Profile;
import androidx.webkit.ProfileStore;
import androidx.webkit.WebViewCompat;
import androidx.webkit.WebViewFeature;

import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicLong;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Thin zero-dependency Android host for Holo Browser v2.0:
 * - Full-screen Rust OpenGL ES 3.0 SurfaceView (Dark Holo chrome, tabs, bookmarks, history, downloads, adblock, settings)
 * - System Chromium WebView instances positioned cleanly inside the viewport between top/bottom Holo bars
 * - In-process Rust adblock-rust engine + Element Picker + Downloads + SSL Inspector
 */
public class MainActivity extends Activity {
    static { System.loadLibrary("holobrowser"); }

    private static final String TAG = "HoloBrowser";
    private static final String INCOGNITO_PROFILE = "incognito";
    private static final String DESKTOP_UA =
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    private static final int REQ_FILE_CHOOSER = 201;
    private static final int REQ_GEO_PERMISSION = 202;
    private static final int REQ_WEB_PERMISSION = 203;
    private static final Pattern SHARED_WEB_LINK =
            Pattern.compile("https?://[^\\s<>\"\\p{Cntrl}]+", Pattern.CASE_INSENSITIVE);

    private ManagedDownloads managedDownloads;
    private final Map<Long, WebView> blobDownloadViews = new HashMap<>();
    private long nextBlobToken = 1L;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService netPool = Executors.newFixedThreadPool(4);
    private final AtomicLong suggestSeq = new AtomicLong(0);
    private Runnable pendingSuggest = null;
    private final Map<Long, WebView> webViews = new HashMap<>();
    private final Set<Long> incognitoTabs = new HashSet<>();
    private final Map<Long, WebView> pendingPopups = new HashMap<>();
    private final Map<Long, TabBinding> pendingPopupBindings = new HashMap<>();
    private final Map<Long, TabBinding> tabBindings = new HashMap<>();
    private final Map<Long, Long> popupOpenerTab = new HashMap<>();
    private long nextPopupToken = 1L;
    private final ConcurrentHashMap<Long, String> pageUrls = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<Long, String> sniffedStreams = new ConcurrentHashMap<>();

    private static final class TabBinding {
        volatile long tabId;
        final long parentTabId;
        final boolean isPopup;
        final boolean incognito;
        volatile boolean desktop;
        final String openerUrl;
        boolean checkedInitialBlock = false;
        boolean hasCommittedPage = false;
        boolean closeRequested = false;
        String pendingStartedUrl = null;
        String pendingHistoryUrl = null;
        String pendingTitle = null;
        int pendingProgress = -1;
        String pendingFinishedUrl = null;

        TabBinding(long tabId, long parentTabId, boolean isPopup, boolean incognito, boolean desktop, String openerUrl) {
            this.tabId = tabId;
            this.parentTabId = parentTabId;
            this.isPopup = isPopup;
            this.incognito = incognito;
            this.desktop = desktop;
            this.openerUrl = openerUrl != null ? openerUrl : "";
        }
    }

    private FrameLayout root;
    private TextureView glView;
    private Surface glSurface = null;
    private float maxRefreshHz = 0f;
    private DisplayManager displayManager;
    private final DisplayManager.DisplayListener displayListener = new DisplayManager.DisplayListener() {
        @Override public void onDisplayAdded(int displayId) { applyMaxRefreshRate(); }
        @Override public void onDisplayRemoved(int displayId) { applyMaxRefreshRate(); }
        @Override public void onDisplayChanged(int displayId) { applyMaxRefreshRate(); }
    };
    private FrameLayout webContainer;
    private FrameLayout fullscreenContainer;
    private EditText urlInput;
    private EditText findInput;
    private boolean wvVisible = false;
    private boolean wvInteractive = false;
    private int wvTopPx = 0;
    private int wvBottomPx = 0;
    private boolean passTouchToWebView = false;

    private long activeTabId = -1;
    private boolean suppressUrlWatch = false;
    private boolean suppressFindWatch = false;
    private boolean settingJs = true;
    private boolean settingThirdPartyCookies = false;
    private boolean settingForceDark = false;
    private boolean settingDnt = true;

    private String cachedPickerJs = null;
    /** Tab with the element picker on (0 = none): its page may not navigate or open windows. */
    private long pickingTabId = 0;
    private String cachedVideoJs = null;
    private String cachedMediaSessionJs = null;
    private ValueCallback<Uri[]> fileUploadCallback = null;
    private String pendingGeoOrigin = null;
    private GeolocationPermissions.Callback pendingGeoCallback = null;
    private boolean pendingGeoRetain = false;
    private Dialog activeGeoDialog = null;
    private PermissionRequest pendingWebPermissionRequest = null;
    private String[] pendingWebPermissionResources = null;
    private Dialog activeWebPermissionDialog = null;
    private View customFullscreenView = null;
    private WebChromeClient.CustomViewCallback customFullscreenCallback = null;

    // v2.1: Lazy BitTorrent engine, yt-dlp helper, and MediaSession controller
    private final Object torrentLock = new Object();
    private volatile boolean torrentStarted = false;
    private volatile boolean torrentPolling = false;
    private File torrentDownloadDir = null;
    private YtDlpHelper ytdlp;
    private MediaSessionHelper mediaSession;
    private EmbeddedVideoPlayer embeddedPlayer;
    private volatile long activeVideoTabId = -1;
    private volatile long mediaSessionTabId = -1;
    private int prePlayerOrientation = Configuration.ORIENTATION_UNDEFINED;
    private boolean playerRotated = false;
    private boolean inPlayerSession = false;
    private final Runnable unlockOrientationTask = () -> {
        if (!inPlayerSession) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // Scrub any leftover incognito WebView profile from a prior crashed/killed session.
        wipeIncognitoProfile();
        float density = getResources().getDisplayMetrics().density;

        root = new FrameLayout(this);
        root.setBackgroundColor(Color.parseColor("#0C0C0C"));
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets i = insets.getInsets(
                        android.view.WindowInsets.Type.systemBars()
                                | android.view.WindowInsets.Type.displayCutout());
                nativeInsets(i.top, i.bottom);
            } else {
                nativeInsets(insets.getSystemWindowInsetTop(), insets.getSystemWindowInsetBottom());
            }
            return v.onApplyWindowInsets(insets);
        });

        // 1. WebView container sits underneath the transparent Rust GL overlay so
        //    menus, dialogs, and toasts float smoothly over the live webpage!
        webContainer = new FrameLayout(this);
        webContainer.setBackgroundColor(Color.parseColor("#000000"));
        webContainer.setVisibility(View.GONE);
        root.addView(webContainer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // 2. Fullscreen HTML5 video container sits UNDERNEATH the transparent Rust GL overlay
        //    so our Rust OpenGL ES 3.0 Dark Holo video HUD floats cleanly over any site's live video!
        fullscreenContainer = new FrameLayout(this);
        fullscreenContainer.setBackgroundColor(Color.BLACK);
        fullscreenContainer.setVisibility(View.GONE);
        root.addView(fullscreenContainer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // 3. Full-screen transparent Rust OpenGL ES 3.0 TextureView overlay
        glView = new TextureView(this) {
            @Override
            public boolean onTouchEvent(MotionEvent ev) {
                int act = ev.getActionMasked();
                if (act == MotionEvent.ACTION_DOWN) {
                    float y = ev.getY();
                    int h = root.getHeight();
                    if (customFullscreenView == null && wvVisible && wvInteractive && y >= wvTopPx && y <= h - wvBottomPx) {
                        passTouchToWebView = true;
                        return false;
                    }
                    passTouchToWebView = false;
                } else if (passTouchToWebView) {
                    if (act == MotionEvent.ACTION_UP || act == MotionEvent.ACTION_CANCEL) {
                        passTouchToWebView = false;
                    }
                    return false;
                }
                int kind = -1;
                if (act == MotionEvent.ACTION_DOWN) kind = 0;
                else if (act == MotionEvent.ACTION_MOVE) kind = 1;
                else if (act == MotionEvent.ACTION_UP) kind = 2;
                else if (act == MotionEvent.ACTION_CANCEL) kind = 3;
                if (kind >= 0) {
                    if (kind == 1) {
                        int hist = ev.getHistorySize();
                        for (int i = 0; i < hist; i++) {
                            nativeTouch(1, ev.getHistoricalX(i), ev.getHistoricalY(i));
                        }
                    }
                    nativeTouch(kind, ev.getX(), ev.getY());
                    return true;
                }
                return super.onTouchEvent(ev);
            }
        };
        glView.setOpaque(false);
        glView.setLayoutParams(new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        glView.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            @Override
            public void onSurfaceTextureAvailable(SurfaceTexture st, int w, int h) {
                if (glSurface != null) {
                    try { glSurface.release(); } catch (Throwable ignored) {}
                }
                glSurface = new Surface(st);
                applySurfaceFrameRate(glSurface);
                nativeSurfaceReady(glSurface);
            }
            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture st, int w, int h) {
                if (glSurface != null && glSurface.isValid()) {
                    applySurfaceFrameRate(glSurface);
                    nativeSurfaceReady(glSurface);
                }
            }
            @Override
            public boolean onSurfaceTextureDestroyed(SurfaceTexture st) {
                nativeSurfaceDestroyed();
                if (glSurface != null) {
                    try { glSurface.release(); } catch (Throwable ignored) {}
                    glSurface = null;
                }
                return true;
            }
            @Override
            public void onSurfaceTextureUpdated(SurfaceTexture st) {}
        });
        root.addView(glView);

        // 3. Inline Dark Holo URL EditText (visible only during Screen::UrlEdit)
        urlInput = createInlineInput(density, "Search or enter address", EditorInfo.IME_ACTION_GO,
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        urlInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                if (!suppressUrlWatch) nativeUrlTextChanged(s.toString());
            }
        });
        urlInput.setOnEditorActionListener((v, actionId, ev) -> {
            if (actionId == EditorInfo.IME_ACTION_GO || actionId == EditorInfo.IME_ACTION_SEARCH
                    || (ev != null && ev.getKeyCode() == KeyEvent.KEYCODE_ENTER && ev.getAction() == KeyEvent.ACTION_DOWN)) {
                nativeUrlSubmitted(urlInput.getText().toString());
                return true;
            }
            return false;
        });
        root.addView(urlInput);

        // 4. Inline Dark Holo Find-in-Page EditText
        findInput = createInlineInput(density, "Find on page...", EditorInfo.IME_ACTION_SEARCH,
                InputType.TYPE_CLASS_TEXT);
        findInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) {}
            @Override public void afterTextChanged(Editable s) {
                if (!suppressFindWatch) nativeFindTextChanged(s.toString());
            }
        });
        root.addView(findInput);

        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                    this::handleBackPressed);
        }

        ytdlp = new YtDlpHelper(this);
        mediaSession = new MediaSessionHelper(this, new MediaSessionHelper.ControlListener() {
            @Override public void onTogglePlay() {
                if (embeddedPlayer != null && embeddedPlayer.isActive()) embeddedPlayer.togglePlay();
                else sendActiveVideoCmd("{\"cmd\":\"toggle\"}");
            }
            @Override public void onSeekBy(int deltaSec) {
                if (embeddedPlayer != null && embeddedPlayer.isActive()) embeddedPlayer.seekBy(deltaSec * 1000L);
                else sendActiveVideoCmd("{\"cmd\":\"seekBy\",\"s\":" + deltaSec + "}");
            }
            @Override public void onSeekTo(long posMs) {
                if (embeddedPlayer != null && embeddedPlayer.isActive()) embeddedPlayer.seekTo(posMs);
                else sendActiveVideoCmd("{\"cmd\":\"seekTo\",\"t\":" + (posMs / 1000.0) + "}");
            }
        });
        embeddedPlayer = new EmbeddedVideoPlayer(this, new EmbeddedVideoPlayer.Listener() {
            @Override public void onFrameAvailable() {
                nativeVideoFrameAvailable();
            }
            @Override public void onStatus(boolean playing, long posMs, long durMs, int vw, int vh, String error) {
                nativePlayerStatus(playing, posMs, durMs, vw, vh, error != null ? error : "");
                if (mediaSession != null && embeddedPlayer.isActive() && (error == null || error.isEmpty())) {
                    mediaSession.update(embeddedPlayer.currentTitle(), embeddedPlayer.currentHost(),
                            playing, posMs, durMs, embeddedPlayer.currentSpeed());
                }
            }
            @Override public void onCompleted() {
                nativePlayerCompleted();
            }
        });

        String initialUrl = extractIntentUrl(getIntent());
        managedDownloads = new ManagedDownloads(this, main, MainActivity::nativeDownloadProgress);
        nativeInit(this, getFilesDir().getAbsolutePath(), density, initialUrl);
        setContentView(root);
        applyMaxRefreshRate();
        root.requestApplyInsets();
    }

    private void applyMaxRefreshRate() {
        try {
            Display display = null;
            if (Build.VERSION.SDK_INT >= 30) {
                display = getDisplay();
            }
            if (display == null) {
                display = getWindowManager().getDefaultDisplay();
            }
            if (display == null) return;
            Display.Mode current = display.getMode();
            int curW = current.getPhysicalWidth();
            int curH = current.getPhysicalHeight();
            Display.Mode best = current;
            float bestHz = current.getRefreshRate();
            for (Display.Mode m : display.getSupportedModes()) {
                if (m.getPhysicalWidth() == curW && m.getPhysicalHeight() == curH
                        && m.getRefreshRate() > bestHz + 0.1f) {
                    best = m;
                    bestHz = m.getRefreshRate();
                }
            }
            maxRefreshHz = bestHz;
            Window w = getWindow();
            if (w != null) {
                WindowManager.LayoutParams lp = w.getAttributes();
                if (lp.preferredDisplayModeId != best.getModeId()
                        || Math.abs(lp.preferredRefreshRate - bestHz) > 0.1f) {
                    lp.preferredDisplayModeId = best.getModeId();
                    lp.preferredRefreshRate = bestHz;
                    w.setAttributes(lp);
                }
            }
            applySurfaceFrameRate(glSurface);
        } catch (Throwable t) {
            Log.w(TAG, "applyMaxRefreshRate failed", t);
        }
    }

    private void applySurfaceFrameRate(Surface s) {
        if (s == null || !s.isValid() || maxRefreshHz <= 0f) return;
        try {
            if (Build.VERSION.SDK_INT >= 31) {
                s.setFrameRate(maxRefreshHz, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE,
                        Surface.CHANGE_FRAME_RATE_ALWAYS);
            } else if (Build.VERSION.SDK_INT >= 30) {
                s.setFrameRate(maxRefreshHz, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE);
            }
        } catch (Throwable ignored) {}
    }

    private EditText createInlineInput(float d, String hint, int imeAction, int inputType) {
        EditText et = new EditText(this);
        et.setSingleLine(true);
        et.setHint(hint);
        et.setHintTextColor(Color.parseColor("#8A8A8A"));
        et.setTextColor(Color.parseColor("#F5F5F5"));
        et.setTextSize(15f);
        et.setInputType(inputType);
        et.setImeOptions(imeAction | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        et.setPadding((int) (10 * d), 0, (int) (10 * d), 0);
        et.setGravity(Gravity.CENTER_VERTICAL);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.parseColor("#222222"));
        bg.setCornerRadius(3 * d);
        bg.setStroke((int) Math.max(1, d), Color.parseColor("#33B5E5"));
        et.setBackground(bg);
        et.setVisibility(View.GONE);
        return et;
    }

    private String extractIntentUrl(Intent intent) {
        if (intent == null) return "";
        if (Intent.ACTION_VIEW.equals(intent.getAction()) && intent.getData() != null) {
            Uri uri = intent.getData().normalizeScheme();
            if (isWebLink(uri) || "magnet".equals(uri.getScheme())) return uri.toString();
        }
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            CharSequence shared = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
            if (shared != null) {
                Matcher links = SHARED_WEB_LINK.matcher(shared);
                while (links.find()) {
                    Uri uri = Uri.parse(links.group()).normalizeScheme();
                    if (isWebLink(uri)) return uri.toString();
                }
            }
        }
        return "";
    }

    private static boolean isWebLink(Uri uri) {
        return uri != null && ("http".equals(uri.getScheme()) || "https".equals(uri.getScheme()))
                && uri.getHost() != null && !uri.getHost().isEmpty();
    }

    private void handleBackPressed() {
        nativeBack();
    }

    private void setImmersiveFullscreen(boolean on) {
        if (Build.VERSION.SDK_INT >= 30) {
            android.view.WindowInsetsController ctrl = getWindow().getInsetsController();
            if (ctrl != null) {
                if (on) {
                    ctrl.hide(android.view.WindowInsets.Type.statusBars() | android.view.WindowInsets.Type.navigationBars());
                    ctrl.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                } else {
                    ctrl.show(android.view.WindowInsets.Type.statusBars() | android.view.WindowInsets.Type.navigationBars());
                }
            }
        } else {
            View decor = getWindow().getDecorView();
            if (on) {
                decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
            } else {
                decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_VISIBLE);
            }
        }
    }

    private float currentDeviceBrightness() {
        float cur = getWindow().getAttributes().screenBrightness;
        if (cur >= 0f) return Math.max(0.02f, Math.min(1f, cur));
        try {
            int sys = android.provider.Settings.System.getInt(
                    getContentResolver(), android.provider.Settings.System.SCREEN_BRIGHTNESS);
            return Math.max(0.02f, Math.min(1f, sys / 255f));
        } catch (Throwable ignored) {
            return 0.5f;
        }
    }

    private float currentDeviceVolume() {
        AudioManager am = (AudioManager) getSystemService(Context.AUDIO_SERVICE);
        if (am == null) return 0.5f;
        int max = Math.max(1, am.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
        return Math.max(0f, Math.min(1f, am.getStreamVolume(AudioManager.STREAM_MUSIC) / (float) max));
    }

    public void onExitWebFullscreen(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) {
                wv.evaluateJavascript("window.__jhVideo && window.__jhVideo.handle({\"cmd\":\"exit\"});", null);
            }
            cleanupFullscreenView(false);
        });
    }

    private void cleanupFullscreenView(boolean notifyNative) {
        if (customFullscreenView == null && customFullscreenCallback == null) return;
        fullscreenContainer.removeAllViews();
        fullscreenContainer.setVisibility(View.GONE);
        customFullscreenView = null;
        WebChromeClient.CustomViewCallback cb = customFullscreenCallback;
        customFullscreenCallback = null;
        if (cb != null) {
            try { cb.onCustomViewHidden(); } catch (Throwable ignored) {}
        }
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setImmersiveFullscreen(false);
        webContainer.setVisibility(wvVisible ? View.VISIBLE : View.GONE);
        endPlayerSessionOrientation();
        if (notifyNative) nativeWebFullscreenExited();
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        handleBackPressed();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        String url = extractIntentUrl(intent);
        if (!url.isEmpty()) nativeNewIntentUrl(url);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (displayManager == null) {
            displayManager = (DisplayManager) getSystemService(Context.DISPLAY_SERVICE);
        }
        if (displayManager != null) {
            displayManager.registerDisplayListener(displayListener, main);
        }
        applyMaxRefreshRate();
        managedDownloads.start();
    }

    @Override
    protected void onPause() {
        if (displayManager != null) {
            displayManager.unregisterDisplayListener(displayListener);
        }
        super.onPause();
    }

    @Override
    protected void onStop() {
        super.onStop();
        managedDownloads.stop();
        nativeAppBackground();
    }

    @Override
    protected void onDestroy() {
        torrentPolling = false;
        cancelPendingGeoPermission();
        cancelPendingWebPermission();
        if (embeddedPlayer != null) embeddedPlayer.release();
        if (mediaSession != null) mediaSession.release();
        if (torrentStarted) {
            try { NativeTorrent.nativeStop(); } catch (Throwable ignored) {}
            torrentStarted = false;
        }
        nativeSurfaceDestroyed();
        if (glSurface != null) {
            try { glSurface.release(); } catch (Throwable ignored) {}
            glSurface = null;
        }
        for (WebView wv : webViews.values()) {
            wv.stopLoading();
            wv.destroy();
        }
        for (WebView wv : pendingPopups.values()) {
            try {
                wv.stopLoading();
                wv.destroy();
            } catch (Throwable ignored) {}
        }
        webViews.clear();
        pendingPopups.clear();
        pendingPopupBindings.clear();
        tabBindings.clear();
        popupOpenerTab.clear();
        incognitoTabs.clear();
        wipeIncognitoProfile();
        blobDownloadViews.clear();
        suggestSeq.incrementAndGet();
        if (pendingSuggest != null) {
            main.removeCallbacks(pendingSuggest);
            pendingSuggest = null;
        }
        netPool.shutdownNow();
        super.onDestroy();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_FILE_CHOOSER && fileUploadCallback != null) {
            Uri[] result = WebChromeClient.FileChooserParams.parseResult(resultCode, data);
            fileUploadCallback.onReceiveValue(result);
            fileUploadCallback = null;
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_GEO_PERMISSION) {
            GeolocationPermissions.Callback cb = pendingGeoCallback;
            String origin = pendingGeoOrigin;
            boolean retain = pendingGeoRetain;
            pendingGeoOrigin = null;
            pendingGeoCallback = null;
            pendingGeoRetain = false;
            if (cb != null) {
                boolean granted = hasLocationPermission();
                cb.invoke(origin, granted, granted && retain);
            }
        } else if (requestCode == REQ_WEB_PERMISSION) {
            PermissionRequest req = pendingWebPermissionRequest;
            String[] resources = pendingWebPermissionResources;
            pendingWebPermissionRequest = null;
            pendingWebPermissionResources = null;
            if (req != null && resources != null) {
                List<String> grantedResources = new ArrayList<>();
                for (String res : resources) {
                    String androidPerm = requiredAndroidPermissionForResource(res);
                    if (androidPerm == null || checkSelfPermission(androidPerm) == PackageManager.PERMISSION_GRANTED) {
                        grantedResources.add(res);
                    }
                }
                if (!grantedResources.isEmpty()) {
                    req.grant(grantedResources.toArray(new String[0]));
                } else {
                    req.deny();
                }
            } else if (req != null) {
                req.deny();
            }
        }
    }

    // --- Callbacks invoked from Rust GL thread via JNI ---

    public void onSyncWebViewLayout(boolean visible, boolean interactive, int topPx, int bottomPx) {
        main.post(() -> {
            wvVisible = visible;
            wvInteractive = interactive;
            wvTopPx = Math.max(0, topPx);
            wvBottomPx = Math.max(0, bottomPx);
            FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
            lp.topMargin = wvTopPx;
            lp.bottomMargin = wvBottomPx;
            webContainer.setLayoutParams(lp);
            webContainer.setVisibility(visible && customFullscreenView == null ? View.VISIBLE : View.GONE);
        });
    }

    private void applyIncognitoProfile(WebView wv) {
        try {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                WebViewCompat.setProfile(wv, INCOGNITO_PROFILE);
            }
        } catch (Throwable t) {
            Log.w(TAG, "setProfile(incognito) failed: " + t.getMessage());
        }
    }

    private CookieManager cookieManagerFor(WebView wv, boolean incognito) {
        try {
            if (incognito && WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                Profile p = WebViewCompat.getProfile(wv);
                if (p != null) return p.getCookieManager();
            }
        } catch (Throwable ignored) {}
        return CookieManager.getInstance();
    }

    private void wipeIncognitoProfile() {
        try {
            if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) return;
            ProfileStore store = ProfileStore.getInstance();
            Profile p = store.getProfile(INCOGNITO_PROFILE);
            if (p != null) {
                try {
                    CookieManager icm = p.getCookieManager();
                    icm.removeAllCookies(null);
                    icm.flush();
                } catch (Throwable ignored) {}
                try {
                    p.getWebStorage().deleteAllData();
                } catch (Throwable ignored) {}
                try {
                    p.getGeolocationPermissions().clearAll();
                } catch (Throwable ignored) {}
            }
            if (incognitoTabs.isEmpty()) {
                try {
                    store.deleteProfile(INCOGNITO_PROFILE);
                } catch (Throwable ignored) {}
            }
        } catch (Throwable t) {
            Log.w(TAG, "wipeIncognitoProfile failed: " + t.getMessage());
        }
    }

    public void onCreateWebView(long tabId, boolean incognito, boolean desktop, String url) {
        main.post(() -> {
            if (incognito && incognitoTabs.isEmpty()) {
                wipeIncognitoProfile();
            }
            WebView wv = new WebView(this);
            // Must attach isolated WebView profile BEFORE any WebSettings/navigation calls!
            if (incognito) {
                applyIncognitoProfile(wv);
                incognitoTabs.add(tabId);
            }
            wv.setBackgroundColor(Color.parseColor("#0C0C0C"));
            wv.setLayoutParams(new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            TabBinding binding = new TabBinding(tabId, -1L, false, incognito, desktop, "");
            configureWebView(wv, binding);
            webViews.put(tabId, wv);
            tabBindings.put(tabId, binding);
            webContainer.addView(wv);
            boolean isAct = tabId == activeTabId;
            wv.setVisibility(isAct ? View.VISIBLE : View.INVISIBLE);
            if (!isAct) {
                wv.onPause();
            }
            if (url != null && !url.isEmpty()) {
                pageUrls.put(tabId, url);
                loadUrlWithHeaders(wv, url);
            }
        });
    }

    public void onAttachPopupWebView(long tabId, long popupToken, boolean incognito, boolean desktop) {
        main.post(() -> {
            WebView popupWv = pendingPopups.remove(popupToken);
            TabBinding binding = pendingPopupBindings.remove(popupToken);
            if (popupWv == null || binding == null || binding.closeRequested) {
                if (popupWv != null) {
                    try {
                        popupWv.stopLoading();
                        popupWv.destroy();
                    } catch (Throwable ignored) {}
                }
                nativeCloseTab(tabId);
                return;
            }
            binding.tabId = tabId;
            binding.desktop = desktop;
            webViews.put(tabId, popupWv);
            tabBindings.put(tabId, binding);
            if (incognito) {
                incognitoTabs.add(tabId);
            }
            if (binding.parentTabId > 0) {
                popupOpenerTab.put(tabId, binding.parentTabId);
            }
            webContainer.addView(popupWv);
            boolean isAct = tabId == activeTabId;
            popupWv.setVisibility(isAct ? View.VISIBLE : View.INVISIBLE);
            if (binding.pendingStartedUrl != null) {
                String u = binding.pendingStartedUrl;
                binding.pendingStartedUrl = null;
                pageUrls.put(tabId, u);
                nativePageStarted(tabId, u);
                maybeSniffMediaUrl(tabId, u);
            }
            if (binding.pendingProgress >= 0) {
                int prog = binding.pendingProgress;
                binding.pendingProgress = -1;
                nativePageProgress(tabId, prog);
            }
            if (binding.pendingTitle != null) {
                String t = binding.pendingTitle;
                binding.pendingTitle = null;
                nativePageTitle(tabId, t);
            }
            if (binding.pendingHistoryUrl != null) {
                reportHistoryUpdate(popupWv, tabId, binding.pendingHistoryUrl);
                binding.pendingHistoryUrl = null;
            }
            if (binding.pendingFinishedUrl != null) {
                String finUrl = binding.pendingFinishedUrl;
                binding.pendingFinishedUrl = null;
                reportPageFinished(popupWv, tabId, finUrl);
            }
        });
    }

    private void requestCloseBinding(TabBinding binding) {
        if (binding.closeRequested) return;
        binding.closeRequested = true;
        long tid = binding.tabId;
        if (tid > 0) {
            nativeCloseTab(tid);
        }
    }

    private void clearWebMediaSessionIfOwned(long tabId) {
        if (mediaSessionTabId == tabId && (embeddedPlayer == null || !embeddedPlayer.isActive())) {
            mediaSessionTabId = -1;
            if (mediaSession != null) mediaSession.clear();
        }
    }

    public void onSwitchWebView(long tabId) {
        main.post(() -> {
            activeTabId = tabId;
            if (mediaSessionTabId >= 0 && mediaSessionTabId != tabId) {
                clearWebMediaSessionIfOwned(mediaSessionTabId);
            }
            // Keep the opener tab resumed while its popup child is active so window.opener.postMessage
            // and OAuth SSO callbacks complete without stalling.
            Long openerOfActive = popupOpenerTab.get(tabId);
            for (Map.Entry<Long, WebView> e : webViews.entrySet()) {
                long id = e.getKey();
                boolean isAct = id == tabId;
                boolean keepResumed = isAct || (openerOfActive != null && id == openerOfActive);
                WebView view = e.getValue();
                // Keep background tabs laid out and resume the selected WebView before showing it.
                if (keepResumed) view.onResume();
                view.setVisibility(isAct ? View.VISIBLE : View.INVISIBLE);
                if (isAct) view.postInvalidateOnAnimation();
                if (!keepResumed) view.onPause();
            }
        });
    }

    public void onCloseWebView(long tabId) {
        main.post(() -> {
            clearWebMediaSessionIfOwned(tabId);
            WebView wv = webViews.remove(tabId);
            tabBindings.remove(tabId);
            popupOpenerTab.remove(tabId);
            popupOpenerTab.values().removeIf(parentId -> parentId != null && parentId == tabId);
            boolean wasIncognito = incognitoTabs.remove(tabId);
            pageUrls.remove(tabId);
            sniffedStreams.remove(tabId);
            if (wv != null) {
                webContainer.removeView(wv);
                wv.stopLoading();
                wv.clearHistory();
                if (wasIncognito) {
                    wv.clearCache(true);
                }
                wv.destroy();
            }
            if (wasIncognito && incognitoTabs.isEmpty()) {
                wipeIncognitoProfile();
            }
        });
    }

    public void onLoadUrl(long tabId, String url) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) {
                pageUrls.put(tabId, url);
                loadUrlWithHeaders(wv, url);
            }
        });
    }

    private void loadUrlWithHeaders(WebView wv, String url) {
        if (settingDnt) {
            Map<String, String> headers = new HashMap<>();
            headers.put("DNT", "1");
            wv.loadUrl(url, headers);
        } else {
            wv.loadUrl(url);
        }
    }

    public void onGoBack(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null && wv.canGoBack()) wv.goBack();
        });
    }

    public void onGoForward(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null && wv.canGoForward()) wv.goForward();
        });
    }

    public void onReload(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.reload();
        });
    }

    public void onStopLoading(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.stopLoading();
        });
    }

    public void onSetDesktopMode(long tabId, boolean enabled) {
        main.post(() -> {
            TabBinding b = tabBindings.get(tabId);
            if (b != null) b.desktop = enabled;
            WebView wv = webViews.get(tabId);
            if (wv != null) {
                applyDesktopSetting(wv.getSettings(), enabled);
                wv.reload();
            }
        });
    }

    public void onApplyWebSettings(boolean js, boolean thirdPartyCookies, boolean forceDark, boolean dnt) {
        main.post(() -> {
            settingJs = js;
            settingThirdPartyCookies = thirdPartyCookies;
            settingForceDark = forceDark;
            settingDnt = dnt;
            for (Map.Entry<Long, WebView> e : webViews.entrySet()) {
                boolean isIncog = incognitoTabs.contains(e.getKey());
                WebView wv = e.getValue();
                WebSettings ws = wv.getSettings();
                ws.setJavaScriptEnabled(js);
                cookieManagerFor(wv, isIncog).setAcceptThirdPartyCookies(wv, !isIncog && thirdPartyCookies);
                if (Build.VERSION.SDK_INT >= 33) {
                    ws.setAlgorithmicDarkeningAllowed(forceDark);
                }
            }
        });
    }

    public void onCaptureTabThumb(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv == null || wv.getWidth() <= 0 || wv.getHeight() <= 0) return;
            try {
                int vw = wv.getWidth();
                int vh = Math.min(wv.getHeight(), vw);
                float scale = 256f / Math.max(1, vw);
                Bitmap bmp = Bitmap.createBitmap(256, 256, Bitmap.Config.ARGB_8888);
                Canvas c = new Canvas(bmp);
                c.drawColor(Color.parseColor("#141414"));
                c.scale(scale, scale);
                c.translate(-wv.getScrollX(), -wv.getScrollY());
                wv.draw(c);
                ByteBuffer buf = ByteBuffer.allocate(256 * 256 * 4);
                bmp.copyPixelsToBuffer(buf);
                bmp.recycle();
                nativeTabThumb(tabId, buf.array());
            } catch (Throwable t) {
                Log.w(TAG, "thumb capture failed", t);
            }
        });
    }

    public void onShowUrlInput(boolean show, String initialText, boolean selectAll,
                               int topPx, int heightPx, int leftPx, int rightPx) {
        main.post(() -> {
            if (show) {
                FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, Math.max(48, heightPx));
                lp.topMargin = Math.max(0, topPx);
                lp.leftMargin = Math.max(0, leftPx);
                lp.rightMargin = Math.max(0, rightPx);
                urlInput.setLayoutParams(lp);
                suppressUrlWatch = true;
                urlInput.setText(initialText);
                suppressUrlWatch = false;
                urlInput.setVisibility(View.VISIBLE);
                urlInput.requestFocus();
                if (selectAll && initialText != null && !initialText.isEmpty()) {
                    urlInput.selectAll();
                } else {
                    urlInput.setSelection(urlInput.getText().length());
                }
                showKeyboard(urlInput);
            } else {
                hideKeyboard(urlInput);
                urlInput.clearFocus();
                urlInput.setVisibility(View.GONE);
            }
        });
    }

    public void onShowFindInput(boolean show, String initialText,
                                int topPx, int heightPx, int leftPx, int rightPx) {
        main.post(() -> {
            if (show) {
                FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, Math.max(48, heightPx));
                lp.gravity = Gravity.TOP;
                lp.topMargin = Math.max(0, topPx);
                lp.leftMargin = Math.max(0, leftPx);
                lp.rightMargin = Math.max(0, rightPx);
                findInput.setLayoutParams(lp);
                suppressFindWatch = true;
                findInput.setText(initialText);
                suppressFindWatch = false;
                findInput.setVisibility(View.VISIBLE);
                findInput.requestFocus();
                showKeyboard(findInput);
            } else {
                hideKeyboard(findInput);
                findInput.clearFocus();
                findInput.setVisibility(View.GONE);
            }
        });
    }

    public void onFindInPage(long tabId, String query) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv == null) return;
            if (query == null || query.isEmpty()) {
                wv.clearMatches();
                nativeFindResults(0, 0);
            } else {
                wv.findAllAsync(query);
            }
        });
    }

    public void onFindNext(long tabId, boolean forward) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.findNext(forward);
        });
    }

    public void onClearFind(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.clearMatches();
        });
    }

    public void onStartElementPicker(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv == null) return;
            String js = loadPickerJs();
            if (!js.isEmpty()) {
                pickingTabId = tabId;
                wv.evaluateJavascript(js + "\nwindow.__jhPicker && window.__jhPicker.start();", null);
            }
        });
    }

    public void onPickerBigger(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.evaluateJavascript("window.__jhPicker && window.__jhPicker.bigger();", null);
        });
    }

    public void onPickerSmaller(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.evaluateJavascript("window.__jhPicker && window.__jhPicker.smaller();", null);
        });
    }

    public void onPickerCommit(long tabId) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv == null) return;
            wv.evaluateJavascript("window.__jhPicker ? window.__jhPicker.selector() : ''", val -> {
                String sel = unquoteJsString(val);
                wv.evaluateJavascript("window.__jhPicker && window.__jhPicker.stop();", null);
                if (pickingTabId == tabId) pickingTabId = 0;
                nativePickerCommitted(sel);
            });
        });
    }

    public void onStopElementPicker(long tabId) {
        main.post(() -> {
            if (pickingTabId == tabId) pickingTabId = 0;
            WebView wv = webViews.get(tabId);
            if (wv != null) wv.evaluateJavascript("window.__jhPicker && window.__jhPicker.stop();", null);
        });
    }

    public void onInjectHideCss(long tabId, String css) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null && css != null && !css.isEmpty()) {
                injectCss(wv, css);
            }
        });
    }

    private void injectCss(WebView wv, String css) {
        String b64 = Base64.encodeToString(css.getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP);
        String js = "(()=>{var s=document.getElementById('__hb_hide');"
                + "if(!s){s=document.createElement('style');s.id='__hb_hide';"
                + "(document.head||document.documentElement).appendChild(s);}"
                + "s.textContent=atob('" + b64 + "');})();";
        wv.evaluateJavascript(js, null);
    }

    public void onFetchSuggestions(String query, String engineUrl) {
        final long seq = suggestSeq.incrementAndGet();
        main.post(() -> {
            if (pendingSuggest != null) main.removeCallbacks(pendingSuggest);
            pendingSuggest = () -> {
                if (suggestSeq.get() != seq || netPool.isShutdown()) return;
                netPool.execute(() -> {
                    try {
                        if (suggestSeq.get() != seq) return;
                        String body = httpGetString(engineUrl, 4500);
                        if (body != null && suggestSeq.get() == seq) {
                            nativeSuggestionsLoaded(query, body);
                        }
                    } catch (Throwable ignored) {}
                });
            };
            main.postDelayed(pendingSuggest, 180);
        });
    }

    public void onUpdateBlockLists(String idsJoined, String urlsJoined) {
        netPool.execute(() -> {
            String[] ids = idsJoined.isEmpty() ? new String[0] : idsJoined.split("\n");
            String[] urls = urlsJoined.isEmpty() ? new String[0] : urlsJoined.split("\n");
            int n = Math.min(ids.length, urls.length);
            String[] bodies = new String[n];
            String[] errs = new String[n];
            for (int i = 0; i < n; i++) {
                try {
                    String txt = httpGetString(urls[i], 15000);
                    if (txt != null && !txt.isEmpty()) {
                        bodies[i] = txt;
                        errs[i] = "";
                    } else {
                        bodies[i] = "";
                        errs[i] = "Empty response";
                    }
                } catch (Throwable t) {
                    bodies[i] = "";
                    errs[i] = t.getMessage() != null ? t.getMessage() : "Network error";
                }
            }
            nativeCompileBlockLists(ids, bodies, errs);
        });
    }

    public void onStartDownload(long id, String urlStr, String filename, String mime, long blobToken) {
        main.post(() -> {
            if (urlStr.startsWith("blob:")) {
                WebView source = blobToken == 0 ? webViews.get(activeTabId) : blobDownloadViews.remove(blobToken);
                File directory = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
                if (source == null || directory == null || netPool.isShutdown()) {
                    nativeDownloadProgress(id, 0, 0, "", 2, "The download page or storage is unavailable");
                    return;
                }
                netPool.execute(() -> WebViewBlobDownload.save(source, main, urlStr, filename, directory, id,
                        MainActivity::nativeDownloadProgress));
                return;
            }
            WebView view = webViews.get(activeTabId);
            String userAgent = view == null ? null : view.getSettings().getUserAgentString();
            String cookies = CookieManager.getInstance().getCookie(urlStr);
            managedDownloads.enqueue(id, Uri.parse(urlStr), filename, mime, userAgent, cookies);
        });
    }

    public void onForgetManagedDownload(long id) {
        main.post(() -> managedDownloads.forget(id));
    }

    public void onOpenDownload(String path, String mime) {
        main.post(() -> {
            try {
                File f = resolveLocalFile(path);
                if (!f.exists()) {
                    nativeToast("File not found");
                    return;
                }
                Uri uri = DownloadFileProvider.uriForFile(this, f);
                Intent i = new Intent(Intent.ACTION_VIEW);
                i.setDataAndType(uri, (mime != null && !mime.isEmpty() && !mime.equals("*/*")) ? mime : "*/*");
                i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(Intent.createChooser(i, "Open with"));
            } catch (Throwable t) {
                nativeToast("No app to open file");
            }
        });
    }

    private File resolveTorrentDownloadDir() {
        if (torrentDownloadDir != null) return torrentDownloadDir;
        File pub = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
        try {
            if (!pub.exists()) pub.mkdirs();
            File probe = new File(pub, ".holo_write_test");
            try (FileOutputStream fos = new FileOutputStream(probe)) {
                fos.write(1);
            }
            //noinspection ResultOfMethodCallIgnored
            probe.delete();
            torrentDownloadDir = pub;
            return torrentDownloadDir;
        } catch (Throwable ignored) {}
        File appDl = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
        if (appDl == null) appDl = new File(getFilesDir(), "downloads");
        if (!appDl.exists()) appDl.mkdirs();
        torrentDownloadDir = appDl;
        return torrentDownloadDir;
    }

    private File resolveLocalFile(String path) {
        if (path != null && path.startsWith("dl://")) {
            return new File(resolveTorrentDownloadDir(), path.substring(5));
        }
        return new File(path != null ? path : "");
    }

    public void onShareText(String text) {
        main.post(() -> {
            Intent i = new Intent(Intent.ACTION_SEND);
            i.setType("text/plain");
            i.putExtra(Intent.EXTRA_TEXT, text);
            startActivity(Intent.createChooser(i, "Share"));
        });
    }

    public void onCopyText(String text) {
        main.post(() -> {
            ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null) cm.setPrimaryClip(ClipData.newPlainText("URL", text));
        });
    }

    public void onClearBrowserData(boolean cache, boolean cookies) {
        main.post(() -> {
            if (cache) {
                for (WebView wv : webViews.values()) wv.clearCache(true);
            }
            if (cookies) {
                CookieManager cm = CookieManager.getInstance();
                cm.removeAllCookies(null);
                cm.flush();
                GeolocationPermissions.getInstance().clearAll();
                wipeIncognitoProfile();
            }
        });
    }

    public void onCheckForUpdates() {
        main.post(() -> Updater.onTap(this, (subtitle, toast) -> nativeUpdateStatus(subtitle, toast)));
    }

    public void onShowPromptDialog(int kind, String title, String hint1, String val1, String hint2, String val2) {
        main.post(() -> {
            float d = getResources().getDisplayMetrics().density;
            Dialog dlg = new Dialog(this);
            dlg.requestWindowFeature(Window.FEATURE_NO_TITLE);
            if (dlg.getWindow() != null) {
                dlg.getWindow().setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
            }
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);
            GradientDrawable bg = new GradientDrawable();
            bg.setColor(Color.parseColor("#161616"));
            bg.setCornerRadius(4 * d);
            bg.setStroke((int) Math.max(1, 1.5f * d), Color.parseColor("#33B5E5"));
            box.setBackground(bg);
            box.setMinimumWidth((int) (300 * d));

            TextView tvTitle = new TextView(this);
            tvTitle.setText(title);
            tvTitle.setTextColor(Color.parseColor("#33B5E5"));
            tvTitle.setTextSize(17f);
            tvTitle.setTypeface(Typeface.DEFAULT_BOLD);
            tvTitle.setPadding((int) (18 * d), (int) (14 * d), (int) (18 * d), (int) (12 * d));
            box.addView(tvTitle);

            View div = new View(this);
            div.setBackgroundColor(Color.parseColor("#33B5E5"));
            box.addView(div, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, (int) (2 * d)));

            LinearLayout body = new LinearLayout(this);
            body.setOrientation(LinearLayout.VERTICAL);
            body.setPadding((int) (16 * d), (int) (14 * d), (int) (16 * d), (int) (14 * d));

            EditText e1 = makeHoloDialogInput(d, hint1, val1);
            body.addView(e1);

            EditText e2 = null;
            if (hint2 != null && !hint2.isEmpty()) {
                e2 = makeHoloDialogInput(d, hint2, val2);
                LinearLayout.LayoutParams lp2 = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp2.topMargin = (int) (10 * d);
                body.addView(e2, lp2);
            }
            box.addView(body);

            View bdiv = new View(this);
            bdiv.setBackgroundColor(Color.parseColor("#2A2A2A"));
            box.addView(bdiv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, (int) Math.max(1, d)));

            LinearLayout btns = new LinearLayout(this);
            btns.setOrientation(LinearLayout.HORIZONTAL);
            TextView bCancel = makeHoloDialogButton(d, "CANCEL", "#BDBDBD");
            TextView bOk = makeHoloDialogButton(d, "SAVE", "#33B5E5");
            bCancel.setOnClickListener(v -> dlg.dismiss());
            EditText finalE2 = e2;
            bOk.setOnClickListener(v -> {
                String a = e1.getText().toString().trim();
                String b = finalE2 != null ? finalE2.getText().toString().trim() : "";
                dlg.dismiss();
                nativeDialogResult(kind, a, b);
            });
            btns.addView(bCancel, new LinearLayout.LayoutParams(0, (int) (46 * d), 1f));
            View vdiv = new View(this);
            vdiv.setBackgroundColor(Color.parseColor("#2A2A2A"));
            btns.addView(vdiv, new LinearLayout.LayoutParams((int) Math.max(1, d), (int) (46 * d)));
            btns.addView(bOk, new LinearLayout.LayoutParams(0, (int) (46 * d), 1f));
            box.addView(btns);

            dlg.setContentView(box);
            dlg.show();
        });
    }

    private EditText makeHoloDialogInput(float d, String hint, String value) {
        EditText et = new EditText(this);
        et.setSingleLine(true);
        et.setHint(hint);
        et.setText(value);
        et.setHintTextColor(Color.parseColor("#808080"));
        et.setTextColor(Color.parseColor("#F2F2F2"));
        et.setTextSize(15f);
        et.setPadding((int) (10 * d), (int) (10 * d), (int) (10 * d), (int) (10 * d));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.parseColor("#222222"));
        bg.setCornerRadius(3 * d);
        bg.setStroke((int) Math.max(1, d), Color.parseColor("#3B3B3B"));
        et.setBackground(bg);
        return et;
    }

    private TextView makeHoloDialogButton(float d, String label, String colorHex) {
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextColor(Color.parseColor(colorHex));
        tv.setTextSize(14f);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setGravity(Gravity.CENTER);
        return tv;
    }

    private boolean hasLocationPermission() {
        return checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
                || checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED;
    }

    private void cancelPendingGeoPermission() {
        GeolocationPermissions.Callback cb = pendingGeoCallback;
        String origin = pendingGeoOrigin;
        pendingGeoOrigin = null;
        pendingGeoCallback = null;
        pendingGeoRetain = false;
        Dialog dlg = activeGeoDialog;
        activeGeoDialog = null;
        if (dlg != null && dlg.isShowing()) {
            dlg.dismiss();
        }
        if (cb != null) {
            try {
                cb.invoke(origin, false, false);
            } catch (Throwable ignored) {}
        }
    }

    private void cancelPendingWebPermission() {
        PermissionRequest req = pendingWebPermissionRequest;
        pendingWebPermissionRequest = null;
        pendingWebPermissionResources = null;
        Dialog dlg = activeWebPermissionDialog;
        activeWebPermissionDialog = null;
        if (dlg != null && dlg.isShowing()) {
            dlg.dismiss();
        }
        if (req != null) {
            try {
                req.deny();
            } catch (Throwable ignored) {}
        }
    }

    private static boolean isSupportedWebPermissionResource(String res) {
        return PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(res)
                || PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(res)
                || PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID.equals(res)
                || PermissionRequest.RESOURCE_MIDI_SYSEX.equals(res);
    }

    private static String requiredAndroidPermissionForResource(String res) {
        if (PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(res)) {
            return Manifest.permission.CAMERA;
        }
        if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(res)) {
            return Manifest.permission.RECORD_AUDIO;
        }
        return null;
    }

    private static String describeWebPermissionResources(List<String> resources) {
        List<String> labels = new ArrayList<>();
        for (String res : resources) {
            String label;
            if (PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(res)) {
                label = "Camera";
            } else if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(res)) {
                label = "Microphone";
            } else if (PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID.equals(res)) {
                label = "Protected media playback";
            } else if (PermissionRequest.RESOURCE_MIDI_SYSEX.equals(res)) {
                label = "MIDI devices";
            } else {
                continue;
            }
            if (!labels.contains(label)) {
                labels.add(label);
            }
        }
        return String.join(", ", labels);
    }

    private static String formatPermissionOrigin(String rawOrigin) {
        if (rawOrigin == null || rawOrigin.trim().isEmpty()) {
            return "This site";
        }
        try {
            Uri uri = Uri.parse(rawOrigin);
            String host = uri.getHost();
            if (host != null && !host.isEmpty()) {
                return host;
            }
        } catch (Throwable ignored) {}
        return rawOrigin;
    }

    private Dialog showPermissionDialog(String title, String message, Runnable onAllow, Runnable onDeny) {
        float d = getResources().getDisplayMetrics().density;
        Dialog dlg = new Dialog(this);
        dlg.requestWindowFeature(Window.FEATURE_NO_TITLE);
        if (dlg.getWindow() != null) {
            dlg.getWindow().setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        }
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.parseColor("#161616"));
        bg.setCornerRadius(4 * d);
        bg.setStroke((int) Math.max(1, 1.5f * d), Color.parseColor("#33B5E5"));
        box.setBackground(bg);
        box.setMinimumWidth((int) (300 * d));

        TextView tvTitle = new TextView(this);
        tvTitle.setText(title);
        tvTitle.setTextColor(Color.parseColor("#33B5E5"));
        tvTitle.setTextSize(17f);
        tvTitle.setTypeface(Typeface.DEFAULT_BOLD);
        tvTitle.setPadding((int) (18 * d), (int) (14 * d), (int) (18 * d), (int) (12 * d));
        box.addView(tvTitle);

        View div = new View(this);
        div.setBackgroundColor(Color.parseColor("#33B5E5"));
        box.addView(div, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, (int) (2 * d)));

        TextView tvMsg = new TextView(this);
        tvMsg.setText(message);
        tvMsg.setTextColor(Color.parseColor("#F2F2F2"));
        tvMsg.setTextSize(14.5f);
        tvMsg.setPadding((int) (18 * d), (int) (16 * d), (int) (18 * d), (int) (16 * d));
        box.addView(tvMsg);

        View bdiv = new View(this);
        bdiv.setBackgroundColor(Color.parseColor("#2A2A2A"));
        box.addView(bdiv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, (int) Math.max(1, d)));

        final boolean[] decided = { false };
        LinearLayout btns = new LinearLayout(this);
        btns.setOrientation(LinearLayout.HORIZONTAL);
        TextView bBlock = makeHoloDialogButton(d, "BLOCK", "#BDBDBD");
        TextView bAllow = makeHoloDialogButton(d, "ALLOW", "#33B5E5");
        bBlock.setOnClickListener(v -> {
            if (decided[0]) return;
            decided[0] = true;
            dlg.dismiss();
            onDeny.run();
        });
        bAllow.setOnClickListener(v -> {
            if (decided[0]) return;
            decided[0] = true;
            dlg.dismiss();
            onAllow.run();
        });
        dlg.setOnDismissListener(dialog -> {
            if (!decided[0]) {
                decided[0] = true;
                onDeny.run();
            }
        });
        btns.addView(bBlock, new LinearLayout.LayoutParams(0, (int) (46 * d), 1f));
        View vdiv = new View(this);
        vdiv.setBackgroundColor(Color.parseColor("#2A2A2A"));
        btns.addView(vdiv, new LinearLayout.LayoutParams((int) Math.max(1, d), (int) (46 * d)));
        btns.addView(bAllow, new LinearLayout.LayoutParams(0, (int) (46 * d), 1f));
        box.addView(btns);

        dlg.setContentView(box);
        dlg.show();
        return dlg;
    }

    public void onExitApp() {
        main.post(this::finish);
    }

    // --- v2.1: BitTorrent, yt-dlp, and Web Video Controls ---

    private boolean startTorrentEngineBlocking() {
        synchronized (torrentLock) {
            if (torrentStarted) return true;
            if (!NativeTorrent.ensureLoaded(this)) {
                nativeToast("BitTorrent library failed to load");
                return false;
            }
            File dlDir = resolveTorrentDownloadDir();
            File stateDir = new File(getFilesDir(), "torrent_state");
            String err = NativeTorrent.nativeStart(dlDir.getAbsolutePath(), stateDir.getAbsolutePath(), 0, 0, 0);
            if (err != null && !err.isEmpty()) {
                nativeToast("Torrent error: " + err);
                return false;
            }
            torrentStarted = true;
            if (!torrentPolling) {
                torrentPolling = true;
                Thread poller = new Thread(() -> {
                    while (torrentPolling && torrentStarted) {
                        try {
                            String json = NativeTorrent.nativeStats();
                            if (json != null && json.startsWith("[")) {
                                nativeTorrentStats(json);
                            }
                            Thread.sleep(1000);
                        } catch (InterruptedException ie) {
                            break;
                        } catch (Throwable ignored) {}
                    }
                }, "torrent-poll");
                poller.setDaemon(true);
                poller.start();
            }
            return true;
        }
    }

    public void onTorrentEnsureStarted() {
        netPool.execute(() -> {
            if (startTorrentEngineBlocking()) {
                String json = NativeTorrent.nativeStats();
                if (json != null && json.startsWith("[")) nativeTorrentStats(json);
            }
        });
    }

    public void onTorrentAddMagnet(String uri) {
        netPool.execute(() -> {
            if (!startTorrentEngineBlocking()) return;
            String res = NativeTorrent.nativeAddMagnet(uri);
            handleTorrentAddResult(res);
        });
    }

    public void onTorrentAddUrl(String url) {
        netPool.execute(() -> {
            if (!startTorrentEngineBlocking()) return;
            String res = NativeTorrent.nativeAddUrl(url);
            handleTorrentAddResult(res);
        });
    }

    private void handleTorrentAddResult(String res) {
        if (res != null && res.contains("\"error\"")) {
            try {
                String err = new JSONObject(res).optString("error", "Failed");
                nativeToast("Torrent: " + err);
            } catch (Throwable t) {
                nativeToast("Failed to add torrent");
            }
        } else {
            nativeToast("Torrent added");
        }
        String stats = NativeTorrent.nativeStats();
        if (stats != null && stats.startsWith("[")) nativeTorrentStats(stats);
    }

    public void onTorrentPause(int id) {
        netPool.execute(() -> {
            if (!torrentStarted) return;
            NativeTorrent.nativePause(id);
            String stats = NativeTorrent.nativeStats();
            if (stats != null && stats.startsWith("[")) nativeTorrentStats(stats);
        });
    }

    public void onTorrentResume(int id) {
        netPool.execute(() -> {
            if (!torrentStarted) return;
            NativeTorrent.nativeResume(id);
            String stats = NativeTorrent.nativeStats();
            if (stats != null && stats.startsWith("[")) nativeTorrentStats(stats);
        });
    }

    public void onTorrentRemove(int id, boolean deleteFiles) {
        netPool.execute(() -> {
            if (!torrentStarted) return;
            NativeTorrent.nativeRemove(id, deleteFiles);
            String stats = NativeTorrent.nativeStats();
            if (stats != null && stats.startsWith("[")) nativeTorrentStats(stats);
        });
    }

    public void onYtDlpFetchFormats(String pageUrl) {
        netPool.execute(() -> {
            YtDlpHelper.FormatResult r = ytdlp.fetchFormats(pageUrl);
            nativeVideoFormats(pageUrl, r.title, r.formatsJson, r.error);
        });
    }

    public void onYtDlpResolveStream(String pageUrl, String fallbackTitle) {
        netPool.execute(() -> {
            YtDlpHelper.StreamResult r = ytdlp.resolveStreamUrl(pageUrl);
            String t = (r.title != null && !r.title.isEmpty()) ? r.title : fallbackTitle;
            nativeYtDlpStreamResolved(pageUrl, t != null ? t : "", r.streamUrl, r.error);
        });
    }

    public void onVideoTextureReady(int oesTexId) {
        if (embeddedPlayer != null) {
            embeddedPlayer.attachOesTexture(oesTexId);
        }
    }

    public boolean onUpdateVideoTexImage(float[] outMatrix) {
        return embeddedPlayer != null && embeddedPlayer.updateTexImage(outMatrix);
    }

    private void beginPlayerSessionOrientation() {
        main.removeCallbacks(unlockOrientationTask);
        if (!inPlayerSession) {
            prePlayerOrientation = getResources().getConfiguration().orientation;
            playerRotated = false;
            inPlayerSession = true;
        }
    }

    private void endPlayerSessionOrientation() {
        WindowManager.LayoutParams lp = getWindow().getAttributes();
        if (lp.screenBrightness >= 0f) {
            lp.screenBrightness = WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE;
            getWindow().setAttributes(lp);
        }
        boolean shouldRestore = playerRotated || getRequestedOrientation() != ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED;
        int orig = prePlayerOrientation;
        inPlayerSession = false;
        playerRotated = false;
        prePlayerOrientation = Configuration.ORIENTATION_UNDEFINED;
        if (shouldRestore) {
            main.removeCallbacks(unlockOrientationTask);
            if (orig == Configuration.ORIENTATION_LANDSCAPE) {
                setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
            } else if (orig == Configuration.ORIENTATION_PORTRAIT) {
                setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT);
            } else {
                setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
            }
            main.postDelayed(unlockOrientationTask, 700);
        }
    }

    public void onPlayerOpen(String sourceUrl, String pageUrl, String title, long startMs) {
        main.post(() -> {
            beginPlayerSessionOrientation();
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            WebView activeWv = webViews.get(activeTabId);
            if (activeWv != null) activeWv.onPause();
            String resolved = sourceUrl;
            if (resolved != null && resolved.startsWith("dl://")) {
                File f = resolveLocalFile(resolved);
                resolved = "file://" + f.getAbsolutePath();
            }
            if (embeddedPlayer != null) embeddedPlayer.open(resolved, pageUrl, title, startMs);
        });
    }

    public void onPlayerClose() {
        main.post(() -> {
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            if (embeddedPlayer != null) embeddedPlayer.close();
            if (mediaSession != null) mediaSession.clear();
            WebView activeWv = webViews.get(activeTabId);
            if (activeWv != null) activeWv.onResume();
            endPlayerSessionOrientation();
        });
    }

    public void onPlayerTogglePlay() {
        if (embeddedPlayer != null) embeddedPlayer.togglePlay();
    }

    public void onPlayerReplay() {
        if (embeddedPlayer != null) embeddedPlayer.replay();
    }

    public void onPlayerSeekTo(long posMs) {
        if (embeddedPlayer != null) embeddedPlayer.seekTo(posMs);
    }

    public void onPlayerSetSpeed(float speed) {
        if (embeddedPlayer != null) embeddedPlayer.setSpeed(speed);
    }

    public void onPlayerSetBrightness(float val) {
        main.post(() -> {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.screenBrightness = Math.max(0.02f, Math.min(1.0f, val));
            getWindow().setAttributes(lp);
        });
    }

    public void onPlayerSetVolume(float val) {
        main.post(() -> {
            AudioManager am = (AudioManager) getSystemService(Context.AUDIO_SERVICE);
            if (am != null) {
                int max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
                int idx = Math.round(Math.max(0f, Math.min(1f, val)) * max);
                am.setStreamVolume(AudioManager.STREAM_MUSIC, idx, 0);
            }
        });
    }

    public void onPlayerToggleRotate() {
        main.post(() -> {
            main.removeCallbacks(unlockOrientationTask);
            playerRotated = true;
            int cur = getResources().getConfiguration().orientation;
            setRequestedOrientation(cur == Configuration.ORIENTATION_LANDSCAPE
                    ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                    : ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
        });
    }

    public void onYtDlpDownload(long id, String pageUrl, String formatSelector, String title) {
        netPool.execute(() -> ytdlp.downloadVideo(pageUrl, formatSelector, title,
                (done, total, path, status, err) -> nativeDownloadProgress(id, done, total, path, status, err)));
    }

    public void onVideoCmd(long tabId, String cmdJson) {
        main.post(() -> {
            WebView wv = webViews.get(tabId);
            if (wv != null && cmdJson != null) {
                wv.evaluateJavascript("window.__jhVideo && window.__jhVideo.handle(" + cmdJson + ");", null);
            }
        });
    }

    private void sendActiveVideoCmd(String cmdJson) {
        long tid = activeVideoTabId >= 0 ? activeVideoTabId : activeTabId;
        if (tid >= 0) onVideoCmd(tid, cmdJson);
    }

    // --- WebView Setup ---

    private boolean launchBrowsableActivity(Uri uri, String packageName) {
        if (uri == null || uri.getScheme() == null || getPackageName().equals(packageName)) return false;
        Intent target = new Intent(Intent.ACTION_VIEW, uri.normalizeScheme())
                .addCategory(Intent.CATEGORY_BROWSABLE)
                .setPackage(packageName);
        if (isWebLink(target.getData()) && packageName == null) {
            if (Build.VERSION.SDK_INT >= 30) {
                target.addFlags(Intent.FLAG_ACTIVITY_REQUIRE_NON_BROWSER | Intent.FLAG_ACTIVITY_REQUIRE_DEFAULT);
            } else {
                ResolveInfo resolved = getPackageManager().resolveActivity(target,
                        PackageManager.MATCH_DEFAULT_ONLY | PackageManager.GET_RESOLVED_FILTER);
                if (resolved == null || resolved.activityInfo == null || resolved.filter == null
                        || resolved.filter.countDataAuthorities() == 0
                        || getPackageName().equals(resolved.activityInfo.packageName)) return false;
                target.setPackage(resolved.activityInfo.packageName);
            }
        }
        try {
            startActivity(target);
            return true;
        } catch (ActivityNotFoundException | SecurityException e) {
            return false;
        }
    }

    private void reportHistoryUpdate(WebView view, long tid, String url) {
        pageUrls.put(tid, url);
        nativeHistoryUpdated(tid, url, view.canGoBack(), view.canGoForward());
    }

    private void reportPageFinished(WebView view, long tid, String url) {
        if (url == null || !url.equals(view.getUrl())) return;
        String u = url;
        pageUrls.put(tid, u);
        String title = view.getTitle() != null ? view.getTitle() : "";
        String host = "";
        try {
            Uri parsed = Uri.parse(u);
            if (parsed.getHost() != null) host = parsed.getHost();
        } catch (Throwable ignored) {}
        boolean isHttps = u.startsWith("https://");
        String toCn = "", toO = "", byCn = "", byO = "", fromD = "", untilD = "";
        SslCertificate cert = view.getCertificate();
        if (cert != null) {
            SslCertificate.DName to = cert.getIssuedTo();
            SslCertificate.DName by = cert.getIssuedBy();
            if (to != null) {
                toCn = nonNull(to.getCName());
                toO = nonNull(to.getOName());
            }
            if (by != null) {
                byCn = nonNull(by.getCName());
                byO = nonNull(by.getOName());
            }
            SimpleDateFormat fmt = new SimpleDateFormat("yyyy-MM-dd", Locale.US);
            Date d1 = cert.getValidNotBeforeDate();
            Date d2 = cert.getValidNotAfterDate();
            if (d1 != null) fromD = fmt.format(d1);
            if (d2 != null) untilD = fmt.format(d2);
        }
        nativePageFinished(tid, u, title, view.canGoBack(), view.canGoForward(),
                host, isHttps, toCn, toO, byCn, byO, fromD, untilD);
        String hideCss = nativeHideCss(u);
        if (hideCss != null && !hideCss.isEmpty()) {
            injectCss(view, hideCss);
        }
        String msJs = loadAssetJs("MediaSessionAPI.js");
        if (!msJs.isEmpty()) view.evaluateJavascript(msJs, null);
        String vJs = loadAssetJs("video.js");
        if (!vJs.isEmpty()) view.evaluateJavascript(vJs, null);
    }

    private void configureWebView(WebView wv, TabBinding binding) {
        WebViewBlobDownload.captureBeforeRevocation(wv);
        final boolean incognito = binding.incognito;
        boolean hasIsolatedProfile = incognito && WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE);
        WebSettings ws = wv.getSettings();
        ws.setJavaScriptEnabled(settingJs);
        // With an isolated incognito profile, DOM storage is strictly scoped to that profile and wiped on close.
        ws.setDomStorageEnabled(!incognito || hasIsolatedProfile);
        ws.setDatabaseEnabled(!incognito);
        ws.setBuiltInZoomControls(true);
        ws.setDisplayZoomControls(false);
        ws.setSupportZoom(true);
        ws.setLoadWithOverviewMode(true);
        ws.setUseWideViewPort(true);
        ws.setMediaPlaybackRequiresUserGesture(false);
        ws.setMixedContentMode(WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE);
        ws.setSupportMultipleWindows(true);
        ws.setGeolocationEnabled(true);
        if (incognito) {
            ws.setCacheMode(WebSettings.LOAD_NO_CACHE);
            ws.setSaveFormData(false);
        }
        if (Build.VERSION.SDK_INT >= 33) {
            ws.setAlgorithmicDarkeningAllowed(settingForceDark);
        }
        applyDesktopSetting(ws, binding.desktop);

        CookieManager cm = cookieManagerFor(wv, incognito);
        cm.setAcceptCookie(true);
        cm.setAcceptThirdPartyCookies(wv, !incognito && settingThirdPartyCookies);

        wv.addJavascriptInterface(new Object() {
            @JavascriptInterface
            public void onPick(String label) {
                nativePickerSelection(label != null ? label : "");
            }
        }, "JellyHolo");

        wv.addJavascriptInterface(new Object() {
            @JavascriptInterface
            public void postMessage(String json) {
                if (json == null || json.isEmpty()) return;
                long tabId = binding.tabId;
                if (tabId <= 0 || tabId != activeTabId || (embeddedPlayer != null && embeddedPlayer.isActive())) return;
                try {
                    JSONObject o = new JSONObject(json);
                    if (!"state".equals(o.optString("type"))) return;
                    boolean playing = o.optBoolean("playing", false);
                    boolean ended = o.optBoolean("ended", false);
                    boolean muted = o.optBoolean("muted", false);
                    boolean loop = o.optBoolean("loop", false);
                    double time = o.optDouble("time", 0.0);
                    double dur = o.optDouble("duration", -1.0);
                    float rate = (float) o.optDouble("rate", 1.0);
                    String title = o.optString("title", "");
                    String page = o.optString("page", "");
                    String src = o.optString("src", "");
                    boolean fs = o.optBoolean("fullscreen", false);
                    activeVideoTabId = tabId;
                    nativeVideoState(tabId, playing, (float) time, (float) dur, rate, title, page, src, fs);
                    if (mediaSession != null) {
                        boolean decorative = muted || (loop && dur > 0 && dur < 20.0 && !fs);
                        boolean owned = mediaSessionTabId == tabId && mediaSession.isActive();
                        if (playing && !ended && (fs || !decorative)) {
                            mediaSessionTabId = tabId;
                            String host = "";
                            try {
                                Uri u = Uri.parse(page);
                                if (u.getHost() != null) host = u.getHost();
                            } catch (Throwable ignored) {}
                            mediaSession.update(title, host, true, (long) (time * 1000.0),
                                    dur > 0 ? (long) (dur * 1000.0) : -1L, rate);
                        } else if (owned) {
                            if ((ended || muted) && !fs) {
                                clearWebMediaSessionIfOwned(tabId);
                            } else {
                                String host = "";
                                try {
                                    Uri u = Uri.parse(page);
                                    if (u.getHost() != null) host = u.getHost();
                                } catch (Throwable ignored) {}
                                mediaSession.update(title, host, playing, (long) (time * 1000.0),
                                        dur > 0 ? (long) (dur * 1000.0) : -1L, rate);
                            }
                        }
                    }
                } catch (Throwable ignored) {}
            }
        }, "jhVideo");

        wv.setFindListener((active, count, done) -> nativeFindResults(active, count));

        wv.setDownloadListener((url, ua, contentDisposition, mimetype, contentLength) -> {
            String name = URLUtil.guessFileName(url, contentDisposition, mimetype);
            long blobToken = 0;
            if (url != null && url.startsWith("blob:")) {
                blobToken = nextBlobToken++;
                blobDownloadViews.put(blobToken, wv);
            }
            nativeDownloadRequested(nonNull(url), nonNull(name), nonNull(mimetype), blobToken);
        });

        wv.setOnLongClickListener(v -> {
            WebView.HitTestResult res = wv.getHitTestResult();
            if (res == null || res.getExtra() == null) return false;
            int t = res.getType();
            if (t == WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE) {
                String imgFallback = res.getExtra();
                android.os.Message msg = android.os.Message.obtain(new Handler(Looper.getMainLooper()) {
                    @Override
                    public void handleMessage(android.os.Message m) {
                        Bundle b = m.getData();
                        String href = b != null ? b.getString("url") : null;
                        if (href != null && !href.isEmpty()) {
                            nativeLongPressLink(href, false);
                        } else {
                            nativeLongPressLink(imgFallback, true);
                        }
                    }
                });
                wv.requestFocusNodeHref(msg);
                return true;
            }
            if (t == WebView.HitTestResult.SRC_ANCHOR_TYPE
                    || t == WebView.HitTestResult.IMAGE_TYPE) {
                boolean isImg = (t == WebView.HitTestResult.IMAGE_TYPE);
                nativeLongPressLink(res.getExtra(), isImg);
                return true;
            }
            return false;
        });

        wv.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
                if (req == null || req.getUrl() == null || req.isForMainFrame()) return null;
                long tid = binding.tabId > 0 ? binding.tabId : binding.parentTabId;
                String reqUrl = req.getUrl().toString();
                String pgUrl = tid > 0 ? pageUrls.getOrDefault(tid, "") : binding.openerUrl;
                Map<String, String> hdrs = req.getRequestHeaders();
                String accept = hdrs != null ? hdrs.getOrDefault("Accept", "") : "";
                if (tid > 0 && nativeShouldBlock(tid, reqUrl, pgUrl, accept)) {
                    return new WebResourceResponse("text/plain", "utf-8", 204, "No Content", null,
                            new ByteArrayInputStream(new byte[0]));
                }
                if (binding.tabId > 0) {
                    maybeSniffMediaUrl(binding.tabId, reqUrl);
                }
                return null;
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                if (req == null || req.getUrl() == null || !req.isForMainFrame()) return false;
                long tid = binding.tabId > 0 ? binding.tabId : binding.parentTabId;
                if (tid > 0 && tid == pickingTabId) return true; // Picking an element must never open it
                Uri u = req.getUrl();
                String s = u.toString();
                String scheme = u.getScheme() != null ? u.getScheme().toLowerCase(Locale.ROOT) : "";
                if (scheme.equals("magnet")) {
                    nativeNewIntentUrl(s);
                    if (binding.isPopup && !binding.hasCommittedPage) {
                        requestCloseBinding(binding);
                    }
                    return true;
                }
                if (scheme.equals("http") || scheme.equals("https")) {
                    String from;
                    if (binding.isPopup && !binding.checkedInitialBlock) {
                        binding.checkedInitialBlock = true;
                        from = binding.openerUrl;
                    } else {
                        from = tid > 0 ? pageUrls.getOrDefault(tid, "") : binding.openerUrl;
                    }
                    if (tid > 0 && nativeShouldBlockPage(tid, s, from)) {
                        nativeToast("Blocked ad redirect");
                        if (binding.isPopup && !binding.hasCommittedPage) {
                            requestCloseBinding(binding);
                        }
                        return true;
                    }
                    if ((req.hasGesture() || req.isRedirect()) && launchBrowsableActivity(u, null)) {
                        if (binding.isPopup && !binding.hasCommittedPage) requestCloseBinding(binding);
                        return true;
                    }
                    return false;
                }
                if (scheme.equals("about") || scheme.equals("blob") || scheme.equals("data")) return false;
                if (req.hasGesture() || req.isRedirect()) {
                    boolean launched = false;
                    if (scheme.equals("intent")) {
                        try {
                            Intent parsed = Intent.parseUri(s, Intent.URI_INTENT_SCHEME);
                            launched = launchBrowsableActivity(parsed.getData(), parsed.getPackage());
                            Uri fallback = Uri.parse(nonNull(parsed.getStringExtra("browser_fallback_url")))
                                    .normalizeScheme();
                            if (!launched && isWebLink(fallback)) {
                                String from = tid > 0 ? pageUrls.getOrDefault(tid, "") : binding.openerUrl;
                                if (tid > 0 && nativeShouldBlockPage(tid, fallback.toString(), from)) {
                                    nativeToast("Blocked ad redirect");
                                } else {
                                    view.loadUrl(fallback.toString());
                                    return true;
                                }
                            }
                        } catch (java.net.URISyntaxException e) {
                            Log.w(TAG, "Invalid app link");
                        }
                    } else {
                        launched = launchBrowsableActivity(u, null);
                    }
                    if (launched && binding.isPopup && !binding.hasCommittedPage) {
                        requestCloseBinding(binding);
                    }
                    if (!launched) nativeToast("No app could open this link");
                }
                return true;
            }

            @Override
            public void doUpdateVisitedHistory(WebView view, String url, boolean isReload) {
                if (url == null || url.isEmpty()) return;
                long tid = binding.tabId;
                if (tid > 0) {
                    reportHistoryUpdate(view, tid, url);
                } else {
                    binding.pendingHistoryUrl = url;
                }
            }

            @Override
            public void onPageStarted(WebView view, String url, Bitmap favicon) {
                String u = url != null ? url : "";
                if (binding.isPopup && !binding.checkedInitialBlock
                        && (u.startsWith("http://") || u.startsWith("https://"))) {
                    binding.checkedInitialBlock = true;
                    long checkId = binding.tabId > 0 ? binding.tabId : binding.parentTabId;
                    if (checkId > 0 && nativeShouldBlockPage(checkId, u, binding.openerUrl)) {
                        view.stopLoading();
                        nativeToast("Blocked ad popup");
                        requestCloseBinding(binding);
                        return;
                    }
                }
                if (!u.isEmpty() && !u.equals("about:blank")) {
                    binding.hasCommittedPage = true;
                }
                long tid = binding.tabId;
                if (tid > 0) {
                    pageUrls.put(tid, u);
                    sniffedStreams.remove(tid);
                    clearWebMediaSessionIfOwned(tid);
                    nativePageStarted(tid, u);
                    maybeSniffMediaUrl(tid, u);
                } else {
                    binding.pendingStartedUrl = u;
                }
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                String u = url != null ? url : "";
                long tid = binding.tabId;
                if (tid > 0) {
                    reportPageFinished(view, tid, u);
                } else {
                    binding.pendingFinishedUrl = u;
                }
            }
        });

        wv.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onProgressChanged(WebView view, int newProgress) {
                long tid = binding.tabId;
                if (tid > 0) nativePageProgress(tid, newProgress);
                else binding.pendingProgress = newProgress;
            }

            @Override
            public void onReceivedTitle(WebView view, String title) {
                if (title == null) return;
                long tid = binding.tabId;
                if (tid > 0) nativePageTitle(tid, title);
                else binding.pendingTitle = title;
            }

            @Override
            public boolean onCreateWindow(WebView view, boolean isDialog, boolean isUserGesture, android.os.Message resultMsg) {
                if (resultMsg == null || !(resultMsg.obj instanceof WebView.WebViewTransport)) {
                    return false;
                }
                long parentId = binding.tabId > 0 ? binding.tabId : activeTabId;
                if (parentId > 0 && parentId == pickingTabId) return false;
                String from = parentId > 0 ? pageUrls.getOrDefault(parentId, "") : "";
                // Keep the actual WebView attached to WebViewTransport so window.opener,
                // postMessage(), BroadcastChannel, and window.close() work for OAuth/SSO popups!
                WebView popupWv = new WebView(MainActivity.this);
                if (incognito) {
                    applyIncognitoProfile(popupWv);
                }
                popupWv.setBackgroundColor(Color.parseColor("#0C0C0C"));
                popupWv.setLayoutParams(new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
                TabBinding childBinding = new TabBinding(-1L, parentId, true, incognito, binding.desktop, from);
                configureWebView(popupWv, childBinding);
                long token = nextPopupToken++;
                pendingPopups.put(token, popupWv);
                pendingPopupBindings.put(token, childBinding);

                WebView.WebViewTransport transport = (WebView.WebViewTransport) resultMsg.obj;
                transport.setWebView(popupWv);
                resultMsg.sendToTarget();

                nativeOpenPopupTab(parentId, token);
                return true;
            }

            @Override
            public void onCloseWindow(WebView window) {
                requestCloseBinding(binding);
            }

            @Override
            public boolean onShowFileChooser(WebView webView, ValueCallback<Uri[]> filePathCallback, FileChooserParams params) {
                if (fileUploadCallback != null) fileUploadCallback.onReceiveValue(null);
                fileUploadCallback = filePathCallback;
                try {
                    startActivityForResult(params.createIntent(), REQ_FILE_CHOOSER);
                    return true;
                } catch (Throwable t) {
                    fileUploadCallback = null;
                    return false;
                }
            }

            @Override
            public void onShowCustomView(View view, CustomViewCallback callback) {
                if (customFullscreenView != null) {
                    callback.onCustomViewHidden();
                    return;
                }
                long tid = binding.tabId > 0 ? binding.tabId : activeTabId;
                customFullscreenView = view;
                customFullscreenCallback = callback;
                activeVideoTabId = tid;
                beginPlayerSessionOrientation();
                getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                setImmersiveFullscreen(true);
                fullscreenContainer.removeAllViews();
                fullscreenContainer.addView(view, new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
                fullscreenContainer.setVisibility(View.VISIBLE);
                webContainer.setVisibility(View.GONE);
                String title = wv.getTitle() != null ? wv.getTitle() : "";
                nativeWebFullscreenEntered(tid, title, currentDeviceBrightness(), currentDeviceVolume());
                String vJs = loadAssetJs("video.js");
                String coverCall = (vJs.isEmpty() ? "" : (vJs + "\n"))
                        + "window.__jhVideo && (window.__jhVideo.handle({cmd:'coverFs'}), window.__jhVideo.handle({cmd:'state'}));";
                wv.evaluateJavascript(coverCall, null);
                main.postDelayed(() -> {
                    if (customFullscreenView != null) {
                        wv.evaluateJavascript(
                                "window.__jhVideo && (window.__jhVideo.handle({cmd:'coverFs'}), window.__jhVideo.handle({cmd:'state'}));",
                                null);
                    }
                }, 260);
            }

            @Override
            public void onHideCustomView() {
                cleanupFullscreenView(true);
            }

            @Override
            public void onGeolocationPermissionsShowPrompt(String origin, GeolocationPermissions.Callback callback) {
                if (callback == null) return;
                main.post(() -> {
                    if (isFinishing() || isDestroyed()) {
                        callback.invoke(origin, false, false);
                        return;
                    }
                    cancelPendingGeoPermission();
                    final boolean retain = !incognito;
                    pendingGeoOrigin = origin;
                    pendingGeoCallback = callback;
                    pendingGeoRetain = retain;
                    String displayOrigin = formatPermissionOrigin(origin);
                    activeGeoDialog = showPermissionDialog(
                            "Location Permission",
                            displayOrigin + " wants to access your location.",
                            () -> {
                                activeGeoDialog = null;
                                if (pendingGeoCallback != callback) return;
                                if (hasLocationPermission()) {
                                    pendingGeoOrigin = null;
                                    pendingGeoCallback = null;
                                    pendingGeoRetain = false;
                                    callback.invoke(origin, true, retain);
                                } else {
                                    requestPermissions(
                                            new String[] {
                                                    Manifest.permission.ACCESS_FINE_LOCATION,
                                                    Manifest.permission.ACCESS_COARSE_LOCATION
                                            },
                                            REQ_GEO_PERMISSION
                                    );
                                }
                            },
                            () -> {
                                activeGeoDialog = null;
                                if (pendingGeoCallback == callback) {
                                    pendingGeoOrigin = null;
                                    pendingGeoCallback = null;
                                    pendingGeoRetain = false;
                                    callback.invoke(origin, false, false);
                                }
                            }
                    );
                });
            }

            @Override
            public void onGeolocationPermissionsHidePrompt() {
                main.post(MainActivity.this::cancelPendingGeoPermission);
            }

            @Override
            public void onPermissionRequest(PermissionRequest request) {
                if (request == null) return;
                main.post(() -> {
                    if (isFinishing() || isDestroyed()) {
                        request.deny();
                        return;
                    }
                    String[] requested = request.getResources();
                    List<String> supported = new ArrayList<>();
                    if (requested != null) {
                        for (String res : requested) {
                            if (isSupportedWebPermissionResource(res) && !supported.contains(res)) {
                                supported.add(res);
                            }
                        }
                    }
                    if (supported.isEmpty()) {
                        request.deny();
                        return;
                    }
                    cancelPendingWebPermission();
                    final String[] supportedResources = supported.toArray(new String[0]);
                    pendingWebPermissionRequest = request;
                    pendingWebPermissionResources = supportedResources;
                    String originStr = request.getOrigin() != null ? request.getOrigin().toString() : null;
                    String displayOrigin = formatPermissionOrigin(originStr);
                    String caps = describeWebPermissionResources(supported);
                    activeWebPermissionDialog = showPermissionDialog(
                            "Site Permission",
                            displayOrigin + " wants to access: " + caps + ".",
                            () -> {
                                activeWebPermissionDialog = null;
                                if (pendingWebPermissionRequest != request) return;
                                List<String> missing = new ArrayList<>();
                                for (String res : supportedResources) {
                                    String androidPerm = requiredAndroidPermissionForResource(res);
                                    if (androidPerm != null
                                            && checkSelfPermission(androidPerm) != PackageManager.PERMISSION_GRANTED
                                            && !missing.contains(androidPerm)) {
                                        missing.add(androidPerm);
                                    }
                                }
                                if (missing.isEmpty()) {
                                    pendingWebPermissionRequest = null;
                                    pendingWebPermissionResources = null;
                                    request.grant(supportedResources);
                                } else {
                                    requestPermissions(missing.toArray(new String[0]), REQ_WEB_PERMISSION);
                                }
                            },
                            () -> {
                                activeWebPermissionDialog = null;
                                if (pendingWebPermissionRequest == request) {
                                    pendingWebPermissionRequest = null;
                                    pendingWebPermissionResources = null;
                                    request.deny();
                                }
                            }
                    );
                });
            }

            @Override
            public void onPermissionRequestCanceled(PermissionRequest request) {
                main.post(() -> {
                    if (request != null && request == pendingWebPermissionRequest) {
                        pendingWebPermissionRequest = null;
                        pendingWebPermissionResources = null;
                        Dialog dlg = activeWebPermissionDialog;
                        activeWebPermissionDialog = null;
                        if (dlg != null && dlg.isShowing()) {
                            dlg.dismiss();
                        }
                    }
                });
            }
        });
    }

    private void maybeSniffMediaUrl(long tabId, String reqUrl) {
        if (reqUrl == null || !(reqUrl.startsWith("http://") || reqUrl.startsWith("https://"))) return;
        String path = reqUrl;
        int q = path.indexOf('?');
        if (q >= 0) path = path.substring(0, q);
        int h = path.indexOf('#');
        if (h >= 0) path = path.substring(0, h);
        String low = path.toLowerCase(Locale.ROOT);
        boolean isHls = low.endsWith(".m3u8");
        boolean isDirect = low.endsWith(".mp4") || low.endsWith(".webm");
        if (!isHls && !isDirect) return;
        // Skip tiny preview/thumbnail/sprite clips
        if (low.contains("preview") || low.contains("thumb") || low.contains("sprite") || low.contains("teaser")) return;
        String existing = sniffedStreams.get(tabId);
        // Keep the first master .m3u8 playlist seen on this page (don't downgrade to a variant or mp4)
        if (existing != null && existing.toLowerCase(Locale.ROOT).contains(".m3u8")) {
            return;
        }
        if (isHls || existing == null) {
            sniffedStreams.put(tabId, reqUrl);
            nativeSniffedStream(tabId, reqUrl);
        }
    }

    private void applyDesktopSetting(WebSettings ws, boolean desktop) {
        if (desktop) {
            ws.setUserAgentString(DESKTOP_UA);
            ws.setUseWideViewPort(true);
            ws.setLoadWithOverviewMode(true);
        } else {
            ws.setUserAgentString(null);
        }
    }

    private String loadPickerJs() {
        if (cachedPickerJs != null) return cachedPickerJs;
        cachedPickerJs = readAssetText("picker.js");
        return cachedPickerJs;
    }

    private String loadAssetJs(String name) {
        if ("video.js".equals(name)) {
            if (cachedVideoJs == null) cachedVideoJs = readAssetText(name);
            return cachedVideoJs;
        }
        if ("MediaSessionAPI.js".equals(name)) {
            if (cachedMediaSessionJs == null) cachedMediaSessionJs = readAssetText(name);
            return cachedMediaSessionJs;
        }
        return readAssetText(name);
    }

    private String readAssetText(String name) {
        try (InputStream in = getAssets().open(name);
             BufferedReader br = new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8))) {
            StringBuilder sb = new StringBuilder();
            String line;
            while ((line = br.readLine()) != null) sb.append(line).append('\n');
            return sb.toString();
        } catch (Throwable t) {
            Log.e(TAG, name + " missing", t);
            return "";
        }
    }

    private static String unquoteJsString(String val) {
        if (val == null || val.equals("null")) return "";
        try {
            return new JSONObject("{\"v\":" + val + "}").optString("v", "");
        } catch (Throwable t) {
            return val.replaceAll("^\"|\"$", "");
        }
    }

    private static String httpGetString(String urlStr, int timeoutMs) throws Exception {
        HttpURLConnection conn = (HttpURLConnection) new URL(urlStr).openConnection();
        conn.setConnectTimeout(timeoutMs);
        conn.setReadTimeout(timeoutMs);
        conn.setInstanceFollowRedirects(true);
        conn.setRequestProperty("User-Agent", "HoloBrowser/2.0");
        try {
            int code = conn.getResponseCode();
            if (code >= 400) throw new Exception("HTTP " + code);
            try (InputStream in = conn.getInputStream();
                 BufferedReader br = new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8))) {
                StringBuilder sb = new StringBuilder();
                char[] buf = new char[8192];
                int n;
                while ((n = br.read(buf)) != -1) sb.append(buf, 0, n);
                return sb.toString();
            }
        } finally {
            conn.disconnect();
        }
    }

    private static String nonNull(String s) { return s != null ? s : ""; }

    private void showKeyboard(View v) {
        InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm != null) imm.showSoftInput(v, InputMethodManager.SHOW_IMPLICIT);
    }

    private void hideKeyboard(View v) {
        InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        if (imm != null) imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
    }

    // --- Native Rust JNI Methods ---

    private static native void nativeInit(MainActivity activity, String dataDir, float density, String initialUrl);
    private static native void nativeSurfaceReady(Surface surface);
    private static native void nativeSurfaceDestroyed();
    private static native void nativeInsets(int top, int bottom);
    private static native void nativeTouch(int kind, float x, float y);
    private static native void nativeBack();
    private static native void nativeNewIntentUrl(String url);
    private static native void nativeOpenChildTab(long parentTabId, String url);
    private static native void nativeOpenPopupTab(long parentTabId, long popupToken);
    private static native void nativeCloseTab(long tabId);
    private static native void nativeAppBackground();
    private static native void nativeUrlTextChanged(String text);
    private static native void nativeUrlSubmitted(String text);
    private static native void nativeFindTextChanged(String text);
    private static native void nativeFindResults(int active, int total);
    private static native void nativePageStarted(long tabId, String url);
    private static native void nativeHistoryUpdated(long tabId, String url, boolean canBack, boolean canForward);
    private static native void nativePageProgress(long tabId, int progress);
    private static native void nativePageTitle(long tabId, String title);
    private static native void nativePageFinished(
            long tabId, String url, String title, boolean canBack, boolean canForward,
            String host, boolean isHttps, String toCn, String toO, String byCn, String byO,
            String validFrom, String validUntil);
    private static native void nativeTabThumb(long tabId, byte[] rgba);
    private static native void nativeLongPressLink(String url, boolean isImage);
    private static native void nativeDownloadRequested(String url, String filename, String mime, long blobToken);
    private static native void nativeDownloadProgress(long id, long done, long total, String path, int statusCode, String error);
    private static native void nativePickerSelection(String label);
    private static native void nativePickerCommitted(String selector);
    private static native boolean nativeShouldBlock(long tabId, String url, String pageUrl, String accept);
    private static native boolean nativeShouldBlockPage(long tabId, String url, String fromUrl);
    private static native String nativeHideCss(String url);
    private static native void nativeCompileBlockLists(String[] ids, String[] bodies, String[] errors);
    private static native void nativeSuggestionsLoaded(String query, String body);
    private static native void nativeToast(String msg);
    private static native void nativeUpdateStatus(String status, String toast);
    private static native void nativeDialogResult(int kind, String a, String b);
    private static native void nativeTorrentStats(String json);
    private static native void nativeVideoFormats(String pageUrl, String title, String formatsJson, String error);
    private static native void nativeVideoState(
            long tabId, boolean playing, float timeSec, float durSec, float rate,
            String title, String pageUrl, String srcUrl, boolean fullscreen);
    private static native void nativeVideoFrameAvailable();
    private static native void nativePlayerStatus(
            boolean playing, long posMs, long durMs, int vw, int vh, String error);
    private static native void nativePlayerCompleted();
    private static native void nativeYtDlpStreamResolved(
            String pageUrl, String title, String streamUrl, String error);
    private static native void nativeSniffedStream(long tabId, String url);
    private static native void nativeTryTakeoverFullscreen(long tabId);
    private static native void nativeWebFullscreenEntered(long tabId, String title, float brightness, float volume);
    private static native void nativeWebFullscreenExited();
}
