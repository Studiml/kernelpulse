use crate::android_notif::{AndroidBridge, ClockSample};
use crate::shell::RootShell;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BATMON_STATE_FILE: &str = "/data/local/tmp/kernelpulse_batmon.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatMonConfig {
    pub enabled: bool,
    pub show_gpu_temp: bool,
    pub show_cpu_temp: bool,
    pub auto_reset_unplug: bool,
    pub interval_secs: u64,
    pub accent_argb: u32,
}

impl Default for BatMonConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            show_gpu_temp: true,
            show_cpu_temp: true,
            auto_reset_unplug: true,
            interval_secs: 3,
            accent_argb: 0xFF00_D2FF,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BatMonSession {
    pub start_level: i32,
    pub screen_on_ms: u64,
    pub screen_off_ms: u64,
    pub deep_sleep_ms: u64,
    pub awake_off_ms: u64,
    pub active_drop_pct: f32,
    pub idle_drop_pct: f32,
    pub active_mah_est: f32,
    pub idle_mah_est: f32,
    pub discharge_ma_sum: f64,
    pub discharge_ma_samples: u64,
    pub charge_ma_sum: f64,
    pub charge_ma_samples: u64,
}

#[derive(Clone, Debug, Default)]
pub struct BatMonSnapshot {
    pub level: i32,
    pub status: String,
    pub is_charging: bool,
    pub screen_on: bool,
    /// Signed current in mA: positive (+) = charging (arus masuk), negative (-) = discharging (arus keluar)
    pub current_ma: f32,
    pub voltage_mv: f32,
    pub power_watts: f32,
    pub capacity_mah: f32,
    pub battery_temp_c: f32,
    pub gpu_temp_c: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub gpu_sensor_name: String,
    pub cpu_sensor_name: String,

    pub session: BatMonSession,
    pub active_drain_pct_h: Option<f32>,
    pub active_drain_is_est: bool,
    pub idle_drain_pct_h: Option<f32>,
    pub deep_sleep_pct: Option<f32>,
    pub est_minutes: Option<u64>,
    pub avg_current_ma: f32,

