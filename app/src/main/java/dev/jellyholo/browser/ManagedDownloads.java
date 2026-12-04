package dev.jellyholo.browser;

import android.app.DownloadManager;
import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.content.SharedPreferences;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.util.Log;

import java.io.File;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

/** Tracks Android-owned transfers while the browser is in the foreground. */
final class ManagedDownloads {
    interface Listener {
        void update(long id, long done, long total, String path, int status, String error);
    }

    private final Context context;
    private final DownloadManager manager;
    private final SharedPreferences pending;
    private final Handler main;
    private final Listener listener;
    private final Set<Long> reportedTerminal = new HashSet<>();
    private final Runnable poll = this::poll;
    private boolean observing;

    ManagedDownloads(Context context, Handler main, Listener listener) {
        this.context = context.getApplicationContext();
        manager = context.getSystemService(DownloadManager.class);
        pending = context.getSharedPreferences("managed_downloads", Context.MODE_PRIVATE);
        this.main = main;
        this.listener = listener;
    }

    void start() {
        observing = true;
        schedule(0);
    }

    void stop() {
        observing = false;
        main.removeCallbacks(poll);
    }

    void forget(long id) {
        pending.edit().remove(Long.toString(id)).apply();
        reportedTerminal.remove(id);
    }

    void enqueue(long id, Uri uri, String name, String mime, String userAgent, String cookies) {
        try {
            String safe = safeFilename(name);
            int dot = safe.lastIndexOf('.');
            String stem = dot > 0 ? safe.substring(0, dot) : safe;
            String extension = dot > 0 ? safe.substring(dot) : "";
            Set<String> reserved = new HashSet<>();
            for (Object value : pending.getAll().values()) {
                String record = (String) value;
                reserved.add(record.substring(record.indexOf(':') + 1));
            }
            boolean usePublicDirectory = Build.VERSION.SDK_INT >= 29
                    || context.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                            == PackageManager.PERMISSION_GRANTED;
            File directory = usePublicDirectory
                    ? Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
                    : context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS);
            if (directory == null) throw new IllegalStateException("Download storage is unavailable");
            String destination = safe;
            for (int suffix = 1; reserved.contains(destination) || new File(directory, destination).exists(); suffix++) {
                destination = stem + " (" + suffix + ")" + extension;
            }
            DownloadManager.Request request = new DownloadManager.Request(uri)
                    .setTitle(name)
                    .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED);
            if (usePublicDirectory) {
                request.setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, destination);
            } else {
                request.setDestinationInExternalFilesDir(context, Environment.DIRECTORY_DOWNLOADS, destination);
            }
            if (!mime.isEmpty()) request.setMimeType(mime);
            if (userAgent != null && !userAgent.isEmpty()) request.addRequestHeader("User-Agent", userAgent);
            if (cookies != null && !cookies.isEmpty()) request.addRequestHeader("Cookie", cookies);

            long managerId = manager.enqueue(request);
            if (!pending.edit().putString(Long.toString(id), managerId + ":" + destination).commit()) {
                manager.remove(managerId);
                throw new IllegalStateException("Could not save download information");
            }
            schedule(0);
        } catch (RuntimeException e) {
            listener.update(id, 0, 0, "", 2, e.getMessage() == null ? "Could not start download" : e.getMessage());
        }
    }

    static String safeFilename(String name) {
        String safe = name.replaceAll("[/\\\\:*?\"<>|\\p{Cntrl}]", "_").replace("..", "_").trim();
        if (safe.isEmpty() || safe.equals(".")) safe = "download.bin";
        return safe;
    }

    private void schedule(long delayMs) {
        main.removeCallbacks(poll);
        if (observing) main.postDelayed(poll, delayMs);
    }

    private void poll() {
        Map<Long, Long> jobs = new HashMap<>();
        for (Map.Entry<String, ?> entry : pending.getAll().entrySet()) {
            long id = Long.parseLong(entry.getKey());
            if (!reportedTerminal.contains(id)) {
                String record = (String) entry.getValue();
                jobs.put(Long.parseLong(record.substring(0, record.indexOf(':'))), id);
            }
        }
        if (jobs.isEmpty()) return;

        long[] ids = jobs.keySet().stream().mapToLong(Long::longValue).toArray();
        try (Cursor rows = manager.query(new DownloadManager.Query().setFilterById(ids))) {
            if (rows != null) {
                while (rows.moveToNext()) {
                    long managerId = number(rows, DownloadManager.COLUMN_ID);
                    long id = jobs.remove(managerId);
                    long done = number(rows, DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR);
                    long total = number(rows, DownloadManager.COLUMN_TOTAL_SIZE_BYTES);
                    int status = (int) number(rows, DownloadManager.COLUMN_STATUS);
                    if (status == DownloadManager.STATUS_SUCCESSFUL) {
                        String local = rows.getString(rows.getColumnIndexOrThrow(DownloadManager.COLUMN_LOCAL_URI));
                        String path = local == null ? "" : Uri.parse(local).getPath();
                        reportedTerminal.add(id);
                        listener.update(id, done, total, path == null ? "" : path, 1, "");
                    } else if (status == DownloadManager.STATUS_FAILED) {
                        int reason = (int) number(rows, DownloadManager.COLUMN_REASON);
                        reportedTerminal.add(id);
                        listener.update(id, done, total, "", 2, failure(reason));
                    } else {
                        listener.update(id, done, total, "", 0, "");
                    }
                }
                for (long id : jobs.values()) {
                    reportedTerminal.add(id);
                    listener.update(id, 0, 0, "", 3, "");
                }
            }
        } catch (RuntimeException e) {
            Log.w("HoloBrowser", "Could not query Android downloads", e);
        }
        schedule(1000);
    }

    private static long number(Cursor rows, String column) {
        return rows.getLong(rows.getColumnIndexOrThrow(column));
    }

    private static String failure(int reason) {
        if (reason >= 400 && reason < 600) return "HTTP " + reason;
        switch (reason) {
            case DownloadManager.ERROR_INSUFFICIENT_SPACE: return "Insufficient storage";
            case DownloadManager.ERROR_CANNOT_RESUME: return "The interrupted download could not be resumed";
            case DownloadManager.ERROR_FILE_ALREADY_EXISTS: return "A file with that name already exists";
            case DownloadManager.ERROR_FILE_ERROR: return "Unable to write the download";
            case DownloadManager.ERROR_DEVICE_NOT_FOUND: return "Download storage is unavailable";
            default: return "Android download failed (" + reason + ")";
        }
    }
}
