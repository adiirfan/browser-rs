package dev.jellyholo.browser;

import android.content.Context;
import android.media.MediaScannerConnection;
import android.os.Environment;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/**
 * Pure-Java lazy runtime for the shipped Python + QuickJS + yt-dlp bundle.
 * Unpacks on first video download request (zero startup cost).
 */
public final class YtDlpHelper {
    private static final String TAG = "HoloYtDlp";
    private static final Object LOCK = new Object();
    private static final Pattern PCT_RE = Pattern.compile("\\[download\\]\\s+([0-9]+(?:\\.[0-9]+)?)%");
    private static final Pattern DEST_RE = Pattern.compile("\\[(?:download|Merger)\\] (?:Destination:|Merging formats into) \"?(.+?)\"?$");

    private final Context app;
    private final File root;
    private final File prefix;
    private final File certs;
    private final File marker;
    private final File home;
    private final File cache;
    private final File libs;
    private final File ytdlpFile;
    private final File appDir;

    public interface ProgressCallback {
        void onProgress(long doneBytes, long totalBytes, String path, int statusCode, String error);
    }

    public static final class FormatResult {
        public final String title;
        public final String formatsJson;
        public final String error;

        public FormatResult(String title, String formatsJson, String error) {
            this.title = title;
            this.formatsJson = formatsJson;
            this.error = error;
        }
    }

    public YtDlpHelper(Context context) {
        this.app = context.getApplicationContext();
        this.root = new File(app.getFilesDir(), "ytdlp");
        this.prefix = new File(root, "prefix");
        this.certs = new File(root, "cacert.pem");
        this.marker = new File(root, "marker_v21");
        this.home = new File(root, "home");
        this.cache = new File(app.getCacheDir(), "ytdlp-cache");
        this.libs = new File(app.getApplicationInfo().nativeLibraryDir);
        this.ytdlpFile = new File(root, "yt-dlp");
        this.appDir = new File(root, "ytdlp_unpacked");
    }

    public boolean prepare() {
        synchronized (LOCK) {
            try {
                if (!marker.exists() || !new File(prefix, "lib").isDirectory()) {
                    deleteRec(prefix);
                    prefix.mkdirs();
                    try (InputStream in = app.getAssets().open("ytdlp/python.zip")) {
                        unzip(in, prefix);
                    }
                    writeCerts();
                    try (FileOutputStream out = new FileOutputStream(marker)) {
                        out.write("ok".getBytes(StandardCharsets.UTF_8));
                    }
                }
                if (!ytdlpFile.exists()) {
                    root.mkdirs();
                    File tmp = new File(root, "yt-dlp.tmp");
                    try (InputStream in = app.getAssets().open("ytdlp/yt-dlp");
                         FileOutputStream out = new FileOutputStream(tmp)) {
                        byte[] buf = new byte[16384];
                        int n;
                        while ((n = in.read(buf)) != -1) out.write(buf, 0, n);
                    }
                    tmp.renameTo(ytdlpFile);
                }
                home.mkdirs();
                cache.mkdirs();
                // Unpack yt-dlp once via Python so repeat runs skip zip re-compilation
                if (!new File(appDir, "__main__.py").exists() && new File(libs, "libytpython.so").exists()) {
                    File tmpDir = new File(root, "ytdlp_unpacked.tmp");
                    deleteRec(tmpDir);
                    ProcessBuilder upb = python(Arrays.asList(
                            "-c",
                            "import sys,zipfile;zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])",
                            ytdlpFile.getPath(),
                            tmpDir.getPath()));
                    Process up = upb.start();
                    up.getOutputStream().close();
                    up.waitFor();
                    if (new File(tmpDir, "__main__.py").exists()) {
                        deleteRec(appDir);
                        tmpDir.renameTo(appDir);
                    } else {
                        deleteRec(tmpDir);
                    }
                }
                return new File(libs, "libytpython.so").exists();
            } catch (Throwable t) {
                Log.w(TAG, "prepare failed", t);
                return false;
            }
        }
    }

    private ProcessBuilder python(List<String> args) {
        List<String> full = new ArrayList<>();
        full.add(new File(libs, "libytpython.so").getPath());
        full.addAll(args);
        ProcessBuilder pb = new ProcessBuilder(full);
        Map<String, String> env = pb.environment();
        env.put("PYTHONHOME", prefix.getPath());
        env.put("LD_LIBRARY_PATH", new File(prefix, "lib").getPath());
        env.put("HOME", home.getPath());
        env.put("XDG_CACHE_HOME", cache.getPath());
        env.put("SSL_CERT_FILE", certs.getPath());
        pb.directory(home);
        return pb;
    }

