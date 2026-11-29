package dev.jellyholo.browser;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;

/**
 * Native zero-AndroidX MediaSession + Notification.MediaStyle controller for HTML5 web videos
 * (Play/Pause, -10s Rewind, +10s Forward on lock screen, notification shade, and Bluetooth headsets).
 */
public final class MediaSessionHelper {
    private static final String CHANNEL_ID = "holo_browser_media";
    private static final int NOTIF_ID = 4201;
    private static final String ACT_PLAY_PAUSE = "dev.jellyholo.browser.MEDIA_TOGGLE";
    private static final String ACT_REW = "dev.jellyholo.browser.MEDIA_REW";
    private static final String ACT_FWD = "dev.jellyholo.browser.MEDIA_FWD";

    public interface ControlListener {
        void onTogglePlay();
        void onSeekBy(int deltaSec);
        void onSeekTo(long posMs);
    }

    private final Context ctx;
    private final ControlListener listener;
    private final MediaSession session;
    private final NotificationManager nm;
    private final BroadcastReceiver receiver;
    private boolean registered = false;
    private String lastNotifTitle = null;
    private String lastNotifHost = null;
    private boolean lastNotifPlaying = false;
    private boolean notifPosted = false;

    public MediaSessionHelper(Context context, ControlListener listener) {
        this.ctx = context.getApplicationContext();
        this.listener = listener;
        this.nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);

        if (Build.VERSION.SDK_INT >= 26 && nm != null) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID, "Media Playback", NotificationManager.IMPORTANCE_LOW);
            ch.setShowBadge(false);
            nm.createNotificationChannel(ch);
        }

        session = new MediaSession(ctx, "HoloBrowserMedia");
        session.setCallback(new MediaSession.Callback() {
            @Override public void onPlay() { listener.onTogglePlay(); }
            @Override public void onPause() { listener.onTogglePlay(); }
            @Override public void onRewind() { listener.onSeekBy(-10); }
            @Override public void onFastForward() { listener.onSeekBy(10); }
            @Override public void onSeekTo(long pos) { listener.onSeekTo(pos); }
        });

        receiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context c, Intent intent) {
                if (intent == null || intent.getAction() == null) return;
                String a = intent.getAction();
                if (ACT_PLAY_PAUSE.equals(a)) listener.onTogglePlay();
                else if (ACT_REW.equals(a)) listener.onSeekBy(-10);
                else if (ACT_FWD.equals(a)) listener.onSeekBy(10);
            }
        };
        IntentFilter f = new IntentFilter();
        f.addAction(ACT_PLAY_PAUSE);
        f.addAction(ACT_REW);
        f.addAction(ACT_FWD);
        if (Build.VERSION.SDK_INT >= 33) {
            ctx.registerReceiver(receiver, f, Context.RECEIVER_NOT_EXPORTED);
        } else {
            ctx.registerReceiver(receiver, f);
        }
        registered = true;
    }

    public void update(String title, String host, boolean playing, long posMs, long durMs, float rate) {
        try {
            if (!session.isActive()) session.setActive(true);
            MediaMetadata.Builder mb = new MediaMetadata.Builder()
                    .putString(MediaMetadata.METADATA_KEY_TITLE, title != null && !title.isEmpty() ? title : "Web Video")
                    .putString(MediaMetadata.METADATA_KEY_ARTIST, host != null && !host.isEmpty() ? host : "Holo Browser");
            if (durMs > 0) mb.putLong(MediaMetadata.METADATA_KEY_DURATION, durMs);
            session.setMetadata(mb.build());

            long actions = PlaybackState.ACTION_PLAY_PAUSE
                    | PlaybackState.ACTION_PLAY
                    | PlaybackState.ACTION_PAUSE
                    | PlaybackState.ACTION_REWIND
                    | PlaybackState.ACTION_FAST_FORWARD
                    | PlaybackState.ACTION_SEEK_TO;
            PlaybackState ps = new PlaybackState.Builder()
                    .setActions(actions)
                    .setState(playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                            Math.max(0, posMs), playing ? Math.max(0.25f, rate) : 0f)
                    .build();
            session.setPlaybackState(ps);

            String safeTitle = title != null && !title.isEmpty() ? title : "Web Video";
            String safeHost = host != null && !host.isEmpty() ? host : "Holo Browser";
            boolean needNotify = !notifPosted
                    || lastNotifPlaying != playing
                    || !safeTitle.equals(lastNotifTitle)
                    || !safeHost.equals(lastNotifHost);

            if (nm != null && needNotify) {
                notifPosted = true;
                lastNotifPlaying = playing;
                lastNotifTitle = safeTitle;
                lastNotifHost = safeHost;
                int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
                PendingIntent piRew = PendingIntent.getBroadcast(ctx, 1, new Intent(ACT_REW).setPackage(ctx.getPackageName()), flags);
                PendingIntent piToggle = PendingIntent.getBroadcast(ctx, 2, new Intent(ACT_PLAY_PAUSE).setPackage(ctx.getPackageName()), flags);
                PendingIntent piFwd = PendingIntent.getBroadcast(ctx, 3, new Intent(ACT_FWD).setPackage(ctx.getPackageName()), flags);
                Intent openApp = new Intent(ctx, MainActivity.class);
                openApp.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
                PendingIntent piOpen = PendingIntent.getActivity(ctx, 4, openApp, flags);

                Notification.Builder nb = (Build.VERSION.SDK_INT >= 26
                        ? new Notification.Builder(ctx, CHANNEL_ID)
                        : new Notification.Builder(ctx))
                        .setSmallIcon(android.R.drawable.ic_media_play)
                        .setContentTitle(safeTitle)
                        .setContentText(safeHost)
                        .setContentIntent(piOpen)
                        .setOngoing(playing)
                        .setVisibility(Notification.VISIBILITY_PUBLIC)
                        .addAction(android.R.drawable.ic_media_rew, "-10s", piRew)
                        .addAction(playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play,
                                playing ? "Pause" : "Play", piToggle)
                        .addAction(android.R.drawable.ic_media_ff, "+10s", piFwd)
                        .setStyle(new Notification.MediaStyle()
                                .setMediaSession(session.getSessionToken())
                                .setShowActionsInCompactView(0, 1, 2));
                nm.notify(NOTIF_ID, nb.build());
            }
        } catch (Throwable ignored) {}
    }

    public boolean isActive() {
        try {
            return notifPosted && session.isActive();
        } catch (Throwable ignored) {
            return false;
        }
    }

    public void clear() {
        try {
            notifPosted = false;
            lastNotifTitle = null;
            lastNotifHost = null;
            session.setActive(false);
            if (nm != null) nm.cancel(NOTIF_ID);
        } catch (Throwable ignored) {}
    }

    public void release() {
        clear();
        if (registered) {
            try { ctx.unregisterReceiver(receiver); } catch (Throwable ignored) {}
            registered = false;
        }
        session.release();
    }
}
