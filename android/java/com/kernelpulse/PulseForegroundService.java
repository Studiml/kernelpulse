package com.kernelpulse;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;

import java.lang.reflect.Method;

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

    public static final int STATUS_IDLE = 0;
    public static final int STATUS_ACTIVE = 1;
    public static final int STATUS_STARTING = 2;
    public static final int STATUS_NO_MANIFEST_SVC = -1;
    public static final int STATUS_START_BLOCKED = -2;
    public static final int STATUS_START_FG_ERR = -3;

    private static volatile PulseForegroundService sInstance;
    private static volatile boolean sForegroundRunning = false;
    private static volatile int sStatusCode = STATUS_IDLE;
    private static volatile boolean sScreenOn = true;

    // Cached system handles for low-overhead notification updates
    private static volatile NotificationManager sNotifManager;
    private static volatile PendingIntent sContentIntent;
    private static volatile boolean sChannelCreated = false;

    // Deduplication cache to avoid redundant SystemUI/Binder redraws
    private static volatile String sLastTitle;
    private static volatile String sLastCompact;
    private static volatile String sLastBig;
    private static volatile String sLastSub;
    private static volatile boolean sLastCharging;
    private static volatile int sLastAccent;

    private BroadcastReceiver mStateReceiver;

    private static native void nativeWakeBatMon();

    private static void safeWakeNative() {
        try {
            nativeWakeBatMon();
        } catch (Throwable ignored) {
        }
    }

    public static int getStatusCode() {
        if (sInstance != null && sForegroundRunning) {
            return STATUS_ACTIVE;
        }
        return sStatusCode;
    }

    public static boolean isScreenOn() {
        return sScreenOn;
    }

    private static void clearDedupeCache() {
        sLastTitle = null;
        sLastCompact = null;
        sLastBig = null;
        sLastSub = null;
    }

    private static NotificationManager getNotifManager(Context ctx) {
        NotificationManager nm = sNotifManager;
        if (nm != null) return nm;
        if (ctx == null) return null;
        Context appCtx = ctx.getApplicationContext();
        if (appCtx == null) appCtx = ctx;
        nm = (NotificationManager) appCtx.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm != null) {
            sNotifManager = nm;
        }
        return nm;
    }

    private static PendingIntent getContentIntent(Context ctx) {
        PendingIntent pi = sContentIntent;
        if (pi != null) return pi;
        if (ctx == null) return null;
        try {
            Context appCtx = ctx.getApplicationContext();
            if (appCtx == null) appCtx = ctx;
            Intent launch = appCtx.getPackageManager().getLaunchIntentForPackage(appCtx.getPackageName());
            if (launch != null) {
                int piFlags = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M)
                        ? (PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT)
                        : PendingIntent.FLAG_UPDATE_CURRENT;
                pi = PendingIntent.getActivity(appCtx, 0, launch, piFlags);
                sContentIntent = pi;
            }
        } catch (Throwable ignored) {
        }
        return pi;
    }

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
        Context appCtx = ctx.getApplicationContext();
        if (appCtx == null) appCtx = ctx;

        PulseForegroundService inst = sInstance;
        if (inst != null && sForegroundRunning) {
            inst.updateInPlace(title, compact, big, sub, charging, accentArgb);
            return;
        }

        Intent i = new Intent(appCtx, PulseForegroundService.class);
        i.putExtra(EXTRA_TITLE, title);
        i.putExtra(EXTRA_COMPACT, compact);
        i.putExtra(EXTRA_BIG, big);
        i.putExtra(EXTRA_SUB, sub);
        i.putExtra(EXTRA_CHARGING, charging);
        i.putExtra(EXTRA_ACCENT, accentArgb);
        try {
            ComponentName cn;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                cn = appCtx.startForegroundService(i);
            } else {
                cn = appCtx.startService(i);
            }
            if (cn == null) {
                sStatusCode = STATUS_NO_MANIFEST_SVC;
                postDirect(appCtx, title, compact, big, sub, charging, accentArgb);
            } else {
                sStatusCode = STATUS_STARTING;
            }
        } catch (Throwable ignored) {
            sStatusCode = STATUS_START_BLOCKED;
            postDirect(appCtx, title, compact, big, sub, charging, accentArgb);
        }
    }

    public static void stopServiceSafe(Context ctx) {
        sForegroundRunning = false;
        sStatusCode = STATUS_IDLE;
        clearDedupeCache();
        PulseForegroundService inst = sInstance;
        if (inst != null) {
            try {
                inst.stopForeground(true);
                inst.stopSelf();
            } catch (Throwable ignored) {
            }
        }
        if (ctx != null) {
            Context appCtx = ctx.getApplicationContext();
            if (appCtx == null) appCtx = ctx;
            try {
                NotificationManager nm = getNotifManager(appCtx);
                if (nm != null) {
                    nm.cancel(NOTIF_ID);
                }
            } catch (Throwable ignored) {
            }
            try {
                Intent i = new Intent(appCtx, PulseForegroundService.class);
                i.setAction(ACTION_STOP);
                appCtx.stopService(i);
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

    private static boolean eq(String a, String b) {
        return a == null ? b == null : a.equals(b);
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
        if (eq(title, sLastTitle)
                && eq(compact, sLastCompact)
                && eq(big, sLastBig)
                && eq(sub, sLastSub)
                && charging == sLastCharging
                && accentArgb == sLastAccent) {
            return;
        }
        try {
            NotificationManager nm = getNotifManager(ctx);
            if (nm == null) return;
            Notification notif = buildNotification(ctx, title, compact, big, sub, charging, accentArgb);
            nm.notify(NOTIF_ID, notif);
            sLastTitle = title;
            sLastCompact = compact;
            sLastBig = big;
            sLastSub = sub;
            sLastCharging = charging;
            sLastAccent = accentArgb;
        } catch (Throwable ignored) {
        }
    }

    private void registerStateReceiverSafe() {
        if (mStateReceiver != null) return;
        try {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            if (pm != null) {
                sScreenOn = pm.isInteractive();
            }
        } catch (Throwable ignored) {
        }

        mStateReceiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                if (intent == null) return;
                String action = intent.getAction();
                if (Intent.ACTION_SCREEN_ON.equals(action)) {
                    sScreenOn = true;
                    safeWakeNative();
                } else if (Intent.ACTION_SCREEN_OFF.equals(action)) {
                    sScreenOn = false;
                    safeWakeNative();
                } else if (Intent.ACTION_POWER_CONNECTED.equals(action)
                        || Intent.ACTION_POWER_DISCONNECTED.equals(action)) {
                    safeWakeNative();
                }
            }
        };

        IntentFilter filter = new IntentFilter();
        filter.addAction(Intent.ACTION_SCREEN_ON);
        filter.addAction(Intent.ACTION_SCREEN_OFF);
        filter.addAction(Intent.ACTION_POWER_CONNECTED);
        filter.addAction(Intent.ACTION_POWER_DISCONNECTED);

        try {
            if (Build.VERSION.SDK_INT >= 33) {
                // RECEIVER_NOT_EXPORTED = 4 (reflection keeps compatibility with older android.jar)
                Method m = Context.class.getMethod(
                        "registerReceiver", BroadcastReceiver.class, IntentFilter.class, int.class);
                m.invoke(this, mStateReceiver, filter, 4);
            } else {
                registerReceiver(mStateReceiver, filter);
            }
        } catch (Throwable t) {
            try {
                registerReceiver(mStateReceiver, filter);
            } catch (Throwable ignored) {
            }
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        sInstance = this;
        sChannelCreated = false;
        clearDedupeCache();
        ensureChannel(this);
        registerStateReceiverSafe();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_STOP.equals(intent.getAction())) {
            sForegroundRunning = false;
            sStatusCode = STATUS_IDLE;
            clearDedupeCache();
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
            sForegroundRunning = true;
            sStatusCode = STATUS_ACTIVE;
            sLastTitle = title;
            sLastCompact = compact;
            sLastBig = big;
            sLastSub = sub;
            sLastCharging = charging;
            sLastAccent = accent;
        } catch (Throwable ignored) {
            try {
                startForeground(NOTIF_ID, notif);
                sForegroundRunning = true;
                sStatusCode = STATUS_ACTIVE;
            } catch (Throwable ignored2) {
                sForegroundRunning = false;
                sStatusCode = STATUS_START_FG_ERR;
                postDirect(this, title, compact, big, sub, charging, accent);
            }
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        sForegroundRunning = false;
        clearDedupeCache();
        if (mStateReceiver != null) {
            try {
                unregisterReceiver(mStateReceiver);
            } catch (Throwable ignored) {
            }
            mStateReceiver = null;
        }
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
        if (sChannelCreated || ctx == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        NotificationManager nm = getNotifManager(ctx);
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
        sChannelCreated = true;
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

        PendingIntent pi = getContentIntent(ctx);
        if (pi != null) {
            b.setContentIntent(pi);
        }
        return b.build();
    }

    public static boolean isActive(Context ctx) {
        if (ctx == null) return false;
        try {
            NotificationManager nm = getNotifManager(ctx);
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
