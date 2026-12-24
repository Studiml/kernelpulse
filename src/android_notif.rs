#[cfg(target_os = "android")]
use jni::objects::{GlobalRef, JObject, JValue};
#[cfg(target_os = "android")]
use jni::JavaVM;
#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, Ordering};

pub const NOTIF_ID: i32 = 1001;
pub const CHANNEL_ID: &str = "kernelpulse_batmon_silent_v1";
pub const CHANNEL_NAME: &str = "KernelPulse Battery Monitor (Senyap)";

#[derive(Clone, Copy, Debug)]
pub struct ClockSample {
    pub screen_on: bool,
    pub elapsed_realtime_ms: u64,
    pub uptime_ms: u64,
}

#[cfg(target_os = "android")]
pub struct AndroidBridge {
    vm: JavaVM,
    activity: GlobalRef,
    app_context: GlobalRef,
    power_manager: Option<GlobalRef>,
    fg_service_class: Option<GlobalRef>,
    channel_ready: AtomicBool,
}

#[cfg(target_os = "android")]
impl AndroidBridge {
    /// Safely captures `JavaVM`, `ApplicationContext`, and caches the app-classloader
    /// `PulseForegroundService` `JClass` so native worker threads can invoke it without
    /// hitting the Android JNI Boot ClassLoader `ClassNotFoundException` trap.
    pub unsafe fn from_raw(
        vm_ptr: *mut std::ffi::c_void,
        activity_ptr: *mut std::ffi::c_void,
    ) -> Option<Self> {
        if vm_ptr.is_null() || activity_ptr.is_null() {
            return None;
        }
        let vm = JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM).ok()?;
        let (activity, app_context, power_manager, fg_service_class) = {
            let mut env = vm.attach_current_thread().ok()?;
            // ManuallyDrop prevents DeleteLocalRef on android-activity's owned global ref
            let act_ref = std::mem::ManuallyDrop::new(JObject::from_raw(
                activity_ptr as jni::sys::jobject,
            ));
            let activity = env.new_global_ref(&*act_ref).ok()?;

            // Prefer ApplicationContext so background service calls stay valid even if
            // NativeActivity is paused/recreated.
            let app_ctx_res: jni::errors::Result<Option<GlobalRef>> =
                env.with_local_frame(16, |env| {
                    let ctx = env
                        .call_method(
                            activity.as_obj(),
                            "getApplicationContext",
                            "()Landroid/content/Context;",
                            &[],
                        )?
                        .l()?;
                    if ctx.is_null() {
                        Ok(None)
                    } else {
                        Ok(Some(env.new_global_ref(&ctx)?))
                    }
                });
            let app_context = match app_ctx_res {
                Ok(Some(g)) => g,
                Ok(None) => activity.clone(),
                Err(_) => {
                    let _ = env.exception_clear();
                    activity.clone()
                }
            };

            // Cache PowerManager once to avoid getSystemService() overhead on every poll
            let pm_res: jni::errors::Result<Option<GlobalRef>> =
                env.with_local_frame(16, |env| {
                    let svc = env.new_string("power")?;
                    let pm = env
                        .call_method(
                            app_context.as_obj(),
                            "getSystemService",
                            "(Ljava/lang/String;)Ljava/lang/Object;",
                            &[JValue::Object(svc.as_ref())],
                        )?
                        .l()?;
                    if pm.is_null() {
                        Ok(None)
                    } else {
                        Ok(Some(env.new_global_ref(&pm)?))
                    }
                });
            let power_manager = match pm_res {
                Ok(opt) => opt,
                Err(_) => {
                    let _ = env.exception_clear();
                    None
                }
            };

            // Load com.kernelpulse.PulseForegroundService through the APK's PathClassLoader
            // (FindClass from native std::thread only sees the system boot classloader).
            let fg_res: jni::errors::Result<Option<GlobalRef>> =
                env.with_local_frame(24, |env| {
                    let cl = env
                        .call_method(
                            activity.as_obj(),
                            "getClassLoader",
                            "()Ljava/lang/ClassLoader;",
                            &[],
                        )?
                        .l()?;
                    if cl.is_null() {
                        return Ok(None);
                    }
                    let cls_name = env.new_string("com.kernelpulse.PulseForegroundService")?;
                    let cls_obj = env
                        .call_method(
                            &cl,
                            "loadClass",
                            "(Ljava/lang/String;)Ljava/lang/Class;",
                            &[JValue::Object(cls_name.as_ref())],
                        )?
                        .l()?;
                    if cls_obj.is_null() {
                        return Ok(None);
                    }
                    Ok(Some(env.new_global_ref(&cls_obj)?))
                });
            let fg_service_class = match fg_res {
                Ok(opt) => opt,
                Err(_) => {
                    let _ = env.exception_clear();
                    None
                }
            };

            (activity, app_context, power_manager, fg_service_class)
        };
        Some(Self {
            vm,
            activity,
            app_context,
            power_manager,
            fg_service_class,
            channel_ready: AtomicBool::new(false),
        })
    }

    /// Reads exact Android `PowerManager.isInteractive()` + `SystemClock.elapsedRealtime()` / `uptimeMillis()`.
    pub fn sample_clock_and_screen(&self) -> Option<ClockSample> {
        let mut env = self.vm.attach_current_thread().ok()?;
        let res: jni::errors::Result<ClockSample> = env.with_local_frame(16, |env| {
            let rt = env
                .call_static_method("android/os/SystemClock", "elapsedRealtime", "()J", &[])?
                .j()?;
            let up = env
                .call_static_method("android/os/SystemClock", "uptimeMillis", "()J", &[])?
                .j()?;

            let screen_on = if let Some(ref pm) = self.power_manager {
                env.call_method(pm.as_obj(), "isInteractive", "()Z", &[])?.z()?
            } else {
                true
            };

            Ok(ClockSample {
                screen_on,
                elapsed_realtime_ms: rt.max(0) as u64,
                uptime_ms: up.max(0) as u64,
            })
        });
        match res {
            Ok(sample) => Some(sample),
            Err(_) => {
                let _ = env.exception_clear();
                None
            }
        }
    }

    fn ensure_channel(&self, env: &mut jni::JNIEnv<'_>, nm: &JObject<'_>) -> jni::errors::Result<()> {
        if self.channel_ready.load(Ordering::Relaxed) {
            return Ok(());
        }
        let ch_id = env.new_string(CHANNEL_ID)?;
        let ch_name = env.new_string(CHANNEL_NAME)?;
        // IMPORTANCE_LOW = 2 (Silent: no sound, no vibration, no heads-up pop-up)
        let chan = env.new_object(
            "android/app/NotificationChannel",
            "(Ljava/lang/String;Ljava/lang/CharSequence;I)V",
            &[
                JValue::Object(ch_id.as_ref()),
                JValue::Object(ch_name.as_ref()),
                JValue::Int(2),
            ],
        )?;

        if let Ok(desc) = env.new_string(
            "Notifikasi senyap & persisten untuk memantau arus baterai, suhu GPU/CPU, dan idle drain.",
        ) {
            if env
                .call_method(
                    &chan,
                    "setDescription",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(desc.as_ref())],
                )
                .is_err()
            {
                let _ = env.exception_clear();
            }
        } else {
            let _ = env.exception_clear();
        }

        let null_obj = JObject::null();
        if env
            .call_method(
                &chan,
                "setSound",
                "(Landroid/net/Uri;Landroid/media/AudioAttributes;)V",
                &[JValue::Object(&null_obj), JValue::Object(&null_obj)],
            )
            .is_err()
        {
            let _ = env.exception_clear();
        }
        if env
            .call_method(&chan, "enableVibration", "(Z)V", &[JValue::Bool(0)])
            .is_err()
        {
            let _ = env.exception_clear();
        }
        if env
            .call_method(&chan, "enableLights", "(Z)V", &[JValue::Bool(0)])
            .is_err()
        {
            let _ = env.exception_clear();
        }
        if env
            .call_method(&chan, "setShowBadge", "(Z)V", &[JValue::Bool(0)])
            .is_err()
        {
            let _ = env.exception_clear();
        }
        // VISIBILITY_PUBLIC = 1
        if env
            .call_method(&chan, "setLockscreenVisibility", "(I)V", &[JValue::Int(1)])
            .is_err()
        {
            let _ = env.exception_clear();
        }

        env.call_method(
            nm,
            "createNotificationChannel",
            "(Landroid/app/NotificationChannel;)V",
            &[JValue::Object(&chan)],
        )?
        .v()?;

        self.channel_ready.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Returns the live status of `PulseForegroundService` for diagnostics in notification/heartbeat.
    #[allow(dead_code)]
    pub fn fgs_status(&self) -> &'static str {
        let Some(ref fg_cls) = self.fg_service_class else {
            return "NO_DEX_CLASS";
        };
        let mut env = match self.vm.attach_current_thread() {
            Ok(e) => e,
            Err(_) => return "JNI_ERR",
        };
        let res: jni::errors::Result<i32> = env.with_local_frame(16, |env| {
            let cls_obj = env.new_local_ref(fg_cls.as_obj())?;
            let cls: jni::objects::JClass<'_> = cls_obj.into();
            env.call_static_method(&cls, "getStatusCode", "()I", &[])?.i()
        });
        match res {
            Ok(1) => "FGS:ON",
            Ok(2) => "FGS:STARTING",
            Ok(0) => "FGS:IDLE",
            Ok(-1) => "FGS:NO_MANIFEST",
            Ok(-2) => "FGS:BLOCKED",
            Ok(-3) => "FGS:PERM_ERR",
            Ok(_) => "FGS:UNK",
            Err(_) => {
                let _ = env.exception_clear();
                "FGS:CALL_ERR"
            }
        }
    }

    fn try_post_via_foreground_service(
        &self,
        env: &mut jni::JNIEnv<'_>,
        title: &str,
        compact_text: &str,
        big_text: &str,
        sub_text: &str,
        charging: bool,
        accent_argb: u32,
    ) -> bool {
        let Some(ref fg_cls) = self.fg_service_class else {
            return false;
        };
        let res: jni::errors::Result<()> = env.with_local_frame(32, |env| {
            let cls_obj = env.new_local_ref(fg_cls.as_obj())?;
            let cls: jni::objects::JClass<'_> = cls_obj.into();
            let j_title = env.new_string(title)?;
            let j_compact = env.new_string(compact_text)?;
            let j_big = env.new_string(big_text)?;
            let j_sub = env.new_string(sub_text)?;
            let charging_bool: jni::sys::jboolean = if charging { 1 } else { 0 };

            env.call_static_method(
                &cls,
                "startOrUpdate",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZI)V",
                &[
                    JValue::Object(self.app_context.as_obj()),
                    JValue::Object(j_title.as_ref()),
                    JValue::Object(j_compact.as_ref()),
                    JValue::Object(j_big.as_ref()),
                    JValue::Object(j_sub.as_ref()),
                    JValue::Bool(charging_bool),
                    JValue::Int(accent_argb as i32),
                ],
            )?
            .v()?;
            Ok(())
        });

        match res {
            Ok(()) => true,
            Err(_) => {
                let _ = env.exception_clear();
                false
            }
        }
    }

    fn try_stop_foreground_service(&self, env: &mut jni::JNIEnv<'_>) -> bool {
        let Some(ref fg_cls) = self.fg_service_class else {
            return false;
        };
        let res: jni::errors::Result<()> = env.with_local_frame(16, |env| {
            let cls_obj = env.new_local_ref(fg_cls.as_obj())?;
            let cls: jni::objects::JClass<'_> = cls_obj.into();
            env.call_static_method(
                &cls,
                "stopServiceSafe",
                "(Landroid/content/Context;)V",
                &[JValue::Object(self.app_context.as_obj())],
            )?
            .v()?;
            Ok(())
        });

        match res {
            Ok(()) => true,
            Err(_) => {
                let _ = env.exception_clear();
                false
            }
        }
    }

    /// Checks via Android NotificationManager.getActiveNotifications() whether NOTIF_ID
    /// is still present in the status bar / notification shade.
    pub fn is_notification_active(&self) -> Option<bool> {
        let mut env = match self.vm.attach_current_thread() {
            Ok(e) => e,
            Err(_) => return None,
        };
        let res: jni::errors::Result<Option<bool>> = env.with_local_frame(24, |env| {
            let svc = env.new_string("notification")?;
            let nm = env
                .call_method(
                    self.app_context.as_obj(),
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(svc.as_ref())],
                )?
                .l()?;
            if nm.is_null() {
                return Ok(None);
            }
            let active = env
                .call_method(
                    &nm,
                    "getActiveNotifications",
                    "()[Landroid/service/notification/StatusBarNotification;",
                    &[],
                )?
                .l()?;
            if active.is_null() {
                return Ok(Some(false));
            }
            let arr: jni::objects::JObjectArray<'_> = active.into();
            let len = env.get_array_length(&arr)?;
            let mut found = false;
            for i in 0..len {
                let sbn = env.get_object_array_element(&arr, i)?;
                if sbn.is_null() {
                    continue;
                }
                let id = env.call_method(&sbn, "getId", "()I", &[])?.i()?;
                if id == NOTIF_ID {
                    found = true;
                    break;
                }
            }
            Ok(Some(found))
        });

        match res {
            Ok(v) => v,
            Err(_) => {
                let _ = env.exception_clear();
                None
            }
        }
    }

    /// Posts or updates the silent ongoing FKM-style battery monitor notification.
    pub fn post_notification(
        &self,
        title: &str,
        compact_text: &str,
        big_text: &str,
        sub_text: &str,
        charging: bool,
        accent_argb: u32,
    ) -> Result<(), String> {
        let mut env = self
            .vm
            .attach_current_thread()
            .map_err(|e| format!("JNI attach gagal: {}", e))?;

        if self.try_post_via_foreground_service(
            &mut env,
            title,
            compact_text,
            big_text,
            sub_text,
            charging,
            accent_argb,
        ) {
            return Ok(());
        }

        let res: jni::errors::Result<()> = env.with_local_frame(96, |env| {
            let svc = env.new_string("notification")?;
            let nm = env
                .call_method(
                    self.app_context.as_obj(),
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(svc.as_ref())],
                )?
                .l()?;
            if nm.is_null() {
                return Ok(());
            }

            self.ensure_channel(env, &nm)?;

            let ch_id = env.new_string(CHANNEL_ID)?;
            let builder = env.new_object(
                "android/app/Notification$Builder",
                "(Landroid/content/Context;Ljava/lang/String;)V",
                &[
                    JValue::Object(self.activity.as_obj()),
                    JValue::Object(ch_id.as_ref()),
                ],
            )?;

            // Standard built-in Android drawable icons (safe API 1..35)
            let icon_field = if charging {
                "ic_lock_idle_charging"
            } else {
                "ic_dialog_info"
            };
            let icon_id = match env
                .get_static_field("android/R$drawable", icon_field, "I")
                .and_then(|v| v.i())
            {
                Ok(id) => id,
                Err(_) => {
                    let _ = env.exception_clear();
                    0x0108_009b_i32
                }
            };

            let _ = env.call_method(
                &builder,
                "setSmallIcon",
                "(I)Landroid/app/Notification$Builder;",
                &[JValue::Int(icon_id)],
            )?;

            let j_title = env.new_string(title)?;
            let _ = env.call_method(
                &builder,
                "setContentTitle",
                "(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;",
                &[JValue::Object(j_title.as_ref())],
            )?;

            let j_compact = env.new_string(compact_text)?;
            let _ = env.call_method(
                &builder,
                "setContentText",
                "(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;",
                &[JValue::Object(j_compact.as_ref())],
            )?;

            if !sub_text.is_empty() {
                if let Ok(j_sub) = env.new_string(sub_text) {
                    if env
                        .call_method(
                            &builder,
                            "setSubText",
                            "(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;",
                            &[JValue::Object(j_sub.as_ref())],
                        )
                        .is_err()
                    {
                        let _ = env.exception_clear();
                    }
                } else {
                    let _ = env.exception_clear();
                }
            }

            // Expanded multi-line BigTextStyle (FKM style)
            let style = env.new_object("android/app/Notification$BigTextStyle", "()V", &[])?;
            let j_big = env.new_string(big_text)?;
            let _ = env.call_method(
                &style,
                "bigText",
                "(Ljava/lang/CharSequence;)Landroid/app/Notification$BigTextStyle;",
                &[JValue::Object(j_big.as_ref())],
            )?;
            let _ = env.call_method(
                &style,
                "setBigContentTitle",
                "(Ljava/lang/CharSequence;)Landroid/app/Notification$BigTextStyle;",
                &[JValue::Object(j_title.as_ref())],
            )?;
            let _ = env.call_method(
                &builder,
                "setStyle",
                "(Landroid/app/Notification$Style;)Landroid/app/Notification$Builder;",
                &[JValue::Object(&style)],
            )?;

            // Silent, persistent (ongoing), alert-once, visible on lockscreen
            let _ = env.call_method(
                &builder,
                "setOngoing",
                "(Z)Landroid/app/Notification$Builder;",
                &[JValue::Bool(1)],
            )?;
            let _ = env.call_method(
                &builder,
                "setOnlyAlertOnce",
                "(Z)Landroid/app/Notification$Builder;",
                &[JValue::Bool(1)],
            )?;
            let _ = env.call_method(
                &builder,
                "setShowWhen",
                "(Z)Landroid/app/Notification$Builder;",
                &[JValue::Bool(0)],
            )?;
            let _ = env.call_method(
                &builder,
                "setVisibility",
                "(I)Landroid/app/Notification$Builder;",
                &[JValue::Int(1)],
            )?;
            if env
                .call_method(
                    &builder,
                    "setColor",
                    "(I)Landroid/app/Notification$Builder;",
                    &[JValue::Int(accent_argb as i32)],
                )
                .is_err()
            {
                let _ = env.exception_clear();
            }

            if let Ok(j_cat) = env.new_string("status") {
                if env
                    .call_method(
                        &builder,
                        "setCategory",
                        "(Ljava/lang/String;)Landroid/app/Notification$Builder;",
                        &[JValue::Object(j_cat.as_ref())],
                    )
                    .is_err()
                {
                    let _ = env.exception_clear();
                }
            } else {
                let _ = env.exception_clear();
            }

            // Tap notification -> open KernelPulse
            if let Ok(pm_val) = env.call_method(
                self.activity.as_obj(),
                "getPackageManager",
                "()Landroid/content/pm/PackageManager;",
                &[],
            ) {
                if let Ok(pm) = pm_val.l() {
                    if !pm.is_null() {
                        if let Ok(pkg_val) = env.call_method(
                            self.activity.as_obj(),
                            "getPackageName",
                            "()Ljava/lang/String;",
                            &[],
                        ) {
                            if let Ok(pkg_obj) = pkg_val.l() {
                                if let Ok(intent_val) = env.call_method(
                                    &pm,
                                    "getLaunchIntentForPackage",
                                    "(Ljava/lang/String;)Landroid/content/Intent;",
                                    &[JValue::Object(&pkg_obj)],
                                ) {
                                    if let Ok(intent_obj) = intent_val.l() {
                                        if !intent_obj.is_null() {
                                            // FLAG_IMMUTABLE (0x04000000) | FLAG_UPDATE_CURRENT (0x08000000)
                                            if let Ok(pi_val) = env.call_static_method(
                                                "android/app/PendingIntent",
                                                "getActivity",
                                                "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
                                                &[
                                                    JValue::Object(self.activity.as_obj()),
                                                    JValue::Int(0),
                                                    JValue::Object(&intent_obj),
                                                    JValue::Int(0x0C00_0000_i32),
                                                ],
                                            ) {
                                                if let Ok(pi_obj) = pi_val.l() {
                                                    if !pi_obj.is_null() {
                                                        let _ = env.call_method(
                                                            &builder,
                                                            "setContentIntent",
                                                            "(Landroid/app/PendingIntent;)Landroid/app/Notification$Builder;",
                                                            &[JValue::Object(&pi_obj)],
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let _ = env.exception_clear();

            let notif = env
                .call_method(&builder, "build", "()Landroid/app/Notification;", &[])?
                .l()?;
            if !notif.is_null() {
                env.call_method(
                    &nm,
                    "notify",
                    "(ILandroid/app/Notification;)V",
                    &[JValue::Int(NOTIF_ID), JValue::Object(&notif)],
                )?
                .v()?;
            }
            Ok(())
        });

        match res {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = env.exception_clear();
                Err(format!("Gagal kirim notifikasi Android: {}", e))
            }
        }
    }

    pub fn cancel_notification(&self) {
        if let Ok(mut env) = self.vm.attach_current_thread() {
            let _ = self.try_stop_foreground_service(&mut env);
            let res: jni::errors::Result<()> = env.with_local_frame(24, |env| {
                let svc = env.new_string("notification")?;
                let nm = env
                    .call_method(
                        self.app_context.as_obj(),
                        "getSystemService",
                        "(Ljava/lang/String;)Ljava/lang/Object;",
                        &[JValue::Object(svc.as_ref())],
                    )?
                    .l()?;
                if !nm.is_null() {
                    env.call_method(&nm, "cancel", "(I)V", &[JValue::Int(NOTIF_ID)])?
                        .v()?;
                }
                Ok(())
            });
            if res.is_err() {
                let _ = env.exception_clear();
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
pub struct AndroidBridge;

#[cfg(not(target_os = "android"))]
impl AndroidBridge {
    pub fn sample_clock_and_screen(&self) -> Option<ClockSample> {
        None
    }

    pub fn post_notification(
        &self,
        _title: &str,
        _compact_text: &str,
        _big_text: &str,
        _sub_text: &str,
        _charging: bool,
        _accent_argb: u32,
    ) -> Result<(), String> {
        Ok(())
    }

    #[allow(dead_code)]
    pub fn fgs_status(&self) -> &'static str { "NON_ANDROID" }
    pub fn is_notification_active(&self) -> Option<bool> { None }
    pub fn cancel_notification(&self) {}
}
