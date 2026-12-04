package dev.jellyholo.browser;

import android.os.Handler;
import android.os.SystemClock;
import android.util.Base64;
import android.util.Log;
import android.webkit.WebView;

import androidx.webkit.WebViewCompat;
import androidx.webkit.WebViewFeature;

import org.json.JSONArray;
import org.json.JSONObject;
import org.json.JSONTokener;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.Collections;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;

/** Reads a browser-local blob from its creating page without exposing a JavaScript bridge. */
final class WebViewBlobDownload {
    private static final int CHUNK_BYTES = 64 * 1024;
    private static final int TIMEOUT_MS = 30_000;

    private WebViewBlobDownload() {}

    // Pages can revoke an object URL immediately after clicking a download link.
    static void captureBeforeRevocation(WebView view) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return;
        WebViewCompat.addDocumentStartJavaScript(view,
                "(function(){var pending=new Map();window.__jellyPendingBlobs=pending;"
                + "document.addEventListener('click',function(e){"
                + "var a=e.composedPath().find(function(n){return n instanceof HTMLAnchorElement;});"
                + "if(!a||!a.hasAttribute('download')||!a.href.startsWith('blob:'))return;"
                + "var url=a.href;if(pending.has(url))return;"
                + "var blob=fetch(url).then(function(r){return r.ok?r.blob():null;}).catch(function(){return null;});"
                + "pending.set(url,blob);setTimeout(function(){if(pending.get(url)===blob)pending.delete(url);},30000);"
                + "},true);})()",
                Collections.singleton("*"));
    }

    static void save(WebView view, Handler main, String url, String filename, File directory,
                     long id, ManagedDownloads.Listener listener) {
        String key = JSONObject.quote("__jelly_blob_" + UUID.randomUUID());
        String state = "window[" + key + "]";
        File destination = null;
        long done = 0;
        long total = 0;
        try {
            evaluate(view, main, "(function(url){var t=" + state + "={};"
                    + "var pending=window.__jellyPendingBlobs;"
                    + "var blob=pending instanceof Map?pending.get(url):null;"
                    + "if(blob)pending.delete(url);"
                    + "(blob||fetch(url).then(function(r){return r.ok?r.blob():null;}))"
                    + ".then(function(b){if(!b){t.failed=true;return;}t.blob=b;t.size=b.size;},"
                    + "function(){t.failed=true;});})(" + JSONObject.quote(url) + ")");
            JSONArray metadata = awaitValue(view, main, state, "t.blob ? [t.size] : null");
            total = metadata.getLong(0);
            if (total < 0) throw new IOException("Invalid blob size");
            destination = reserveFile(directory, ManagedDownloads.safeFilename(filename));

            try (FileOutputStream output = new FileOutputStream(destination)) {
                long lastReport = 0;
                while (done < total) {
                    int size = (int) Math.min(CHUNK_BYTES, total - done);
                    String prepare = "delete t.chunk;var reader=new FileReader();"
                            + "reader.onload=function(){t.chunk=reader.result.split(',',2)[1];};"
                            + "reader.onerror=reader.onabort=function(){t.failed=true;};"
                            + "reader.readAsDataURL(t.blob.slice(" + done + "," + (done + size) + "));";
                    evaluate(view, main, "(function(t){if(t){" + prepare + "}})(" + state + ")");
                    JSONArray result = awaitValue(view, main, state,
                            "typeof t.chunk === 'string' ? [t.chunk] : null");
                    String encoded = result.getString(0);
                    if (encoded.length() > 4 * ((size + 2) / 3)) throw new IOException("Invalid blob chunk");
                    byte[] bytes = Base64.decode(encoded, Base64.DEFAULT);
                    if (bytes.length != size) throw new IOException("Incomplete blob chunk");
                    output.write(bytes);
                    done += size;
                    long now = SystemClock.elapsedRealtime();
                    if (now - lastReport >= 200) {
                        listener.update(id, done, total, "", 0, "");
                        lastReport = now;
                    }
                }
            }
            listener.update(id, done, total, destination.getAbsolutePath(), 1, "");
        } catch (Exception e) {
            if (destination != null && !destination.delete()) {
                Log.w("HoloBrowser", "Could not remove incomplete blob download");
            }
            if (e instanceof InterruptedException) Thread.currentThread().interrupt();
            listener.update(id, done, total, "", 2, "Could not read the file from its page. Keep the tab open and retry.");
        } finally {
            main.post(() -> {
                try {
                    view.evaluateJavascript("delete " + state, null);
                } catch (RuntimeException ignored) {}
            });
        }
    }

    private static JSONArray awaitValue(WebView view, Handler main, String state, String expression)
            throws Exception {
        String script = "(function(t){if(!t||t.failed)return 'unavailable';"
                + "var v=" + expression + ";return v===null?'pending':JSON.stringify(v);})(" + state + ")";
        long deadline = SystemClock.elapsedRealtime() + TIMEOUT_MS;
        while (SystemClock.elapsedRealtime() < deadline) {
            Object result = new JSONTokener(evaluate(view, main, script)).nextValue();
            if ("pending".equals(result)) {
                Thread.sleep(25);
            } else if (result instanceof String && !"unavailable".equals(result)) {
                return new JSONArray((String) result);
            } else {
                throw new IOException("Blob is unavailable in this page");
            }
        }
        throw new IOException("Timed out waiting for the page");
    }

    private static String evaluate(WebView view, Handler main, String script) throws Exception {
        CompletableFuture<String> result = new CompletableFuture<>();
        if (!main.post(() -> {
            try {
                view.evaluateJavascript(script, result::complete);
            } catch (RuntimeException e) {
                result.completeExceptionally(e);
            }
        })) throw new IOException("Browser is closing");
        return result.get(TIMEOUT_MS, TimeUnit.MILLISECONDS);
    }

    private static File reserveFile(File directory, String name) throws IOException {
        int dot = name.lastIndexOf('.');
        String stem = dot > 0 ? name.substring(0, dot) : name;
        String extension = dot > 0 ? name.substring(dot) : "";
        File candidate = new File(directory, name);
        for (int suffix = 1; !candidate.createNewFile(); suffix++) {
            candidate = new File(directory, stem + " (" + suffix + ")" + extension);
        }
        return candidate;
    }
}
