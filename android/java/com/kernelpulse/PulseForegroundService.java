package com.kernelpulse;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

public class PulseForegroundService extends Service {
    public static final String CHANNEL_ID = "kernelpulse_batmon_silent_v1";
    public static final String CHANNEL_NAME = "KernelPulse Battery Monitor (Senyap)";
    public static final int NOTIF_ID = 1001;

    public static final String EXTRA_TITLE = "title";
    public static final String EXTRA_COMPACT = "compact";
    public static final String EXTRA_BIG = "big";
    public static final String EXTRA_SUB = "sub";
    public static final String EXTRA_CHARGING = "charging";
    public static final String EXTRA_ACCENT = "accent";
    public static final String ACTION_STOP = "com.kernelpulse.STOP_FOREGROUND";

    private static volatile PulseForegroundService sInstance;

    public static void startOrUpdate(
            Context ctx,
            String title,
            String compact,
            String big,
            String sub,
            boolean charging,
            int accentArgb
    ) {
        if (ctx == null) return;

        // If the foreground service is already running, update the notification directly
        // via NotificationManager.notify() instead of spamming startForegroundService()
        // every tick (which hits Android 12-16 FGS rate limits / background restrictions).
        PulseForegroundService inst = sInstance;
        if (inst != null) {
            inst.updateInPlace(title, compact, big, sub, charging, accentArgb);
            return;
        }

        Intent i = new Intent(ctx, PulseForegroundService.class);
        i.putExtra(EXTRA_TITLE, title);
        i.putExtra(EXTRA_COMPACT, compact);
        i.putExtra(EXTRA_BIG, big);
        i.putExtra(EXTRA_SUB, sub);
        i.putExtra(EXTRA_CHARGING, charging);
        i.putExtra(EXTRA_ACCENT, accentArgb);
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                ctx.startForegroundService(i);
            } else {
                ctx.startService(i);
            }
        } catch (Throwable ignored) {
            // Fallback for Android 12+ ForegroundServiceStartNotAllowedException in background
            postDirect(ctx, title, compact, big, sub, charging, accentArgb);
        }
    }

    public static void stopServiceSafe(Context ctx) {
        PulseForegroundService inst = sInstance;
        if (inst != null) {
            try {
                inst.stopForeground(true);
                inst.stopSelf();
            } catch (Throwable ignored) {
            }
        }
        if (ctx != null) {
            try {
                NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
                if (nm != null) {
                    nm.cancel(NOTIF_ID);
                }
            } catch (Throwable ignored) {
            }
            try {
                Intent i = new Intent(ctx, PulseForegroundService.class);
                i.setAction(ACTION_STOP);
                ctx.stopService(i);
            } catch (Throwable ignored) {
            }
        }
    }

    private void updateInPlace(
            String title,
            String compact,
            String big,
            String sub,
            boolean charging,
            int accentArgb
    ) {
        postDirect(this, title, compact, big, sub, charging, accentArgb);
    }

    private static void postDirect(
            Context ctx,
            String title,
            String compact,
            String big,
            String sub,
            boolean charging,
            int accentArgb
    ) {
        if (ctx == null) return;
        try {
            NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm == null) return;
            Notification notif = buildNotification(ctx, title, compact, big, sub, charging, accentArgb);
            nm.notify(NOTIF_ID, notif);
        } catch (Throwable ignored) {
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        sInstance = this;
        ensureChannel(this);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            try {
                stopForeground(true);
            } catch (Throwable ignored) {
            }
            stopSelfResult(startId);
            return START_NOT_STICKY;
        }

        String title = intent != null && intent.hasExtra(EXTRA_TITLE)
                ? intent.getStringExtra(EXTRA_TITLE) : "KernelPulse";
        String compact = intent != null && intent.hasExtra(EXTRA_COMPACT)
                ? intent.getStringExtra(EXTRA_COMPACT) : "Monitoring aktif";
        String big = intent != null && intent.hasExtra(EXTRA_BIG)
                ? intent.getStringExtra(EXTRA_BIG) : compact;
        String sub = intent != null ? intent.getStringExtra(EXTRA_SUB) : "";
        boolean charging = intent != null && intent.getBooleanExtra(EXTRA_CHARGING, false);
        int accent = intent != null && intent.hasExtra(EXTRA_ACCENT)
                ? intent.getIntExtra(EXTRA_ACCENT, 0xFF22C55E) : 0xFF22C55E;

        Notification notif = buildNotification(this, title, compact, big, sub, charging, accent);
        try {
            if (Build.VERSION.SDK_INT >= 34) {
                startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            } else {
                startForeground(NOTIF_ID, notif);
            }
        } catch (Throwable ignored) {
            postDirect(this, title, compact, big, sub, charging, accent);
        }
        return START_STICKY;
    }

    @Override
    public void onDestroy() {
        if (sInstance == this) {
            sInstance = null;
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private static void ensureChannel(Context ctx) {
        if (ctx == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) return;
        NotificationChannel ch = new NotificationChannel(
                CHANNEL_ID, CHANNEL_NAME, NotificationManager.IMPORTANCE_LOW);
        ch.setDescription("Notifikasi senyap & persisten untuk memantau arus baterai, suhu GPU/CPU, dan idle drain.");
        ch.setSound(null, null);
        ch.enableVibration(false);
        ch.enableLights(false);
        ch.setShowBadge(false);
        ch.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
        nm.createNotificationChannel(ch);
    }

    private static Notification buildNotification(
            Context ctx,
            String title,
            String compact,
            String big,
            String sub,
            boolean charging,
            int accentArgb
    ) {
        ensureChannel(ctx);
        Notification.Builder b = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O)
                ? new Notification.Builder(ctx, CHANNEL_ID)
                : new Notification.Builder(ctx);

        int icon = charging
                ? android.R.drawable.ic_lock_idle_charging
                : android.R.drawable.ic_dialog_info;

        b.setSmallIcon(icon)
                .setContentTitle(title)
                .setContentText(compact)
                .setStyle(new Notification.BigTextStyle().bigText(big).setBigContentTitle(title))
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setShowWhen(false)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setCategory(Notification.CATEGORY_STATUS);

        if (sub != null && !sub.isEmpty()) {
            b.setSubText(sub);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            b.setColor(accentArgb);
        }

        Intent launch = ctx.getPackageManager().getLaunchIntentForPackage(ctx.getPackageName());
        if (launch != null) {
            int piFlags = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M)
                    ? (PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT)
                    : PendingIntent.FLAG_UPDATE_CURRENT;
            PendingIntent pi = PendingIntent.getActivity(ctx, 0, launch, piFlags);
            b.setContentIntent(pi);
        }
        return b.build();
    }

    public static boolean isActive(Context ctx) {
        if (ctx == null) return false;
        try {
            NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm == null) return false;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                android.service.notification.StatusBarNotification[] list = nm.getActiveNotifications();
                if (list != null) {
                    for (android.service.notification.StatusBarNotification sbn : list) {
                        if (sbn != null && sbn.getId() == NOTIF_ID) {
                            return true;
                        }
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        return false;
    }
}