    pub notif_title: String,
    pub notif_compact: String,
    pub notif_big: String,
    pub notif_active: bool,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedBatMon {
    config: BatMonConfig,
    session: BatMonSession,
}

struct SharedInner {
    config: BatMonConfig,
    snapshot: BatMonSnapshot,
    reset_requested: bool,
    config_dirty: bool,
    wake_requested: bool,
    last_ui_read: Instant,
}

static GLOBAL_BATMON_WAKE: OnceLock<Arc<(Mutex<SharedInner>, Condvar)>> = OnceLock::new();

pub fn wake_batmon_global() {
    if let Some(shared) = GLOBAL_BATMON_WAKE.get() {
        if let Ok(mut lock) = shared.0.lock() {
            lock.wake_requested = true;
        }
        shared.1.notify_all();
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_kernelpulse_PulseForegroundService_nativeWakeBatMon(
    _env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
) {
    wake_batmon_global();
}

#[derive(Clone)]
pub struct BatMonHandle {
    shared: Arc<(Mutex<SharedInner>, Condvar)>,
}

impl BatMonHandle {
    pub fn start(bridge: Option<Arc<AndroidBridge>>) -> Self {
        let shared = Arc::new((
            Mutex::new(SharedInner {
                config: BatMonConfig::default(),
                snapshot: BatMonSnapshot {
                    status: "Memindai...".to_string(),
                    capacity_mah: 4500.0,
                    ..Default::default()
                },
                reset_requested: false,
                config_dirty: false,
                wake_requested: false,
                last_ui_read: Instant::now(),
            }),
            Condvar::new(),
        ));

        let _ = GLOBAL_BATMON_WAKE.set(Arc::clone(&shared));

        let worker_shared = Arc::clone(&shared);
        thread::spawn(move || {
            run_batmon_loop(worker_shared, bridge);
        });

        Self { shared }
    }

    pub fn snapshot_and_config(&self) -> (BatMonSnapshot, BatMonConfig) {
        let should_wake;
        let result = {
            let mut lock = self.shared.0.lock().unwrap();
            should_wake = lock.last_ui_read.elapsed() >= Duration::from_secs(10);
            lock.last_ui_read = Instant::now();
            (lock.snapshot.clone(), lock.config.clone())
        };
        if should_wake {
            self.shared.1.notify_all();
        }
        result
    }

    pub fn update_config<F: FnOnce(&mut BatMonConfig)>(&self, f: F) {
        {
            let mut lock = self.shared.0.lock().unwrap();
            f(&mut lock.config);
            lock.config_dirty = true;
            lock.last_ui_read = Instant::now();
        }
        self.shared.1.notify_all();
    }

    pub fn request_reset(&self) {
        {
            let mut lock = self.shared.0.lock().unwrap();
            lock.reset_requested = true;
            lock.last_ui_read = Instant::now();
        }
        self.shared.1.notify_all();
    }
}

struct SensorPaths {
    gpu_temp_path: Option<String>,
    gpu_sensor_name: String,
    cpu_temp_path: Option<String>,
    cpu_sensor_name: String,
    backlight_path: Option<String>,
    capacity_mah: f32,
    direct_battery_ok: bool,
    direct_gpu_ok: bool,
    direct_cpu_ok: bool,
}

struct RawSample {
    level: i32,
    status: String,
    temp_c: f32,
    voltage_mv: f32,
    signed_ma: f32,
    gpu_temp_c: Option<f32>,
    cpu_temp_c: Option<f32>,
    fallback_screen_on: Option<bool>,
}

#[derive(Default, PartialEq, Eq)]
struct LastNotifPayload {
    title: String,
    compact: String,
    big: String,
    sub: String,
    charging: bool,
    accent_argb: u32,
}

fn read_sysfs_direct(path: &str) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn run_batmon_loop(
    shared: Arc<(Mutex<SharedInner>, Condvar)>,
    bridge: Option<Arc<AndroidBridge>>,
) {
    let mut shell = RootShell::new();

    // One-time minimal setup (NO renice -5, NO Doze whitelist spam, NO OOM override)
    if shell.is_rooted {
        let _ = shell.exec(
            "pm grant com.kernelpulse.rust android.permission.POST_NOTIFICATIONS 2>/dev/null; \
             cmd appops set com.kernelpulse.rust RUN_IN_BACKGROUND allow 2>/dev/null; \
             cmd appops set com.kernelpulse.rust RUN_ANY_IN_BACKGROUND allow 2>/dev/null",
        );
    }

    // Load persisted config + session if present
    let loaded = load_persisted(&mut shell);
    let paths = discover_sensors(&mut shell);

    let mut session = loaded
        .as_ref()
        .map(|p| p.session.clone())
        .unwrap_or_default();

    {
        let mut lock = shared.0.lock().unwrap();
        if let Some(mut p) = loaded {
            // Migrate old 1s default to battery-friendly 3s (minimum 2s)
            if p.config.interval_secs < 2 {
                p.config.interval_secs = 3;
            }
            lock.config = p.config;
        }
        lock.snapshot.capacity_mah = paths.capacity_mah;
        lock.snapshot.gpu_sensor_name = paths.gpu_sensor_name.clone();
        lock.snapshot.cpu_sensor_name = paths.cpu_sensor_name.clone();
        lock.snapshot.session = session.clone();
    }

    let mut prev_clock: Option<ClockSample> = None;
    let mut prev_level: Option<i32> = None;
    let mut prev_charging: Option<bool> = None;
    let mut prev_screen_on: Option<bool> = None;
    let mut notif_posted = false;
    let mut last_payload: Option<LastNotifPayload> = None;
    let mut last_saved_level: i32 = -1;
    let mut notif_fail_streak: u32 = 0;
    let mut stale_sensor_streak: u32 = 0;
    let mut last_good_poll = Instant::now();
    let mut last_reinit = Instant::now();
    let mut last_active_check: Option<Instant> = None;
    let start_instant = Instant::now();

    loop {
        let iter_start = Instant::now();
        let (cfg, do_reset, cfg_dirty, ui_active) = {
            let mut lock = shared.0.lock().unwrap();
            let r = lock.reset_requested;
            let d = lock.config_dirty;
            lock.reset_requested = false;
            lock.config_dirty = false;
            lock.wake_requested = false;
            let ui_recent = lock.last_ui_read.elapsed() < Duration::from_secs(10);
            (lock.config.clone(), r, d, ui_recent)
        };

        // Zero-activity deep idle when notification is OFF and UI is in background
        if !cfg.enabled && !ui_active && !do_reset && !cfg_dirty {
            if notif_posted {
                if let Some(ref br) = bridge {
                    br.cancel_notification();
                }
                notif_posted = false;
                last_payload = None;
                last_active_check = None;
            }
            let (lock_mtx, cvar) = &*shared;
            let guard = lock_mtx.lock().unwrap();
            if !guard.config_dirty
                && !guard.reset_requested
                && !guard.wake_requested
                && !guard.config.enabled
                && guard.last_ui_read.elapsed() >= Duration::from_secs(10)
            {
                let _ = cvar.wait_timeout(guard, Duration::from_secs(300));
            }
            continue;
        }

        let raw = poll_sensors(&mut shell, &paths, &cfg, bridge.is_some());
        let sensor_dead = raw.level == 0 && raw.status == "Unknown" && raw.voltage_mv == 0.0;
        if sensor_dead {
            stale_sensor_streak = stale_sensor_streak.saturating_add(1);
        } else {
            stale_sensor_streak = 0;
            last_good_poll = Instant::now();
        }
        let poll_stalled = last_good_poll.elapsed() > Duration::from_secs(60);
        if stale_sensor_streak >= 2 || poll_stalled {
            if last_reinit.elapsed() >= Duration::from_secs(45) {
                shell.reinit();
                last_reinit = Instant::now();
            }
            if sensor_dead || poll_stalled {
                notif_fail_streak = notif_fail_streak.saturating_add(1);
            }
        }
        let is_charging = raw.status.eq_ignore_ascii_case("Charging");

        let clock = bridge
            .as_ref()
            .and_then(|b| b.sample_clock_and_screen())
            .unwrap_or_else(|| {
                let wall_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let up_ms = start_instant.elapsed().as_millis() as u64;
                ClockSample {
                    screen_on: raw.fallback_screen_on.unwrap_or(true),
                    elapsed_realtime_ms: wall_ms,
                    uptime_ms: up_ms,
                }
            });

        // Handle explicit reset OR auto-reset on unplug >= 90%
        let unplugged_full = cfg.auto_reset_unplug
            && prev_charging == Some(true)
            && !is_charging
            && raw.level >= 90;

        if do_reset || unplugged_full || session.start_level == 0 {
            session = BatMonSession {
                start_level: raw.level,
                ..Default::default()
            };
        }

        // Accumulate Active / Idle / Deep Sleep deltas
        if let Some(prev) = prev_clock {
            let delta_real = clock
                .elapsed_realtime_ms
                .saturating_sub(prev.elapsed_realtime_ms)
                .min(6 * 3_600_000); // sanity cap 6h
            let delta_up = clock
                .uptime_ms
                .saturating_sub(prev.uptime_ms)
                .min(delta_real);
            let delta_deep = delta_real.saturating_sub(delta_up);

            let drop_pct = prev_level
                .map(|pl| if pl > raw.level { (pl - raw.level) as f32 } else { 0.0 })
                .unwrap_or(0.0);

            if is_charging {
                let ma = raw.signed_ma.abs();
                if ma > 10.0 {
                    session.charge_ma_sum += ma as f64;
                    session.charge_ma_samples += 1;
                }
            } else {
                let ma = raw.signed_ma.abs();
                if ma > 5.0 {
                    session.discharge_ma_sum += ma as f64;
                    session.discharge_ma_samples += 1;
                }
                let mah_step = ma * (delta_up as f32 / 3_600_000.0);
                // Attribute elapsed interval to previous screen state when transitioning screen OFF->ON
                let was_screen_on = prev_screen_on.unwrap_or(clock.screen_on);
                if was_screen_on {
                    session.screen_on_ms = session.screen_on_ms.saturating_add(delta_real);
                    session.active_drop_pct += drop_pct;
                    session.active_mah_est += mah_step;
                } else {
                    session.screen_off_ms = session.screen_off_ms.saturating_add(delta_real);
                    session.deep_sleep_ms = session.deep_sleep_ms.saturating_add(delta_deep);
                    session.awake_off_ms = session.awake_off_ms.saturating_add(delta_up);
                    session.idle_drop_pct += drop_pct;
                    session.idle_mah_est += mah_step;
                }
            }
        }

        let screen_just_turned_off = prev_screen_on == Some(true) && !clock.screen_on;
        let screen_just_turned_on = prev_screen_on == Some(false) && clock.screen_on;

        prev_clock = Some(clock);
        prev_level = Some(raw.level);
        prev_charging = Some(is_charging);
        prev_screen_on = Some(clock.screen_on);

        let snap = build_snapshot(&raw, &paths, &session, &cfg, clock.screen_on, is_charging);

        // Manage silent Android notification with deduplication & zero screen-off spam
        let mut last_error: Option<String> = None;
        if let Some(ref br) = bridge {
            if cfg.enabled {
                // Only check NotificationManager.getActiveNotifications() every 60s while screen is ON
                let need_active_check = !notif_posted
                    || cfg_dirty
                    || do_reset
                    || (clock.screen_on
                        && last_active_check
                            .map(|t| t.elapsed() >= Duration::from_secs(60))
                            .unwrap_or(true));
                let notif_missing = if need_active_check {
                    last_active_check = Some(Instant::now());
                    match br.is_notification_active() {
                        Some(false) => true,
                        None => !notif_posted,
                        Some(true) => false,
                    }
                } else {
                    false
                };
                if notif_missing {
                    notif_posted = false;
                    last_payload = None;
                }

                // Never push notification updates while screen is OFF (except initial post or transition to Idle)
                let allow_push = clock.screen_on
                    || !notif_posted
                    || notif_missing
                    || cfg_dirty
                    || do_reset
                    || screen_just_turned_off;

                if allow_push {
                    let sub = if is_charging {
                        "Charging Monitor"
                    } else if clock.screen_on {
                        "Active Monitor"
                    } else {
                        "Idle Monitor"
                    };
                    let next_payload = LastNotifPayload {
                        title: snap.notif_title.clone(),
                        compact: snap.notif_compact.clone(),
                        big: snap.notif_big.clone(),
                        sub: sub.to_string(),
                        charging: is_charging,
                        accent_argb: cfg.accent_argb,
                    };

                    let content_changed = last_payload.as_ref() != Some(&next_payload);
                    if notif_missing
                        || !notif_posted
                        || cfg_dirty
                        || do_reset
                        || screen_just_turned_on
                        || content_changed
                    {
                        match br.post_notification(
                            &next_payload.title,
                            &next_payload.compact,
                            &next_payload.big,
                            &next_payload.sub,
                            next_payload.charging,
                            next_payload.accent_argb,
                        ) {
                            Ok(()) => {
                                notif_posted = true;
                                notif_fail_streak = 0;
                                last_payload = Some(next_payload);
                            }
                            Err(e) => {
                                notif_fail_streak = notif_fail_streak.saturating_add(1);
                                notif_posted = false;
                                last_payload = None;
                                last_error = Some(e);
                            }
                        }
                    }
                }
            } else if notif_posted {
                br.cancel_notification();
                notif_posted = false;
                last_payload = None;
                last_active_check = None;
            }
        }

        // Persist config/session only when config changed, reset, or battery % changed
        if cfg_dirty || do_reset || unplugged_full || raw.level != last_saved_level {
            save_persisted(&mut shell, &cfg, &session);
            last_saved_level = raw.level;
        }

        {
            let mut lock = shared.0.lock().unwrap();
            let mut final_snap = snap;
            final_snap.notif_active = notif_posted;
            final_snap.last_error = last_error;
            lock.snapshot = final_snap;
        }

        // Adaptive low-power sleep:
        // - Screen ON + notif ON: honors 2..=30s interval (default 3s)
        // - Screen ON + notif OFF (UI open): 5s
        // - Screen OFF: 180s on CLOCK_MONOTONIC (freezes during Deep Sleep, wakes instantly on SCREEN_ON via JNI!)
        let base_sleep_secs = if clock.screen_on {
            if cfg.enabled {
                cfg.interval_secs.clamp(2, 30)
            } else {
                5
            }
        } else {
            180
        };
        let backoff_secs = if notif_fail_streak == 0 {
            0
        } else {
            (2_u64.saturating_pow(notif_fail_streak.min(4))).min(60)
        };
        let sleep_secs = base_sleep_secs.max(backoff_secs);
        let target_dur = Duration::from_secs(sleep_secs);
        if let Some(remaining) = target_dur.checked_sub(iter_start.elapsed()) {
            if remaining >= Duration::from_millis(50) {
                let (lock_mtx, cvar) = &*shared;
                let guard = lock_mtx.lock().unwrap();
                if !guard.config_dirty && !guard.reset_requested && !guard.wake_requested {
                    let _ = cvar.wait_timeout(guard, remaining);
                }
            }
        }
    }
}

fn build_snapshot(
    raw: &RawSample,
    paths: &SensorPaths,
    session: &BatMonSession,
    cfg: &BatMonConfig,
    screen_on: bool,
    is_charging: bool,
) -> BatMonSnapshot {
    let cap_mah = paths.capacity_mah.max(1000.0);
    let power_watts = (raw.signed_ma * raw.voltage_mv) / 1_000_000.0;

    // Active drain (%/jam)
    let hours_on = session.screen_on_ms as f32 / 3_600_000.0;
    let (active_drain_pct_h, active_drain_is_est) =
        if session.screen_on_ms >= 120_000 && session.active_drop_pct >= 1.0 {
            (Some((session.active_drop_pct / hours_on).clamp(0.1, 99.9)), false)
        } else if session.screen_on_ms >= 15_000 && session.active_mah_est > 0.5 {
            let pct_est = (session.active_mah_est / cap_mah) * 100.0;
            (Some((pct_est / hours_on).clamp(0.1, 99.9)), true)
        } else if !is_charging && screen_on && raw.signed_ma.abs() > 10.0 {
            (
                Some(((raw.signed_ma.abs() / cap_mah) * 100.0).clamp(0.1, 99.9)),
                true,
            )
        } else {
            (None, true)
        };

    // Idle drain (%/jam)
    let hours_off = session.screen_off_ms as f32 / 3_600_000.0;
    let idle_drain_pct_h = if session.screen_off_ms >= 120_000 {
        if session.idle_drop_pct >= 0.5 {
            Some((session.idle_drop_pct / hours_off).clamp(0.0, 50.0))
        } else if session.idle_mah_est > 0.5 {
            let pct_est = (session.idle_mah_est / cap_mah) * 100.0;
            Some((pct_est / hours_off).clamp(0.0, 50.0))
        } else {
            Some(0.0)
        }
    } else {
        None
    };

    // Deep Sleep %
    let deep_sleep_pct = if session.screen_off_ms >= 10_000 {
        Some(((session.deep_sleep_ms as f32 / session.screen_off_ms as f32) * 100.0).clamp(0.0, 100.0))
    } else {
        None
    };

    // Average current
    let avg_current_ma = if is_charging {
        if session.charge_ma_samples > 0 {
            (session.charge_ma_sum / session.charge_ma_samples as f64) as f32
        } else {
            raw.signed_ma.abs()
        }
    } else if session.discharge_ma_samples > 0 {
        -((session.discharge_ma_sum / session.discharge_ma_samples as f64) as f32)
    } else {
        raw.signed_ma
    };

    // Estimated time remaining / to full
    let est_minutes = if is_charging {
        let charge_ma = avg_current_ma.abs().max(raw.signed_ma.abs());
        if charge_ma > 30.0 && raw.level < 100 {
            let rem_mah = cap_mah * ((100 - raw.level) as f32 / 100.0);
            Some(((rem_mah / charge_ma) * 60.0).clamp(1.0, 1440.0) as u64)
        } else {
            None
        }
    } else {
        let rate_pct_h = if let Some(a) = active_drain_pct_h {
            if let Some(i) = idle_drain_pct_h {
                let total_ms = (session.screen_on_ms + session.screen_off_ms).max(1) as f32;
                let on_w = session.screen_on_ms as f32 / total_ms;
                let off_w = session.screen_off_ms as f32 / total_ms;
                (a * on_w + i * off_w).max(0.2)
            } else {
                a.max(0.5)
            }
        } else if avg_current_ma.abs() > 15.0 {
            ((avg_current_ma.abs() / cap_mah) * 100.0).max(0.3)
        } else {
            0.0
        };
        if rate_pct_h > 0.1 && raw.level > 0 {
            Some(((raw.level as f32 / rate_pct_h) * 60.0).clamp(1.0, 9999.0) as u64)
        } else {
            None
        }
    };

    // Format Notification Title (Row 1 — compact, scannable)
    let ma_str = if raw.signed_ma >= 0.0 {
        format!("+{:.0} mA", raw.signed_ma)
    } else {
        format!("{:.0} mA", raw.signed_ma)
    };
    let watt_abs = power_watts.abs();
    let mut temp_parts = vec![format!("Bat {:.1}°C", raw.temp_c)];
    if cfg.show_gpu_temp {
        if let Some(gt) = raw.gpu_temp_c {
            temp_parts.push(format!("GPU {:.0}°C", gt));
        }
    } else if cfg.show_cpu_temp {
        if let Some(ct) = raw.cpu_temp_c {
            temp_parts.push(format!("CPU {:.0}°C", ct));
        }
    }

    let notif_title = if is_charging {
        format!(
            "⚡ {}% ({} · {:.1}W) · {}",
            raw.level,
            ma_str,
            watt_abs,
            temp_parts.join(" · ")
        )
    } else {
        format!(
            "{}% ({} · {:.1}W) · {}",
            raw.level,
            ma_str,
            watt_abs,
            temp_parts.join(" · ")
        )
    };

    // Format Compact Subtitle (Row 2 when collapsed)
    let act_short = match active_drain_pct_h {
        Some(v) if active_drain_is_est => format!("~{:.1}%/j", v),
        Some(v) => format!("{:.1}%/j", v),
        None => "--".to_string(),
    };
    let idle_short = match idle_drain_pct_h {
        Some(v) => format!("{:.1}%/j", v),
        None => "--".to_string(),
    };
    let ds_short = match deep_sleep_pct {
        Some(v) => format!("{:.0}%", v),
        None => "--".to_string(),
    };

    let notif_compact = if is_charging {
        let est_str = est_minutes
            .map(|m| format!("Penuh ~{}", format_duration_min(m)))
            .unwrap_or_else(|| "Mengisi daya".to_string());
        format!("{} · {:.0} mV · Rata2 +{:.0} mA", est_str, raw.voltage_mv, avg_current_ma.abs())
    } else {
        format!(
            "Aktif {} · Idle {} · Deep Sleep {}",
            act_short, idle_short, ds_short
        )
    };

    // Format Expanded BigTextStyle (FKM-style telemetry)
    let arus_label = if is_charging {
        format!(
            "Arus Masuk: +{} mA (+{:.2} W) · {:.0} mV (Rata2 +{:.0} mA)",
            raw.signed_ma.abs() as i32,
            watt_abs,
            raw.voltage_mv,
            avg_current_ma.abs()
        )
    } else {
        format!(
            "Arus Keluar: -{} mA (-{:.2} W) · {:.0} mV (Rata2 -{:.0} mA)",
            raw.signed_ma.abs() as i32,
            watt_abs,
            raw.voltage_mv,
            avg_current_ma.abs()
        )
    };

    let mut all_temps = vec![format!("Bat {:.1}°C", raw.temp_c)];
    if cfg.show_gpu_temp {
        if let Some(gt) = raw.gpu_temp_c {
            all_temps.push(format!("GPU {:.1}°C", gt));
        }
    }
    if cfg.show_cpu_temp {
        if let Some(ct) = raw.cpu_temp_c {
            all_temps.push(format!("CPU {:.1}°C", ct));
        }
    }
    let suhu_line = format!("Suhu: {}", all_temps.join(" · "));

    let sot_line = format!(
        "Aktif (SoT): {} · -{:.0}% ({})",
        format_duration_ms(session.screen_on_ms),
        session.active_drop_pct,
        act_short
    );
    let idle_line = format!(
        "Idle (Screen Off): {} · -{:.0}% ({})",
        format_duration_ms(session.screen_off_ms),
        session.idle_drop_pct,
        idle_short
    );
    let ds_line = format!(
        "Deep Sleep: {} ({}) · Awake Off: {}",
        format_duration_ms(session.deep_sleep_ms),
        ds_short,
        format_duration_ms(session.awake_off_ms)
    );
    let est_line = if is_charging {
        match est_minutes {
            Some(m) => format!("Estimasi Penuh: ~{} (kapasitas {:.0} mAh)", format_duration_min(m), cap_mah),
            None => format!("Status: {} (kapasitas {:.0} mAh)", raw.status, cap_mah),
        }
    } else {
        match est_minutes {
            Some(m) => format!("Estimasi Sisa: ~{} (kapasitas {:.0} mAh)", format_duration_min(m), cap_mah),
            None => format!("Status: {} (kapasitas {:.0} mAh)", raw.status, cap_mah),
        }
    };

    let notif_big = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        arus_label, suhu_line, sot_line, idle_line, ds_line, est_line
    );

    BatMonSnapshot {
        level: raw.level,
        status: raw.status.clone(),
        is_charging,
        screen_on,
        current_ma: raw.signed_ma,
        voltage_mv: raw.voltage_mv,
        power_watts,
        capacity_mah: cap_mah,
        battery_temp_c: raw.temp_c,
        gpu_temp_c: raw.gpu_temp_c,
        cpu_temp_c: raw.cpu_temp_c,
        gpu_sensor_name: paths.gpu_sensor_name.clone(),
        cpu_sensor_name: paths.cpu_sensor_name.clone(),
        session: session.clone(),
        active_drain_pct_h,
        active_drain_is_est,
        idle_drain_pct_h,
        deep_sleep_pct,
        est_minutes,
        avg_current_ma,
        notif_title,
        notif_compact,
        notif_big,
        notif_active: false,
        last_error: None,
    }
}

pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{}j {}m", hours, mins)
    } else if mins > 0 {
        format!("{}m {}d", mins, secs)
    } else {
        format!("{}d", secs)
    }
}