    private ProcessBuilder command(List<String> args) {
        List<String> full = new ArrayList<>();
        File script = new File(appDir, "__main__.py").exists() ? appDir : ytdlpFile;
        full.add(script.getPath());
        full.add("--js-runtimes");
        full.add("quickjs:" + new File(libs, "libqjs.so").getPath());
        full.addAll(args);
        return python(full);
    }

    public static final class StreamResult {
        public final String title;
        public final String streamUrl;
        public final String error;

        public StreamResult(String title, String streamUrl, String error) {
            this.title = title;
            this.streamUrl = streamUrl;
            this.error = error;
        }
    }

    public StreamResult resolveStreamUrl(String pageUrl) {
        if (!prepare()) {
            return new StreamResult("", "", "yt-dlp runtime unavailable");
        }
        try {
            ProcessBuilder pb = command(Arrays.asList(
                    "--no-playlist", "--no-warnings",
                    "-f", "best[ext=mp4][acodec!=none][vcodec!=none]/best[ext=mp4]/best",
                    "--print", "title", "--print", "urls", pageUrl));
            Process p = pb.start();
            p.getOutputStream().close();
            StringBuilder out = new StringBuilder();
            StringBuilder err = new StringBuilder();
            Thread tErr = new Thread(() -> readAll(p.getErrorStream(), err));
            tErr.start();
            readAll(p.getInputStream(), out);
            tErr.join(2000);
            int code = p.waitFor();
            if (code != 0 || out.length() == 0) {
                String msg = err.toString().trim();
                if (msg.length() > 140) msg = msg.substring(msg.length() - 140);
                return new StreamResult("", "", msg.isEmpty() ? "No playable video found" : msg);
            }
            String[] lines = out.toString().trim().split("\\r?\\n");
            String title = lines.length >= 1 ? lines[0].trim() : "";
            String url = "";
            for (int i = 1; i < lines.length; i++) {
                String l = lines[i].trim();
                if (l.startsWith("http://") || l.startsWith("https://")) {
                    url = l;
                    break;
                }
            }
            if (url.isEmpty()) {
                return new StreamResult(title, "", "Could not extract a direct playable stream URL");
            }
            return new StreamResult(title, url, "");
        } catch (Throwable t) {
            return new StreamResult("", "", t.getMessage() != null ? t.getMessage() : "yt-dlp stream resolve failed");
        }
    }

    public FormatResult fetchFormats(String pageUrl) {
        if (!prepare()) {
            return new FormatResult("", "[]", "yt-dlp runtime unavailable");
        }
        try {
            ProcessBuilder pb = command(Arrays.asList(
                    "--no-playlist", "--no-warnings", "-J", pageUrl));
            Process p = pb.start();
            p.getOutputStream().close();
            StringBuilder out = new StringBuilder();
            StringBuilder err = new StringBuilder();
            Thread tErr = new Thread(() -> readAll(p.getErrorStream(), err));
            tErr.start();
            readAll(p.getInputStream(), out);
            tErr.join(2000);
            int code = p.waitFor();
            if (code != 0 || out.length() == 0) {
                String msg = err.toString().trim();
                if (msg.length() > 140) msg = msg.substring(msg.length() - 140);
                return new FormatResult("", "[]", msg.isEmpty() ? "No downloadable video found" : msg);
            }
            JSONObject info = new JSONObject(out.toString());
            String title = info.optString("title", "Video");
            JSONArray outFormats = new JSONArray();
            outFormats.put(fmtObj("Best Video (MP4)", "best[ext=mp4]/best", "Single-file compatible stream"));
            outFormats.put(fmtObj("1080p HD", "best[height<=1080][ext=mp4]/best[height<=1080]", "Up to 1080p"));
            outFormats.put(fmtObj("720p HD", "best[height<=720][ext=mp4]/best[height<=720]", "Balanced quality & size"));
            outFormats.put(fmtObj("480p SD", "best[height<=480][ext=mp4]/best[height<=480]", "Fast mobile download"));
            outFormats.put(fmtObj("Audio Only (M4A)", "bestaudio[ext=m4a]/bestaudio", "Audio track only"));
            return new FormatResult(title, outFormats.toString(), "");
        } catch (Throwable t) {
            return new FormatResult("", "[]", t.getMessage() != null ? t.getMessage() : "yt-dlp failed");
        }
    }

