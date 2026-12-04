package dev.jellyholo.browser;

import android.app.Activity;
import android.app.Dialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Rect;
import android.graphics.SurfaceTexture;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.media.AudioManager;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.Log;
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
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONObject;
import org.mozilla.geckoview.AllowOrDeny;
import org.mozilla.geckoview.ContentBlocking;
import org.mozilla.geckoview.GeckoResult;
import org.mozilla.geckoview.GeckoRuntime;
import org.mozilla.geckoview.GeckoRuntimeSettings;
import org.mozilla.geckoview.GeckoSession;
import org.mozilla.geckoview.GeckoSessionSettings;
import org.mozilla.geckoview.GeckoView;
import org.mozilla.geckoview.MediaSession;
import org.mozilla.geckoview.SessionFinder;
import org.mozilla.geckoview.StorageController;
import org.mozilla.geckoview.WebExtension;
import org.mozilla.geckoview.WebResponse;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.net.URLDecoder;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.cert.X509Certificate;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Holo Browser (GeckoView-only branch):
 * - Full-screen transparent Rust OpenGL ES 3.0 TextureView overlay (Dark Holo chrome, tabs, bookmarks,
 *   history, downloads, torrents, adblock, settings, embedded Holo Video player)
 * - Mozilla GeckoView (BACKEND_TEXTURE_VIEW) with per-tab GeckoSession instances
 * - Built-in WebExtension bridging Rust jellyblock adblocker, stream sniffer, element picker & video controls
 */
public class MainActivity extends Activity {
    static { System.loadLibrary("holobrowser"); }

    private static final String TAG = "HoloBrowser";
    private static final String GECKO_EXT_ID = "holobrowser@jellyholo.dev";
    private static final String GECKO_EXT_URI = "resource://android/assets/gecko_ext/";
    private static final String GECKO_NATIVE_APP = "holobrowser";
    private static final int REQ_FILE_CHOOSER = 201;

    private static GeckoRuntime geckoRuntime;
    private static WebExtension geckoExtension;

    private static final class TabSession {
        volatile long tabId;
        final long parentTabId;
        final boolean isPopup;
        final GeckoSession session;
        final boolean incognito;
        volatile boolean desktop;
        final String openerUrl;
        boolean checkedInitialBlock = false;
        boolean hasCommittedPage = false;
        boolean closeRequested = false;
        boolean pendingPageStop = false;
        int pendingProgress = -1;
        boolean canBack = false;
        boolean canForward = false;
        boolean fullscreen = false;
        String url = "";
        String title = "";
        String lastFindQuery = "";
        GeckoSession.ProgressDelegate.SecurityInformation security = null;
        WebExtension.Port contentPort = null;
        MediaSession mediaSession = null;

        TabSession(long tabId, GeckoSession session, boolean incognito, boolean desktop) {
            this(tabId, -1L, false, session, incognito, desktop, "");
        }

        TabSession(long tabId, long parentTabId, boolean isPopup, GeckoSession session,
                   boolean incognito, boolean desktop, String openerUrl) {
            this.tabId = tabId;
            this.parentTabId = parentTabId;
            this.isPopup = isPopup;
            this.session = session;
            this.incognito = incognito;
            this.desktop = desktop;
            this.openerUrl = openerUrl != null ? openerUrl : "";
        }
    }

    private ManagedDownloads managedDownloads;
    private final ConcurrentHashMap<Long, WebResponse> blobResponses = new ConcurrentHashMap<>();
    private long nextBlobToken = 1;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService netPool = Executors.newFixedThreadPool(4);
    private final Map<Long, TabSession> tabSessions = new HashMap<>();
    private final Map<Long, TabSession> pendingPopups = new HashMap<>();
    private long nextPopupToken = 1L;
    private final ConcurrentHashMap<Long, String> pageUrls = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<Long, String> sniffedStreams = new ConcurrentHashMap<>();

    private FrameLayout root;
    private TextureView glView;
    private Surface glSurface = null;
    private FrameLayout webContainer;
    private GeckoView geckoView;
    private EditText urlInput;
    private EditText findInput;
    private boolean wvVisible = false;
    private boolean wvInteractive = false;
    private int wvTopPx = 0;
    private int wvBottomPx = 0;
    private boolean passTouchToWebView = false;
    private boolean geckoFullscreen = false;

    private long activeTabId = -1;
    private boolean suppressUrlWatch = false;
    private boolean suppressFindWatch = false;
    private boolean settingJs = true;
    private boolean settingThirdPartyCookies = false;
    private boolean settingForceDark = false;
    private boolean settingDnt = true;

    private GeckoSession.PromptDelegate.FilePrompt pendingFilePrompt = null;
    private GeckoResult<GeckoSession.PromptDelegate.PromptResponse> pendingFileResult = null;

    // BitTorrent engine, yt-dlp helper, MediaSession controller, and embedded Holo Video player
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