pub fn format_duration_min(total_min: u64) -> String {
    let h = total_min / 60;
    let m = total_min % 60;
    if h > 0 {
        format!("{}j {}m", h, m)
    } else {
        format!("{}m", m)
    }
}

fn normalize_temp(raw: f32) -> Option<f32> {
    let t = if raw > 1000.0 {
        raw / 1000.0
    } else if raw > 150.0 {
        raw / 10.0
    } else {
        raw
    };
    if (5.0..=125.0).contains(&t) {
        Some(t)
    } else {
        None
    }
}

fn discover_sensors(shell: &mut RootShell) -> SensorPaths {
    let script = r#"
echo "===CAP==="
_c=""
for _p in /sys/class/power_supply/battery/charge_full /sys/class/power_supply/battery/charge_full_design /sys/class/power_supply/bms/charge_full; do
  if [ -r "$_p" ]; then
    IFS= read -r _c < "$_p" 2>/dev/null
    [ -n "$_c" ] && [ "$_c" != "0" ] && break
  fi
done
echo "$_c"

echo "===KGSL==="
if [ -r /sys/class/kgsl/kgsl-3d0/temp ]; then
  IFS= read -r _kt < /sys/class/kgsl/kgsl-3d0/temp 2>/dev/null
  echo "/sys/class/kgsl/kgsl-3d0/temp|$_kt"
fi

echo "===THERM==="
for _z in /sys/class/thermal/thermal_zone*; do
  [ -r "$_z/temp" ] || continue
  IFS= read -r _ty < "$_z/type" 2>/dev/null
  IFS= read -r _tv < "$_z/temp" 2>/dev/null
  [ -n "$_ty" ] && [ -n "$_tv" ] && echo "$_z/temp|$_ty|$_tv"
done

echo "===BL==="
for _b in /sys/class/backlight/*/brightness /sys/class/leds/lcd-backlight/brightness; do
  if [ -r "$_b" ]; then
    echo "$_b"
    break
  fi
done
"#;

    let out = shell.exec(script).stdout;
    let mut section = "";
    let mut capacity_mah = 4500.0_f32;
    let mut gpu_temp_path: Option<String> = None;
    let mut gpu_sensor_name = "GPU".to_string();
    let mut cpu_temp_path: Option<String> = None;
    let mut cpu_sensor_name = "CPU".to_string();
    let mut backlight_path: Option<String> = None;

    for raw_line in out.lines() {
        let line = raw_line.trim();
        if line.starts_with("===") && line.ends_with("===") {
            section = line;
            continue;
        }
        if line.is_empty() {
            continue;
        }
        match section {
            "===CAP===" => {
                if let Ok(v) = line.parse::<f32>() {
                    let mah = if v > 50_000.0 { v / 1000.0 } else { v };
                    if (1500.0..=15000.0).contains(&mah) {
                        capacity_mah = mah;
                    }
                }
            }
            "===KGSL===" => {
                let mut sp = line.split('|');
                let p = sp.next().unwrap_or("");
                let tv = sp.next().unwrap_or("").parse::<f32>().unwrap_or(0.0);
                if !p.is_empty() && normalize_temp(tv).is_some() {
                    gpu_temp_path = Some(p.to_string());
                    gpu_sensor_name = "Adreno KGSL".to_string();
                }
            }
            "===THERM===" => {
                let mut sp = line.split('|');
                let path = sp.next().unwrap_or("");
                let name = sp.next().unwrap_or("");
                let tv = sp.next().unwrap_or("").parse::<f32>().unwrap_or(0.0);
                if path.is_empty() || normalize_temp(tv).is_none() {
                    continue;
                }
                let lower = name.to_ascii_lowercase();

                if gpu_temp_path.is_none()
                    && (lower.contains("gpuss")
                        || lower.contains("gpu")
                        || lower.contains("mali")
                        || lower.contains("adreno")
                        || lower.contains("g3d")
                        || lower.contains("kgsl"))
                {
                    gpu_temp_path = Some(path.to_string());
                    gpu_sensor_name = name.to_string();
                }

                if cpu_temp_path.is_none()
                    && (lower.contains("cpu-0-0")
                        || lower.contains("cpu0")
                        || lower.contains("mtktscpu")
                        || lower.contains("cpu-1-0")
                        || lower.contains("cpuss")
                        || lower.contains("tsens_tz_sensor")
                        || lower.contains("soc")
                        || lower.contains("cpu"))
                    && !lower.contains("gpu")
                {
                    cpu_temp_path = Some(path.to_string());
                    cpu_sensor_name = name.to_string();
                }
            }
            "===BL===" => {
                if backlight_path.is_none() {
                    backlight_path = Some(line.to_string());
                }
            }
            _ => {}
        }
    }

    // Probe which sysfs nodes can be read directly via std::fs (zero-su fast path)
    let direct_battery_ok = read_sysfs_direct("/sys/class/power_supply/battery/capacity").is_some()
        && read_sysfs_direct("/sys/class/power_supply/battery/status").is_some()
        && read_sysfs_direct("/sys/class/power_supply/battery/temp").is_some()
        && read_sysfs_direct("/sys/class/power_supply/battery/voltage_now").is_some()
        && read_sysfs_direct("/sys/class/power_supply/battery/current_now").is_some();
    let direct_gpu_ok = gpu_temp_path
        .as_deref()
        .and_then(read_sysfs_direct)
        .is_some();
    let direct_cpu_ok = cpu_temp_path
        .as_deref()
        .and_then(read_sysfs_direct)
        .is_some();

    SensorPaths {
        gpu_temp_path,
        gpu_sensor_name,
        cpu_temp_path,
        cpu_sensor_name,
        backlight_path,
        capacity_mah,
        direct_battery_ok,
        direct_gpu_ok,
        direct_cpu_ok,
    }
}

fn finalize_raw_sample(
    level: i32,
    status: String,
    raw_t: f32,
    raw_v: f32,
    raw_i: f32,
    raw_gt: Option<f32>,
    raw_ct: Option<f32>,
    raw_bl: Option<i32>,
) -> RawSample {
    let temp_c = if raw_t > 100.0 { raw_t / 10.0 } else { raw_t };
    let voltage_mv = if raw_v > 10_000.0 { raw_v / 1000.0 } else { raw_v };
    let abs_ma = if raw_i.abs() > 20_000.0 {
        raw_i.abs() / 1000.0
    } else {
        raw_i.abs()
    };

    // Normalize sign cleanly regardless of OEM polarity:
    // Charging => +mA (Arus Masuk), Discharging/Not charging => -mA (Arus Keluar)
    let signed_ma = if status.eq_ignore_ascii_case("Charging") {
        abs_ma
    } else if status.eq_ignore_ascii_case("Full") {
        if abs_ma < 10.0 { 0.0 } else { abs_ma }
    } else {
        -abs_ma
    };

    RawSample {
        level,
        status,
        temp_c,
        voltage_mv,
        signed_ma,
        gpu_temp_c: raw_gt.and_then(normalize_temp),
        cpu_temp_c: raw_ct.and_then(normalize_temp),
        fallback_screen_on: raw_bl.map(|b| b > 0),
    }
}

fn poll_sensors(
    shell: &mut RootShell,
    paths: &SensorPaths,
    cfg: &BatMonConfig,
    has_bridge: bool,
) -> RawSample {
    let want_gpu = cfg.show_gpu_temp && paths.gpu_temp_path.is_some();
    let want_cpu = cfg.show_cpu_temp && paths.cpu_temp_path.is_some();
    let want_bl = !has_bridge && paths.backlight_path.is_some();

    // Fast path: pure native std::fs reads (0 su wakeups, microseconds of CPU time)
    let mut direct_bat: Option<(i32, String, f32, f32, f32)> = None;
    if paths.direct_battery_ok {
        if let (Some(l), Some(s), Some(t), Some(v), Some(i)) = (
            read_sysfs_direct("/sys/class/power_supply/battery/capacity")
                .and_then(|x| x.parse::<i32>().ok()),
            read_sysfs_direct("/sys/class/power_supply/battery/status"),
            read_sysfs_direct("/sys/class/power_supply/battery/temp")
                .and_then(|x| x.parse::<f32>().ok()),
            read_sysfs_direct("/sys/class/power_supply/battery/voltage_now")
                .and_then(|x| x.parse::<f32>().ok()),
            read_sysfs_direct("/sys/class/power_supply/battery/current_now")
                .and_then(|x| x.parse::<f32>().ok()),
        ) {
            direct_bat = Some((l, s, t, v, i));
        }
    }

    let direct_gt = if want_gpu && paths.direct_gpu_ok {
        paths
            .gpu_temp_path
            .as_deref()
            .and_then(read_sysfs_direct)
            .and_then(|x| x.parse::<f32>().ok())
    } else {
        None
    };

    let direct_ct = if want_cpu && paths.direct_cpu_ok {
        paths
            .cpu_temp_path
            .as_deref()
            .and_then(read_sysfs_direct)
            .and_then(|x| x.parse::<f32>().ok())
    } else {
        None
    };

    let need_su_bat = direct_bat.is_none();
    let need_su_gpu = want_gpu && direct_gt.is_none();
    let need_su_cpu = want_cpu && direct_ct.is_none();

    if !need_su_bat && !need_su_gpu && !need_su_cpu && !want_bl {
        let (l, s, t, v, i) = direct_bat.unwrap();
        return finalize_raw_sample(l, s, t, v, i, direct_gt, direct_ct, None);
    }

    // Fallback: batch only the SELinux-restricted nodes into one lightweight shell read
    let mut script = String::with_capacity(512);
    script.push_str("_l=0; _s=Unknown; _t=0; _v=0; _i=0; _gt=''; _ct=''; _bl='';");
    if need_su_bat {
        script.push_str(
            " [ -r /sys/class/power_supply/battery/capacity ] && IFS= read -r _l < /sys/class/power_supply/battery/capacity; \
             [ -r /sys/class/power_supply/battery/status ] && IFS= read -r _s < /sys/class/power_supply/battery/status; \
             [ -r /sys/class/power_supply/battery/temp ] && IFS= read -r _t < /sys/class/power_supply/battery/temp; \
             [ -r /sys/class/power_supply/battery/voltage_now ] && IFS= read -r _v < /sys/class/power_supply/battery/voltage_now; \
             [ -r /sys/class/power_supply/battery/current_now ] && IFS= read -r _i < /sys/class/power_supply/battery/current_now;",
        );
    }
    if need_su_gpu {
        if let Some(ref gp) = paths.gpu_temp_path {
            script.push_str(&format!(" [ -r '{}' ] && IFS= read -r _gt < '{}';", gp, gp));
        }
    }
    if need_su_cpu {
        if let Some(ref cp) = paths.cpu_temp_path {
            script.push_str(&format!(" [ -r '{}' ] && IFS= read -r _ct < '{}';", cp, cp));
        }
    }
    if want_bl {
        if let Some(ref bp) = paths.backlight_path {
            script.push_str(&format!(" [ -r '{}' ] && IFS= read -r _bl < '{}';", bp, bp));
        }
    }
    script.push_str(" echo \"$_l|$_s|$_t|$_v|$_i|$_gt|$_ct|$_bl\"");

    let out = shell.exec(&script).stdout;
    let line = out.lines().next().unwrap_or("").trim();
    let mut sp = line.split('|');
    let su_l = sp.next().unwrap_or("0").trim().parse::<i32>().unwrap_or(0);
    let su_s = sp.next().unwrap_or("Unknown").trim().to_string();
    let su_t = sp.next().unwrap_or("0").trim().parse::<f32>().unwrap_or(0.0);
    let su_v = sp.next().unwrap_or("0").trim().parse::<f32>().unwrap_or(0.0);
    let su_i = sp.next().unwrap_or("0").trim().parse::<f32>().unwrap_or(0.0);
    let su_gt = sp.next().unwrap_or("").trim().parse::<f32>().ok();
    let su_ct = sp.next().unwrap_or("").trim().parse::<f32>().ok();
    let su_bl = sp.next().unwrap_or("").trim().parse::<i32>().ok();

    let (level, status, raw_t, raw_v, raw_i) = direct_bat.unwrap_or((su_l, su_s, su_t, su_v, su_i));
    finalize_raw_sample(
        level,
        status,
        raw_t,
        raw_v,
        raw_i,
        direct_gt.or(su_gt),
        direct_ct.or(su_ct),
        su_bl,
    )
}

fn load_persisted(shell: &mut RootShell) -> Option<PersistedBatMon> {
    if let Ok(raw) = std::fs::read_to_string(BATMON_STATE_FILE) {
        if let Ok(parsed) = serde_json::from_str(raw.trim()) {
            return Some(parsed);
        }
    }
    let raw = shell
        .exec(&format!("cat '{}' 2>/dev/null", BATMON_STATE_FILE))
        .stdout;
    serde_json::from_str(raw.trim()).ok()
}

fn save_persisted(shell: &mut RootShell, config: &BatMonConfig, session: &BatMonSession) {
    let data = PersistedBatMon {
        config: config.clone(),
        session: session.clone(),
    };
    if let Ok(json) = serde_json::to_string(&data) {
        let tmp_path = format!("{}.tmp", BATMON_STATE_FILE);
        if std::fs::write(&tmp_path, &json).is_ok()
            && std::fs::rename(&tmp_path, BATMON_STATE_FILE).is_ok()
        {
            return;
        }
        let escaped = json.replace('\'', "'\\''");
        let _ = shell.exec(&format!(
            "printf '%s' '{}' > '{}' 2>/dev/null",
            escaped, BATMON_STATE_FILE
        ));
    }
}