    public void downloadVideo(String pageUrl, String selector, String title, ProgressCallback cb) {
        if (!prepare()) {
            cb.onProgress(0, 0, "", 2, "yt-dlp runtime unavailable");
            return;
        }
        try {
            File dlDir = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
            if (!dlDir.exists()) dlDir.mkdirs();
            String safeTitle = title.replaceAll("[/\\\\:*?\"<>|]", "_").trim();
            if (safeTitle.isEmpty()) safeTitle = "video";
            if (safeTitle.length() > 70) safeTitle = safeTitle.substring(0, 70);
            String tmpl = new File(dlDir, safeTitle + ".%(ext)s").getAbsolutePath();

            ProcessBuilder pb = command(Arrays.asList(
                    "--no-playlist", "--newline", "--no-warnings",
                    "-f", selector, "-o", tmpl, pageUrl));
            pb.redirectErrorStream(true);
            Process p = pb.start();
            p.getOutputStream().close();

            String destPath = "";
            String lastLine = "";
            try (BufferedReader br = new BufferedReader(new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8))) {
                String line;
                while ((line = br.readLine()) != null) {
                    lastLine = line;
                    Matcher dm = DEST_RE.matcher(line);
                    if (dm.find()) {
                        destPath = dm.group(1).trim();
                    }
                    Matcher pm = PCT_RE.matcher(line);
                    if (pm.find()) {
                        try {
                            float pct = Float.parseFloat(pm.group(1));
                            cb.onProgress((long) (pct * 1000), 100000L, destPath, 0, "");
                        } catch (Throwable ignored) {}
                    }
                }
            }
            int code = p.waitFor();
            if (code == 0) {
                long sz = 0;
                if (!destPath.isEmpty()) {
                    File f = new File(destPath);
                    if (f.exists()) {
                        sz = f.length();
                        MediaScannerConnection.scanFile(app, new String[]{destPath}, null, null);
                    }
                }
                cb.onProgress(sz, sz, destPath, 1, "");
            } else {
                cb.onProgress(0, 0, "", 2, lastLine.isEmpty() ? "yt-dlp exit " + code : lastLine);
            }
        } catch (Throwable t) {
            cb.onProgress(0, 0, "", 2, t.getMessage() != null ? t.getMessage() : "yt-dlp error");
        }
    }

    private static JSONObject fmtObj(String label, String selector, String detail) throws Exception {
        JSONObject o = new JSONObject();
        o.put("label", label);
        o.put("selector", selector);
        o.put("detail", detail);
        return o;
    }

    private static void readAll(InputStream in, StringBuilder sb) {
        try (BufferedReader br = new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8))) {
            char[] buf = new char[4096];
            int n;
            while ((n = br.read(buf)) != -1) sb.append(buf, 0, n);
        } catch (Throwable ignored) {}
    }

    private void writeCerts() {
        File[] dirs = new File[]{
                new File("/apex/com.android.conscrypt/cacerts"),
                new File("/system/etc/security/cacerts")
        };
        File srcDir = null;
        for (File d : dirs) {
            if (d.isDirectory()) { srcDir = d; break; }
        }
        if (srcDir == null) return;
        File[] files = srcDir.listFiles();
        if (files == null) return;
        try (OutputStreamWriter w = new OutputStreamWriter(new FileOutputStream(certs), StandardCharsets.UTF_8)) {
            for (File f : files) {
                if (!f.isFile()) continue;
                try (BufferedReader br = new BufferedReader(new InputStreamReader(new java.io.FileInputStream(f), StandardCharsets.UTF_8))) {
                    String line;
                    while ((line = br.readLine()) != null) {
                        w.write(line);
                        w.write('\n');
                    }
                } catch (Throwable ignored) {}
            }
        } catch (Throwable ignored) {}
    }

    private static void unzip(InputStream in, File into) throws Exception {
        String base = into.getCanonicalPath() + File.separator;
        try (ZipInputStream zip = new ZipInputStream(in)) {
            ZipEntry e;
            byte[] buf = new byte[16384];
            while ((e = zip.getNextEntry()) != null) {
                File f = new File(into, e.getName());
                if (!f.getCanonicalPath().startsWith(base)) continue;
                if (e.isDirectory()) {
                    f.mkdirs();
                } else {
                    File parent = f.getParentFile();
                    if (parent != null) parent.mkdirs();
                    try (FileOutputStream out = new FileOutputStream(f)) {
                        int n;
                        while ((n = zip.read(buf)) != -1) out.write(buf, 0, n);
                    }
                }
            }
        }
    }

    private static void deleteRec(File f) {
        if (f == null || !f.exists()) return;
        if (f.isDirectory()) {
            File[] kids = f.listFiles();
            if (kids != null) for (File k : kids) deleteRec(k);
        }
        f.delete();
    }
}