    private final WebExtension.MessageDelegate bgExtensionDelegate = new WebExtension.MessageDelegate() {
        @Override
        public GeckoResult<Object> onMessage(String nativeApp, Object message, WebExtension.MessageSender sender) {
            if (!(message instanceof JSONObject)) return null;
            JSONObject obj = (JSONObject) message;
            String type = obj.optString("type", "");
            if ("sniff".equals(type)) {
                String url = obj.optString("url", "");
                String page = obj.optString("page", "");
                long tid = resolveTabIdForPage(page);
                if (tid >= 0) maybeSniffMediaUrl(tid, url);
                return GeckoResult.fromValue(Boolean.FALSE);
            }
            if ("checkBlock".equals(type)) {
                String url = obj.optString("url", "");
                String page = obj.optString("page", "");
                String accept = obj.optString("accept", "*/*");
                long tid = resolveTabIdForPage(page);
                if (page.isEmpty() && tid >= 0) {
                    page = pageUrls.getOrDefault(tid, "");
                }
                boolean block = tid >= 0 && nativeShouldBlock(tid, url, page, accept);
                return GeckoResult.fromValue(Boolean.valueOf(block));
            }
            return GeckoResult.fromValue(Boolean.FALSE);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        float density = getResources().getDisplayMetrics().density;

        ensureGeckoRuntime();

        root = new FrameLayout(this);
        root.setBackgroundColor(Color.parseColor("#0C0C0C"));
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets i = insets.getInsets(
                        android.view.WindowInsets.Type.systemBars()
                                | android.view.WindowInsets.Type.displayCutout());
                nativeInsets(i.top, i.bottom);
            } else {
                nativeInsets(insets.getStableInsetTop(), insets.getStableInsetBottom());
            }
            return v.onApplyWindowInsets(insets);
        });

        // 1. GeckoView container sits underneath the transparent Rust GL overlay so
        //    Early-Chrome menus, dialogs, and toasts float smoothly over the live webpage!
        webContainer = new FrameLayout(this);
        webContainer.setBackgroundColor(Color.parseColor("#0C0C0C"));
        webContainer.setVisibility(View.INVISIBLE);
        root.addView(webContainer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        geckoView = new GeckoView(this);
        // TextureView backend ensures GeckoView composites cleanly below our transparent Rust GL overlay
        geckoView.setViewBackend(GeckoView.BACKEND_TEXTURE_VIEW);
        geckoView.coverUntilFirstPaint(Color.parseColor("#0C0C0C"));
        geckoView.setActivityContextDelegate(() -> MainActivity.this);
        webContainer.addView(geckoView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // 2. Full-screen transparent Rust OpenGL ES 3.0 TextureView overlay
        glView = new TextureView(this) {
            @Override
            public boolean onTouchEvent(MotionEvent ev) {
                int act = ev.getActionMasked();
                if (act == MotionEvent.ACTION_DOWN) {
                    float y = ev.getY();
                    int h = root.getHeight();
                    if (!geckoFullscreen && wvVisible && wvInteractive && y >= wvTopPx && y <= h - wvBottomPx) {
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
                nativeSurfaceReady(glSurface);
            }
            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture st, int w, int h) {
                if (glSurface != null && glSurface.isValid()) {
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

        setContentView(root);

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
    }

    private String writeGeckoConfigYaml() {
        File cfg = new File(getFilesDir(), "geckoview-config.yaml");
        String yaml = "prefs:\n"
                // Process & RAM tuning for 4 GB Android devices
                + "  dom.ipc.processPrelaunch.enabled: false\n"
                + "  dom.ipc.processCount: 1\n"
                + "  layers.gpu-process.enabled: false\n"
                + "  media.utility-process.enabled: false\n"
                + "  browser.cache.memory.capacity: 32768\n"
                + "  browser.sessionhistory.max_total_viewers: 1\n"
                + "  image.mem.surfacecache.max_size_kb: 32768\n"
                + "  javascript.options.mem.high_water_mark: 64\n"
                // Snappy Android scroll & fling physics (Gecko expects quoted strings for APZ floats)
                + "  apz.fling_friction: \"0.0018\"\n"
                + "  apz.max_velocity_inches_per_ms: \"0.25\"\n"
                + "  apz.touch_start_tolerance: \"0.02\"\n"
                + "  apz.touch_move_tolerance: \"0.015\"\n"
                + "  apz.fling_curve_function_x1: \"0.0\"\n"
                + "  apz.fling_curve_function_y1: \"0.0\"\n"
                + "  apz.fling_curve_function_x2: \"1.0\"\n"
                + "  apz.fling_curve_function_y2: \"1.0\"\n";
        try (FileOutputStream fos = new FileOutputStream(cfg)) {
            fos.write(yaml.getBytes(StandardCharsets.UTF_8));
            return cfg.getAbsolutePath();
        } catch (Throwable t) {
            Log.w(TAG, "Failed writing geckoview-config.yaml", t);
            return null;
        }
    }

    private void ensureGeckoRuntime() {
        if (geckoRuntime == null) {
            ContentBlocking.Settings cb = new ContentBlocking.Settings.Builder()
                    .cookieBehavior(settingThirdPartyCookies
                            ? ContentBlocking.CookieBehavior.ACCEPT_ALL
                            : ContentBlocking.CookieBehavior.ACCEPT_FIRST_PARTY_AND_ISOLATE_OTHERS)
                    .build();
            GeckoRuntimeSettings.Builder rb = new GeckoRuntimeSettings.Builder()
                    .javaScriptEnabled(settingJs)
                    .globalPrivacyControlEnabled(settingDnt)
                    .preferredColorScheme(settingForceDark
                            ? GeckoRuntimeSettings.COLOR_SCHEME_DARK
                            : GeckoRuntimeSettings.COLOR_SCHEME_SYSTEM)
                    .contentBlocking(cb)
                    .fissionEnabled(false)
                    .extensionsProcessEnabled(false)
                    .lowMemoryDetection(true)
                    .aboutConfigEnabled(true)
                    .extensionsWebAPIEnabled(false)
                    .consoleOutput(false);
            String cfgPath = writeGeckoConfigYaml();
            if (cfgPath != null) rb.configFilePath(cfgPath);
            geckoRuntime = GeckoRuntime.create(getApplicationContext(), rb.build());
        }
        installBuiltInExtension();
    }

    private void installBuiltInExtension() {
        if (geckoRuntime == null) return;
        if (geckoExtension != null) {
            attachExtensionDelegates(geckoExtension);
            return;
        }
        geckoRuntime.getWebExtensionController()
                .ensureBuiltIn(GECKO_EXT_URI, GECKO_EXT_ID)
                .accept(ext -> {
                    if (ext == null) {
                        Log.w(TAG, "ensureBuiltIn returned null extension");
                        return;
                    }
                    geckoExtension = ext;
                    if (ext.metaData != null && ext.metaData.allowedInPrivateBrowsing) {
                        attachExtensionDelegates(ext);
                    } else {
                        geckoRuntime.getWebExtensionController()
                                .setAllowedInPrivateBrowsing(ext, true)
                                .accept(updated -> {
                                    WebExtension target = updated != null ? updated : ext;
                                    geckoExtension = target;
                                    attachExtensionDelegates(target);
                                }, err -> {
                                    Log.w(TAG, "setAllowedInPrivateBrowsing failed", err);
                                    attachExtensionDelegates(ext);
                                });
                    }
                }, err -> Log.e(TAG, "Failed to install built-in Gecko WebExtension", err));
    }

    private void attachExtensionDelegates(WebExtension ext) {
        main.post(() -> {
            ext.setMessageDelegate(bgExtensionDelegate, GECKO_NATIVE_APP);
            for (TabSession ts : tabSessions.values()) {
                attachSessionExtensionDelegate(ts, ext);
            }
        });
    }

    private void attachSessionExtensionDelegate(TabSession ts, WebExtension ext) {
        if (ext == null || ts == null) return;
        ts.session.getWebExtensionController().setMessageDelegate(ext, new WebExtension.MessageDelegate() {
            @Override
            public void onConnect(WebExtension.Port port) {
                ts.contentPort = port;
                port.setDelegate(new WebExtension.PortDelegate() {
                    @Override
                    public void onPortMessage(Object message, WebExtension.Port p) {
                        handleContentPortMessage(ts, p, message);
                    }

                    @Override
                    public void onDisconnect(WebExtension.Port p) {
                        if (ts.contentPort == p) ts.contentPort = null;
                    }
                });
            }
        }, GECKO_NATIVE_APP);
    }

    private void handleContentPortMessage(TabSession ts, WebExtension.Port port, Object message) {
        if (!(message instanceof JSONObject)) return;
        JSONObject o = (JSONObject) message;
        String type = o.optString("type", "");
        switch (type) {
            case "pageReady": {
                String page = o.optString("page", ts.url);
                String hideCss = nativeHideCss(page);
                if (hideCss != null && !hideCss.isEmpty()) {
                    postToContent(port, "injectCss", "css", hideCss);
                }
                break;
            }
            case "videoState": {
                if (ts.tabId != activeTabId || (embeddedPlayer != null && embeddedPlayer.isActive())) return;
                boolean playing = o.optBoolean("playing", false);
                boolean ended = o.optBoolean("ended", false);
                boolean muted = o.optBoolean("muted", false);
                boolean loop = o.optBoolean("loop", false);
                double time = o.optDouble("time", 0.0);
                double dur = o.optDouble("duration", -1.0);
                float rate = (float) o.optDouble("rate", 1.0);
                String title = o.optString("title", ts.title);
                String page = o.optString("page", ts.url);
                String src = o.optString("src", "");
                boolean fs = o.optBoolean("fullscreen", false);
                activeVideoTabId = ts.tabId;
                nativeVideoState(ts.tabId, playing, (float) time, (float) dur, rate, title, page, src, fs);
                if (mediaSession != null) {
                    boolean decorative = muted || (loop && dur > 0 && dur < 20.0 && !fs);
                    boolean owned = mediaSessionTabId == ts.tabId && mediaSession.isActive();
                    if (playing && !ended && (fs || !decorative)) {
                        mediaSessionTabId = ts.tabId;
                        String host = extractHost(page);
                        mediaSession.update(title, host, true, (long) (time * 1000.0),
                                dur > 0 ? (long) (dur * 1000.0) : -1L, rate);
                    } else if (owned) {
                        if ((ended || muted) && !fs) {
                            clearWebMediaSessionIfOwned(ts.tabId);
                        } else {
                            String host = extractHost(page);
                            mediaSession.update(title, host, playing, (long) (time * 1000.0),
                                    dur > 0 ? (long) (dur * 1000.0) : -1L, rate);
                        }
                    }
                }
                break;
            }
            case "pickerSelection": {
                nativePickerSelection(o.optString("label", ""));
                break;
            }
            case "pickerCommit": {
                nativePickerCommitted(o.optString("selector", ""));
                break;
            }
        }
    }

    private void postToContent(WebExtension.Port port, String cmd, String key, Object val) {
        if (port == null) return;
        try {
            JSONObject msg = new JSONObject();
            msg.put("cmd", cmd);
            if (key != null) msg.put(key, val);
            port.postMessage(msg);
        } catch (Throwable ignored) {}
    }

    private long resolveTabIdForPage(String pageUrl) {
        if (pageUrl != null && !pageUrl.isEmpty()) {
            for (Map.Entry<Long, String> e : pageUrls.entrySet()) {
                String u = e.getValue();
                if (u != null && !u.isEmpty() && (pageUrl.equals(u) || pageUrl.startsWith(u) || u.startsWith(pageUrl))) {
                    return e.getKey();
                }
            }
        }
        return activeTabId;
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
        if (intent != null && Intent.ACTION_VIEW.equals(intent.getAction()) && intent.getData() != null) {
            return intent.getData().toString();
        }
        return "";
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
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) {
                if (ts.contentPort != null) {
                    try {
                        postToContent(ts.contentPort, "videoCmd", "payload", new JSONObject("{\"cmd\":\"exit\"}"));
                    } catch (Throwable ignored) {}
                }
                if (ts.fullscreen) {
                    ts.session.exitFullScreen();
                }
                cleanupGeckoFullscreen(ts, false);
            }
        });
    }

    private void cleanupGeckoFullscreen(TabSession ts, boolean notifyNative) {
        boolean was = geckoFullscreen || (ts != null && ts.fullscreen);
        if (ts != null) ts.fullscreen = false;
        geckoFullscreen = false;
        if (!was) return;
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setImmersiveFullscreen(false);
        applyWebContainerLayout();
        endPlayerSessionOrientation();
        if (notifyNative) nativeWebFullscreenExited();
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        handleBackPressed();
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        if (geckoRuntime != null) {
            geckoRuntime.configurationChanged(newConfig);
        }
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
        managedDownloads.start();
        TabSession active = tabSessions.get(activeTabId);
        if (active != null && (embeddedPlayer == null || !embeddedPlayer.isActive())) {
            active.session.setActive(true);
        }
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
        if (geckoView != null) {
            try { geckoView.releaseSession(); } catch (Throwable ignored) {}
        }
        for (TabSession ts : tabSessions.values()) {
            try { ts.session.close(); } catch (Throwable ignored) {}
        }
        for (TabSession ts : pendingPopups.values()) {
            try { ts.session.close(); } catch (Throwable ignored) {}
        }
        tabSessions.clear();
        pendingPopups.clear();
        netPool.shutdownNow();
        blobResponses.values().forEach(MainActivity::closeDownloadResponse);
        blobResponses.clear();
        super.onDestroy();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_FILE_CHOOSER && pendingFilePrompt != null && pendingFileResult != null) {
            GeckoSession.PromptDelegate.FilePrompt prompt = pendingFilePrompt;
            GeckoResult<GeckoSession.PromptDelegate.PromptResponse> res = pendingFileResult;
            pendingFilePrompt = null;
            pendingFileResult = null;
            if (resultCode == RESULT_OK && data != null) {
                List<Uri> uris = new ArrayList<>();
                if (data.getClipData() != null) {
                    ClipData cd = data.getClipData();
                    for (int i = 0; i < cd.getItemCount(); i++) {
                        Uri u = cd.getItemAt(i).getUri();
                        if (u != null) uris.add(u);
                    }
                } else if (data.getData() != null) {
                    uris.add(data.getData());
                }
                if (uris.size() == 1) {
                    res.complete(prompt.confirm(this, uris.get(0)));
                } else if (uris.size() > 1) {
                    res.complete(prompt.confirm(this, uris.toArray(new Uri[0])));
                } else {
                    res.complete(prompt.dismiss());
                }
            } else {
                res.complete(prompt.dismiss());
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
            applyWebContainerLayout();
        });
    }

    private void applyWebContainerLayout() {
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT);
        if (geckoFullscreen) {
            lp.topMargin = 0;
            lp.bottomMargin = 0;
            webContainer.setLayoutParams(lp);
            webContainer.setVisibility(View.VISIBLE);
        } else {
            lp.topMargin = wvTopPx;
            lp.bottomMargin = wvBottomPx;
            webContainer.setLayoutParams(lp);
            webContainer.setVisibility(wvVisible ? View.VISIBLE : View.INVISIBLE);
        }
    }

    public void onCreateWebView(long tabId, boolean incognito, boolean desktop, String url) {
        main.post(() -> {
            ensureGeckoRuntime();
            GeckoSessionSettings settings = new GeckoSessionSettings.Builder()
                    .usePrivateMode(incognito)
                    .allowJavascript(settingJs)
                    .useTrackingProtection(true)
                    .suspendMediaWhenInactive(true)
                    .userAgentMode(desktop
                            ? GeckoSessionSettings.USER_AGENT_MODE_DESKTOP
                            : GeckoSessionSettings.USER_AGENT_MODE_MOBILE)
                    .viewportMode(desktop
                            ? GeckoSessionSettings.VIEWPORT_MODE_DESKTOP
                            : GeckoSessionSettings.VIEWPORT_MODE_MOBILE)
                    .build();

            GeckoSession session = new GeckoSession(settings);
            TabSession ts = new TabSession(tabId, session, incognito, desktop);
            configureSessionDelegates(ts);
            session.open(geckoRuntime);

            if (geckoExtension != null) {
                attachSessionExtensionDelegate(ts, geckoExtension);
            }

            tabSessions.put(tabId, ts);
            if (tabId == activeTabId) {
                attachActiveSession(ts);
            } else {
                session.setActive(false);
            }

            if (url != null && !url.isEmpty()) {
                ts.url = url;
                pageUrls.put(tabId, url);
                loadUrlInSession(session, url);
            }
        });
    }

    public void onAttachPopupWebView(long tabId, long popupToken, boolean incognito, boolean desktop) {
        main.post(() -> {
            TabSession ts = pendingPopups.remove(popupToken);
            if (ts == null || ts.closeRequested) {
                if (ts != null) {
                    try { ts.session.close(); } catch (Throwable ignored) {}
                }
                nativeCloseTab(tabId);
                return;
            }
            ts.tabId = tabId;
            ts.desktop = desktop;
            tabSessions.put(tabId, ts);
            if (tabId == activeTabId) {
                attachActiveSession(ts);
            }
            if (ts.url != null && !ts.url.isEmpty()) {
                pageUrls.put(tabId, ts.url);
                nativePageStarted(tabId, ts.url);
                maybeSniffMediaUrl(tabId, ts.url);
            }
            if (ts.pendingProgress >= 0) {
                int p = ts.pendingProgress;
                ts.pendingProgress = -1;
                nativePageProgress(tabId, p);
            }
            if (ts.title != null && !ts.title.isEmpty()) {
                nativePageTitle(tabId, ts.title);
            }
            if (ts.pendingPageStop) {
                ts.pendingPageStop = false;
                pushPageFinished(ts);
            }
        });
    }

    private void requestCloseTabSession(TabSession ts) {
        if (ts.closeRequested) return;
        ts.closeRequested = true;
        long tid = ts.tabId;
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
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) {
                attachActiveSession(ts);
            }
        });
    }

    private void attachActiveSession(TabSession ts) {
        if (geckoView == null || ts == null) return;
        GeckoSession cur = geckoView.getSession();
        if (cur != ts.session) {
            if (cur != null) {
                cur.setActive(false);
                if (geckoRuntime != null) {
                    geckoRuntime.getWebExtensionController().setTabActive(cur, false);
                }
            }
            // GeckoView hands off its display and input when attaching the new session.
            geckoView.setSession(ts.session);
        }
        ts.session.setActive(true);
        geckoView.postInvalidateOnAnimation();
        if (geckoRuntime != null) {
            geckoRuntime.getWebExtensionController().setTabActive(ts.session, true);
        }
    }

    public void onCloseWebView(long tabId) {
        main.post(() -> {
            clearWebMediaSessionIfOwned(tabId);
            TabSession ts = tabSessions.remove(tabId);
            pageUrls.remove(tabId);
            sniffedStreams.remove(tabId);
            if (ts != null) {
                if (geckoView != null && geckoView.getSession() == ts.session) {
                    geckoView.releaseSession();
                }
                if (ts.fullscreen) {
                    geckoFullscreen = false;
                    applyWebContainerLayout();
                    endPlayerSessionOrientation();
                }
                try { ts.session.close(); } catch (Throwable ignored) {}
            }
        });
    }

    public void onLoadUrl(long tabId, String url) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null && url != null) {
                ts.url = url;
                pageUrls.put(tabId, url);
                loadUrlInSession(ts.session, url);
            }
        });
    }

    private void loadUrlInSession(GeckoSession session, String url) {
        if (settingDnt) {
            Map<String, String> headers = new HashMap<>();
            headers.put("DNT", "1");
            session.load(new GeckoSession.Loader().uri(url).additionalHeaders(headers));
        } else {
            session.loadUri(url);
        }
    }

    public void onGoBack(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null && ts.canBack) ts.session.goBack();
        });
    }

    public void onGoForward(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null && ts.canForward) ts.session.goForward();
        });
    }

    public void onReload(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) ts.session.reload();
        });
    }

    public void onStopLoading(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) ts.session.stop();
        });
    }

    public void onSetDesktopMode(long tabId, boolean enabled) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) {
                ts.desktop = enabled;
                GeckoSessionSettings s = ts.session.getSettings();
                s.setUserAgentMode(enabled
                        ? GeckoSessionSettings.USER_AGENT_MODE_DESKTOP
                        : GeckoSessionSettings.USER_AGENT_MODE_MOBILE);
                s.setViewportMode(enabled
                        ? GeckoSessionSettings.VIEWPORT_MODE_DESKTOP
                        : GeckoSessionSettings.VIEWPORT_MODE_MOBILE);
                ts.session.reload();
            }
        });
    }

    public void onApplyWebSettings(boolean js, boolean thirdPartyCookies, boolean forceDark, boolean dnt) {
        main.post(() -> {
            settingJs = js;
            settingThirdPartyCookies = thirdPartyCookies;
            settingForceDark = forceDark;
            settingDnt = dnt;
            if (geckoRuntime != null) {
                GeckoRuntimeSettings rs = geckoRuntime.getSettings();
                rs.setJavaScriptEnabled(js);
                rs.setGlobalPrivacyControl(dnt);
                rs.setPreferredColorScheme(forceDark
                        ? GeckoRuntimeSettings.COLOR_SCHEME_DARK
                        : GeckoRuntimeSettings.COLOR_SCHEME_SYSTEM);
                rs.getContentBlocking().setCookieBehavior(thirdPartyCookies
                        ? ContentBlocking.CookieBehavior.ACCEPT_ALL
                        : ContentBlocking.CookieBehavior.ACCEPT_FIRST_PARTY_AND_ISOLATE_OTHERS);
            }
            for (TabSession ts : tabSessions.values()) {
                ts.session.getSettings().setAllowJavascript(js);
            }
        });
    }

    public void onCaptureTabThumb(long tabId) {
        main.post(() -> {
            if (tabId != activeTabId || geckoView == null
                    || geckoView.getWidth() <= 0 || geckoView.getHeight() <= 0) {
                return;
            }
            try {
                geckoView.capturePixels().accept(src -> {
                    if (src == null) return;
                    try {
                        Bitmap out = Bitmap.createBitmap(256, 256, Bitmap.Config.ARGB_8888);
                        Canvas c = new Canvas(out);
                        c.drawColor(Color.parseColor("#141414"));
                        int cropH = Math.min(src.getHeight(), src.getWidth());
                        Rect srcRect = new Rect(0, 0, src.getWidth(), Math.max(1, cropH));
                        Rect dstRect = new Rect(0, 0, 256, 256);
                        c.drawBitmap(src, srcRect, dstRect, null);
                        ByteBuffer buf = ByteBuffer.allocate(256 * 256 * 4);
                        out.copyPixelsToBuffer(buf);
                        out.recycle();
                        src.recycle();
                        nativeTabThumb(tabId, buf.array());
                    } catch (Throwable t) {
                        Log.w(TAG, "thumb scale failed", t);
                    }
                }, err -> Log.w(TAG, "capturePixels failed", err));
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
            TabSession ts = tabSessions.get(tabId);
            if (ts == null) return;
            SessionFinder finder = ts.session.getFinder();
            if (query == null || query.isEmpty()) {
                ts.lastFindQuery = "";
                finder.clear();
                nativeFindResults(0, 0);
            } else {
                ts.lastFindQuery = query;
                finder.setDisplayFlags(GeckoSession.FINDER_DISPLAY_HIGHLIGHT_ALL);
                finder.find(query, GeckoSession.FINDER_FIND_FORWARD).accept(r -> {
                    if (r != null) {
                        int cur = r.current > 0 ? r.current - 1 : 0;
                        nativeFindResults(cur, r.total);
                    }
                });
            }
        });
    }

    public void onFindNext(long tabId, boolean forward) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts == null || ts.lastFindQuery.isEmpty()) return;
            int flags = forward ? GeckoSession.FINDER_FIND_FORWARD : GeckoSession.FINDER_FIND_BACKWARDS;
            ts.session.getFinder().find(null, flags).accept(r -> {
                if (r != null) {
                    int cur = r.current > 0 ? r.current - 1 : 0;
                    nativeFindResults(cur, r.total);
                }
            });
        });
    }

    public void onClearFind(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) {
                ts.lastFindQuery = "";
                ts.session.getFinder().clear();
            }
        });
    }

    public void onStartElementPicker(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) postToContent(ts.contentPort, "startPicker", null, null);
        });
    }

    public void onPickerBigger(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) postToContent(ts.contentPort, "pickerBigger", null, null);
        });
    }

    public void onPickerSmaller(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) postToContent(ts.contentPort, "pickerSmaller", null, null);
        });
    }

    public void onPickerCommit(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null && ts.contentPort != null) {
                postToContent(ts.contentPort, "pickerCommit", null, null);
            } else {
                nativePickerCommitted("");
            }
        });
    }

    public void onStopElementPicker(long tabId) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null) postToContent(ts.contentPort, "stopPicker", null, null);
        });
    }

    public void onInjectHideCss(long tabId, String css) {
        main.post(() -> {
            TabSession ts = tabSessions.get(tabId);
            if (ts != null && css != null && !css.isEmpty()) {
                postToContent(ts.contentPort, "injectCss", "css", css);
            }
        });
    }

    public void onFetchSuggestions(String query, String engineUrl) {
        netPool.execute(() -> {
            try {
                String body = httpGetString(engineUrl, 4500);
                if (body != null) nativeSuggestionsLoaded(query, body);
            } catch (Throwable ignored) {}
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
            if (blobToken != 0) {
                if (!netPool.isShutdown()) {
                    netPool.execute(() -> saveBlobDownload(id, filename, blobResponses.remove(blobToken)));
                }
                return;
            }
            managedDownloads.enqueue(id, Uri.parse(urlStr), filename, mime,
                    GeckoSession.getDefaultUserAgent(), null);
        });
    }

    private void saveBlobDownload(long id, String filename, WebResponse response) {
        if (response == null || response.body == null) {
            nativeDownloadProgress(id, 0, 0, "", 2, "The page no longer provides this file. Open it again to retry.");
            return;
        }
        File destination = null;
        long done = 0;
        long total = 0;
        try (InputStream body = response.body) {
            if (response.statusCode >= 400) throw new IOException("HTTP " + response.statusCode);
            String contentLength = headerIgnoreCase(response.headers, "content-length");
            try {
                total = Math.max(0, Long.parseLong(contentLength.trim()));
            } catch (NumberFormatException ignored) {}
            File directory = getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
            if (directory == null) throw new IOException("Download storage is unavailable");
            String safe = ManagedDownloads.safeFilename(filename);
            File candidate = new File(directory, safe);
            int dot = safe.lastIndexOf('.');
            String stem = dot > 0 ? safe.substring(0, dot) : safe;
            String extension = dot > 0 ? safe.substring(dot) : "";
            for (int suffix = 1; !candidate.createNewFile(); suffix++) {
                candidate = new File(directory, stem + " (" + suffix + ")" + extension);
            }
            destination = candidate;
            try (FileOutputStream output = new FileOutputStream(destination)) {
                byte[] buffer = new byte[64 * 1024];
                long lastReport = 0;
                for (int count; (count = body.read(buffer)) != -1;) {
                    output.write(buffer, 0, count);
                    done += count;
                    long now = android.os.SystemClock.elapsedRealtime();
                    if (now - lastReport >= 200) {
                        nativeDownloadProgress(id, done, total, "", 0, "");
                        lastReport = now;
                    }
                }
            }
            if (total > 0 && done != total) throw new IOException("The download ended before the file was complete");
        } catch (IOException | RuntimeException e) {
            if (destination != null && !destination.delete()) Log.w(TAG, "Could not remove incomplete blob download");
            nativeDownloadProgress(id, done, total, "", 2, nonNull(e.getMessage()));
            return;
        }
        nativeDownloadProgress(id, done, done, destination.getAbsolutePath(), 1, "");
    }

    private static void closeDownloadResponse(WebResponse response) {
        if (response.body == null) return;
        try {
            response.body.close();
        } catch (IOException e) {
            Log.w(TAG, "Could not close download response", e);
        }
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
            if (geckoRuntime == null) return;
            long flags = 0L;
            if (cache) flags |= StorageController.ClearFlags.ALL_CACHES;
            if (cookies) flags |= StorageController.ClearFlags.COOKIES | StorageController.ClearFlags.SITE_DATA;
            if (flags != 0L) {
                geckoRuntime.getStorageController().clearData(flags);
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

    public void onExitApp() {
        main.post(this::finish);
    }

    // --- BitTorrent, yt-dlp, and Embedded Video Player ---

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
            TabSession active = tabSessions.get(activeTabId);
            if (active != null) active.session.setActive(false);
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
            TabSession active = tabSessions.get(activeTabId);
            if (active != null) active.session.setActive(true);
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
            TabSession ts = tabSessions.get(tabId);
            if (ts != null && cmdJson != null) {
                try {
                    JSONObject payload = new JSONObject(cmdJson);
                    postToContent(ts.contentPort, "videoCmd", "payload", payload);
                } catch (Throwable ignored) {}
            }
        });
    }

    private void sendActiveVideoCmd(String cmdJson) {
        long tid = activeVideoTabId >= 0 ? activeVideoTabId : activeTabId;
        if (tid >= 0) onVideoCmd(tid, cmdJson);
    }

    // --- GeckoSession Delegates ---

    private void configureSessionDelegates(TabSession ts) {
        GeckoSession session = ts.session;

        session.setNavigationDelegate(new GeckoSession.NavigationDelegate() {
            @Override
            public void onLocationChange(GeckoSession s, String url,
                                         List<GeckoSession.PermissionDelegate.ContentPermission> perms,
                                         Boolean hasUserGesture) {
                String u = nonNull(url);
                ts.url = u;
                long tid = ts.tabId;
                if (tid > 0) pageUrls.put(tid, u);
            }

            @Override
            public void onCanGoBack(GeckoSession s, boolean canGoBack) {
                ts.canBack = canGoBack;
            }

            @Override
            public void onCanGoForward(GeckoSession s, boolean canGoForward) {
                ts.canForward = canGoForward;
            }

            @Override
            public GeckoResult<AllowOrDeny> onLoadRequest(GeckoSession s, LoadRequest req) {
                if (req == null || req.uri == null) return GeckoResult.allow();
                long tid = ts.tabId > 0 ? ts.tabId : ts.parentTabId;
                String uriStr = req.uri;
                Uri u = Uri.parse(uriStr);
                String scheme = u.getScheme() != null ? u.getScheme().toLowerCase(Locale.ROOT) : "";
                if (scheme.equals("magnet")) {
                    nativeNewIntentUrl(uriStr);
                    if (ts.isPopup && !ts.hasCommittedPage) requestCloseTabSession(ts);
                    return GeckoResult.deny();
                }
                if (scheme.equals("http") || scheme.equals("https")) {
                    String from;
                    if (ts.isPopup && !ts.checkedInitialBlock) {
                        ts.checkedInitialBlock = true;
                        from = ts.openerUrl;
                    } else {
                        from = tid > 0 ? pageUrls.getOrDefault(tid, "") : ts.openerUrl;
                    }
                    if (tid > 0 && nativeShouldBlockPage(tid, uriStr, from)) {
                        nativeToast("Blocked ad redirect");
                        if (ts.isPopup && !ts.hasCommittedPage) requestCloseTabSession(ts);
                        return GeckoResult.deny();
                    }
                    return GeckoResult.allow();
                }
                if (scheme.equals("about") || scheme.equals("data") || scheme.equals("blob")
                        || scheme.equals("javascript") || scheme.equals("file")
                        || scheme.equals("resource") || scheme.equals("moz-extension")) {
                    return GeckoResult.allow();
                }
                // External schemes (mailto:, tel:, intent://, etc.)
                try {
                    Intent ext = scheme.equals("intent")
                            ? Intent.parseUri(uriStr, Intent.URI_INTENT_SCHEME)
                            : new Intent(Intent.ACTION_VIEW, u);
                    ext.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(ext);
                    if (ts.isPopup && !ts.hasCommittedPage) requestCloseTabSession(ts);
                } catch (Throwable ignored) {}
                return GeckoResult.deny();
            }

            @Override
            public GeckoResult<GeckoSession> onNewSession(GeckoSession s, String uri) {
                long parentId = ts.tabId > 0 ? ts.tabId : activeTabId;
                String from = parentId > 0 ? pageUrls.getOrDefault(parentId, "") : "";
                if (uri != null && (uri.startsWith("http://") || uri.startsWith("https://"))) {
                    if (parentId > 0 && nativeShouldBlockPage(parentId, uri, from)) {
                        nativeToast("Blocked ad popup");
                        return GeckoResult.fromValue(null);
                    }
                }
                // Return a live unopened GeckoSession so Gecko preserves window.opener,
                // postMessage(), BroadcastChannel, and window.close() for OAuth/SSO popups!
                ensureGeckoRuntime();
                GeckoSessionSettings popupSettings = new GeckoSessionSettings.Builder()
                        .usePrivateMode(ts.incognito)
                        .allowJavascript(settingJs)
                        .useTrackingProtection(true)
                        .suspendMediaWhenInactive(true)
                        .userAgentMode(ts.desktop
                                ? GeckoSessionSettings.USER_AGENT_MODE_DESKTOP
                                : GeckoSessionSettings.USER_AGENT_MODE_MOBILE)
                        .viewportMode(ts.desktop
                                ? GeckoSessionSettings.VIEWPORT_MODE_DESKTOP
                                : GeckoSessionSettings.VIEWPORT_MODE_MOBILE)
                        .build();
                GeckoSession popupSession = new GeckoSession(popupSettings);
                TabSession childTs = new TabSession(-1L, parentId, true, popupSession, ts.incognito, ts.desktop, from);
                configureSessionDelegates(childTs);
                if (geckoExtension != null) {
                    attachSessionExtensionDelegate(childTs, geckoExtension);
                }
                long token = nextPopupToken++;
                pendingPopups.put(token, childTs);
                nativeOpenPopupTab(parentId, token);
                return GeckoResult.fromValue(popupSession);
            }
        });

        session.setProgressDelegate(new GeckoSession.ProgressDelegate() {
            @Override
            public void onPageStart(GeckoSession s, String url) {
                String u = nonNull(url);
                if (ts.isPopup && !ts.checkedInitialBlock
                        && (u.startsWith("http://") || u.startsWith("https://"))) {
                    ts.checkedInitialBlock = true;
                    long checkId = ts.tabId > 0 ? ts.tabId : ts.parentTabId;
                    if (checkId > 0 && nativeShouldBlockPage(checkId, u, ts.openerUrl)) {
                        s.stop();
                        nativeToast("Blocked ad popup");
                        requestCloseTabSession(ts);
                        return;
                    }
                }
                if (!u.isEmpty() && !u.equals("about:blank")) {
                    ts.hasCommittedPage = true;
                }
                ts.url = u;
                long tid = ts.tabId;
                if (tid > 0) {
                    pageUrls.put(tid, u);
                    sniffedStreams.remove(tid);
                    clearWebMediaSessionIfOwned(tid);
                    nativePageStarted(tid, u);
                    maybeSniffMediaUrl(tid, u);
                }
            }

            @Override
            public void onProgressChange(GeckoSession s, int progress) {
                long tid = ts.tabId;
                if (tid > 0) nativePageProgress(tid, progress);
                else ts.pendingProgress = progress;
            }

            @Override
            public void onSecurityChange(GeckoSession s, SecurityInformation sec) {
                ts.security = sec;
                if (sec != null && sec.certificate != null && ts.url != null && !ts.url.isEmpty() && ts.tabId > 0) {
                    pushPageFinished(ts);
                }
            }

            @Override
            public void onPageStop(GeckoSession s, boolean success) {
                if (ts.tabId > 0) {
                    pushPageFinished(ts);
                } else {
                    ts.pendingPageStop = true;
                }
                String hideCss = nativeHideCss(ts.url);
                if (hideCss != null && !hideCss.isEmpty() && ts.contentPort != null) {
                    postToContent(ts.contentPort, "injectCss", "css", hideCss);
                }
            }
        });

        session.setContentDelegate(new GeckoSession.ContentDelegate() {
            @Override
            public void onTitleChange(GeckoSession s, String title) {
                ts.title = nonNull(title);
                long tid = ts.tabId;
                if (tid > 0) nativePageTitle(tid, ts.title);
            }

            @Override
            public void onCloseRequest(GeckoSession s) {
                requestCloseTabSession(ts);
            }

            @Override
            public void onContextMenu(GeckoSession s, int screenX, int screenY, ContextElement element) {
                if (element == null) return;
                if (element.linkUri != null && !element.linkUri.isEmpty()) {
                    nativeLongPressLink(element.linkUri, false);
                } else if (element.type == ContextElement.TYPE_IMAGE
                        && element.srcUri != null && !element.srcUri.isEmpty()) {
                    nativeLongPressLink(element.srcUri, true);
                }
            }

            @Override
            public void onExternalResponse(GeckoSession s, WebResponse response) {
                if (response == null || response.uri == null) return;
                String mime = headerIgnoreCase(response.headers, "content-type");
                if (mime.contains(";")) mime = mime.substring(0, mime.indexOf(';')).trim();
                String disp = headerIgnoreCase(response.headers, "content-disposition");
                String name = guessFileName(response.uri, disp, mime);
                long blobToken = 0;
                if (response.uri.startsWith("blob:")) {
                    blobToken = nextBlobToken++;
                    blobResponses.put(blobToken, response);
                } else {
                    closeDownloadResponse(response);
                }
                nativeDownloadRequested(response.uri, name, mime, blobToken);
            }

            @Override
            public void onFullScreen(GeckoSession s, boolean fullScreen) {
                if (fullScreen) {
                    long tid = ts.tabId > 0 ? ts.tabId : activeTabId;
                    ts.fullscreen = true;
                    geckoFullscreen = true;
                    activeVideoTabId = tid;
                    beginPlayerSessionOrientation();
                    getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                    setImmersiveFullscreen(true);
                    applyWebContainerLayout();
                    nativeWebFullscreenEntered(tid, ts.title, currentDeviceBrightness(), currentDeviceVolume());
                    Runnable coverAndState = () -> {
                        if (ts.fullscreen && ts.contentPort != null) {
                            try {
                                postToContent(ts.contentPort, "videoCmd", "payload", new JSONObject("{\"cmd\":\"coverFs\"}"));
                                postToContent(ts.contentPort, "videoCmd", "payload", new JSONObject("{\"cmd\":\"state\"}"));
                            } catch (Throwable ignored) {}
                        }
                    };
                    coverAndState.run();
                    main.postDelayed(coverAndState, 260);
                } else {
                    cleanupGeckoFullscreen(ts, true);
                }
            }

            @Override
            public void onCrash(GeckoSession s) {
                Log.e(TAG, "GeckoSession content process crashed for tab " + ts.tabId);
                nativeToast("Page crashed — reloading");
                s.reload();
            }
        });

        session.setPromptDelegate(new GeckoSession.PromptDelegate() {
            @Override
            public GeckoResult<PromptResponse> onFilePrompt(GeckoSession s, FilePrompt prompt) {
                if (pendingFileResult != null && pendingFilePrompt != null) {
                    pendingFileResult.complete(pendingFilePrompt.dismiss());
                }
                GeckoResult<PromptResponse> res = new GeckoResult<>();
                pendingFilePrompt = prompt;
                pendingFileResult = res;
                try {
                    Intent i = new Intent(Intent.ACTION_GET_CONTENT);
                    i.addCategory(Intent.CATEGORY_OPENABLE);
                    i.setType("*/*");
                    if (prompt.mimeTypes != null && prompt.mimeTypes.length > 0) {
                        i.putExtra(Intent.EXTRA_MIME_TYPES, prompt.mimeTypes);
                    }
                    if (prompt.type == FilePrompt.Type.MULTIPLE) {
                        i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                    }
                    startActivityForResult(Intent.createChooser(i, "Select file"), REQ_FILE_CHOOSER);
                } catch (Throwable t) {
                    pendingFilePrompt = null;
                    pendingFileResult = null;
                    res.complete(prompt.dismiss());
                }
                return res;
            }
        });

        session.setMediaSessionDelegate(new MediaSession.Delegate() {
            @Override
            public void onActivated(GeckoSession s, MediaSession ms) {
                ts.mediaSession = ms;
            }

            @Override
            public void onDeactivated(GeckoSession s, MediaSession ms) {
                if (ts.mediaSession == ms) ts.mediaSession = null;
            }
        });
    }

    private void pushPageFinished(TabSession ts) {
        String u = ts.url != null ? ts.url : "";
        String host = extractHost(u);
        boolean isHttps = u.startsWith("https://")
                || (ts.security != null && ts.security.isSecure);
        String toCn = "", toO = "", byCn = "", byO = "", fromD = "", untilD = "";
        if (ts.security != null && ts.security.certificate != null) {
            X509Certificate cert = ts.security.certificate;
            try {
                String subj = cert.getSubjectX500Principal().getName();
                String iss = cert.getIssuerX500Principal().getName();
                toCn = parseDnField(subj, "CN");
                toO = parseDnField(subj, "O");
                byCn = parseDnField(iss, "CN");
                byO = parseDnField(iss, "O");
                SimpleDateFormat fmt = new SimpleDateFormat("yyyy-MM-dd", Locale.US);
                Date d1 = cert.getNotBefore();
                Date d2 = cert.getNotAfter();
                if (d1 != null) fromD = fmt.format(d1);
                if (d2 != null) untilD = fmt.format(d2);
            } catch (Throwable ignored) {}
        }
        nativePageFinished(ts.tabId, u, ts.title, ts.canBack, ts.canForward,
                host, isHttps, toCn, toO, byCn, byO, fromD, untilD);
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
        if (low.contains("preview") || low.contains("thumb") || low.contains("sprite") || low.contains("teaser")) return;
        String existing = sniffedStreams.get(tabId);
        if (existing != null && existing.toLowerCase(Locale.ROOT).contains(".m3u8")) {
            return;
        }
        if (isHls || existing == null) {
            sniffedStreams.put(tabId, reqUrl);
            nativeSniffedStream(tabId, reqUrl);
        }
    }

    private static String extractHost(String url) {
        if (url == null || url.isEmpty()) return "";
        try {
            Uri u = Uri.parse(url);
            return u.getHost() != null ? u.getHost() : "";
        } catch (Throwable ignored) {
            return "";
        }
    }

    private static String parseDnField(String dn, String key) {
        if (dn == null) return "";
        Matcher m = Pattern.compile("(?:^|,)\\s*" + key + "=([^,]+)").matcher(dn);
        return m.find() ? m.group(1).trim() : "";
    }

    private static String headerIgnoreCase(Map<String, String> headers, String name) {
        if (headers == null || name == null) return "";
        for (Map.Entry<String, String> e : headers.entrySet()) {
            if (e.getKey() != null && e.getKey().equalsIgnoreCase(name)) {
                return e.getValue() != null ? e.getValue() : "";
            }
        }
        return "";
    }

    private static String guessFileName(String url, String contentDisposition, String mime) {
        if (contentDisposition != null && !contentDisposition.isEmpty()) {
            Matcher m = Pattern.compile("filename\\*?=(?:UTF-8''|\"?)([^\";]+)", Pattern.CASE_INSENSITIVE)
                    .matcher(contentDisposition);
            if (m.find()) {
                try {
                    String f = URLDecoder.decode(m.group(1).trim(), "UTF-8");
                    if (!f.isEmpty()) return f;
                } catch (Throwable ignored) {}
            }
        }
        try {
            String path = Uri.parse(url).getLastPathSegment();
            if (path != null && !path.isEmpty() && !path.equals("/")) {
                return path;
            }
        } catch (Throwable ignored) {}
        if (mime != null && mime.contains("/")) {
            String sub = mime.substring(mime.indexOf('/') + 1).replaceAll("[^a-zA-Z0-9]", "");
            if (!sub.isEmpty()) return "download." + sub;
        }
        return "download.bin";
    }

    private static String httpGetString(String urlStr, int timeoutMs) throws Exception {
        HttpURLConnection conn = (HttpURLConnection) new URL(urlStr).openConnection();
        conn.setConnectTimeout(timeoutMs);
        conn.setReadTimeout(timeoutMs);
        conn.setInstanceFollowRedirects(true);
        conn.setRequestProperty("User-Agent", "HoloBrowser/2.1 Gecko");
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
