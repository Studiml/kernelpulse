mod android_notif;
mod batmon;
mod kernel;
mod shell;
mod ui;

use android_notif::AndroidBridge;
use batmon::{format_duration_min, format_duration_ms, BatMonHandle};
use eframe::egui;
use egui::{Align2, Color32, FontId, Frame, Margin, Pos2, Rect, Rounding, Sense, Stroke, Vec2};
use kernel::{
    apply_zram_config, backup_boot_partition, flash_anykernel3, format_bytes, format_freq_khz,
    format_gpu_freq, load_profile_json, refresh_cluster_tunables, refresh_live, remove_boot_script,
    save_boot_script, save_profile_json, scan_initial, DeviceSnapshot, KcalInfo, KernelProfile,
};
use shell::{FileEntry, RootShell};
use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use ui::{
    apply_theme, card, draw_icon, material_switch, metric_bar, pill_button, section_header,
    setting_row, sparkline, stat_box, AccentTheme, IconKind, Palette,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Cpu,
    GpuBat,
    Memory,
    Tools,
}

#[derive(Clone, Debug)]
enum PickerTarget {
    CpuMin(usize),
    CpuMax(usize),
    CpuGov(usize),
    GpuMin,
    GpuMax,
    GpuGov,
    ZramSize,
    ZramAlgo,
    IoSched(usize),
    IoReadAhead(usize),
}

#[derive(Clone, Debug)]
struct PickerSheet {
    title: String,
    subtitle: String,
    options: Vec<(String, String)>,
    current_raw: String,
    target: PickerTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilePickerMode {
    FlashZip,
    ImportProfile,
    BackupDir,
}

struct FilePickerState {
    open: bool,
    loading: bool,
    mode: FilePickerMode,
    current_dir: String,
    entries: Vec<FileEntry>,
    error: Option<String>,
}

impl Default for FilePickerState {
    fn default() -> Self {
        Self {
            open: false,
            loading: false,
            mode: FilePickerMode::FlashZip,
            current_dir: "/sdcard/Download".to_string(),
            entries: Vec::new(),
            error: None,
        }
    }
}

enum UiAction {
    RefreshNow,
    CycleAccent,
    OpenPicker(PickerSheet),
    ApplyPicker {
        target: PickerTarget,
        value: String,
    },
    ToggleCore(usize, bool),
    ApplyTweak {
        path: String,
        value: String,
        label: String,
    },
    ToggleFastCharge(bool),
    ToggleCharging(bool),
    ApplyZramNow,
    ApplyVmTweak {
        path: String,
        value: String,
        label: String,
    },
    ApplyKcal,
    ResetKcal,
    ToggleWakelock(usize, bool),
    SaveBootScript,
    RemoveBootScript,
    ExportProfile,
    OpenFilePicker(FilePickerMode),
    FilePickerNavigate(String),
    FilePickerSelectFile(String),
    FilePickerSelectCurrentDir,
    RunBootBackup,
    RunFlashZip,
    ToggleBatNotif(bool),
    ToggleBatNotifGpu(bool),
    ToggleBatNotifCpu(bool),
    ToggleBatNotifAutoReset(bool),
    SetBatNotifInterval(u64),
    ResetBatMonSession,
}

enum WorkerCmd {
    Init,
    RefreshLive {
        include_tunables: bool,
        notify_toast: bool,
    },
    ApplyPicker {
        target: PickerTarget,
        value: String,
    },
    ToggleCore {
        id: usize,
        online: bool,
    },
    ApplyTweak {
        path: String,
        value: String,
        label: String,
    },
    ToggleFastCharge(bool),
    ToggleCharging(bool),
    ApplyZram {
        size_mb: u64,
        algo: String,
    },
    ApplyVmTweak {
        path: String,
        value: String,
        label: String,
    },
    ApplyKcal(KcalInfo),
    ToggleWakelock {
        idx: usize,
        block: bool,
    },
    SaveBootScript {
        tweaks: BTreeMap<String, String>,
        zram_cfg: Option<(u64, String)>,
    },
    RemoveBootScript,
    ExportProfile(KernelProfile),
    ImportProfile(String),
    ListDir {
        dir: String,
        fallback: Option<String>,
    },
    RunBootBackup(String),
    RunFlashZip(String),
}

enum WorkerEvt {
    InitialReady(Box<DeviceSnapshot>),
    LiveUpdate {
        snap: Box<DeviceSnapshot>,
        toast: Option<(String, bool)>,
    },
    DirListed {
        dir: String,
        entries: Vec<FileEntry>,
        error: Option<String>,
    },
    OpFinished {
        snap: Option<Box<DeviceSnapshot>>,
        toast: Option<(String, bool)>,
        applied_tweaks: Vec<(String, String)>,
        zram_applied: Option<(u64, String)>,
        clear_tunable_edits: bool,
        flash_log: Option<String>,
        sync_vm: bool,
        sync_zram_targets: Option<(u64, String)>,
    },
}

fn spawn_worker(ctx: egui::Context, cmd_rx: Receiver<WorkerCmd>, evt_tx: Sender<WorkerEvt>) {
    thread::spawn(move || {
        let mut shell: Option<RootShell> = None;
        let mut snap = DeviceSnapshot::default();

        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                WorkerCmd::Init => {
                    let mut sh = RootShell::new();
                    let mut initial = scan_initial(&mut sh);
                    let _ = evt_tx.send(WorkerEvt::InitialReady(Box::new(initial.clone())));
                    ctx.request_repaint();

                    // Load governor tunables asynchronously after initial screen is already interactive
                    refresh_cluster_tunables(&mut sh, &mut initial);
                    let _ = evt_tx.send(WorkerEvt::LiveUpdate {
                        snap: Box::new(initial.clone()),
                        toast: None,
                    });
                    ctx.request_repaint();

                    snap = initial;
                    shell = Some(sh);
                }
                other => {
                    let sh = shell.get_or_insert_with(RootShell::new);
                    match other {
                        WorkerCmd::Init => {}
                        WorkerCmd::RefreshLive {
                            include_tunables,
                            notify_toast,
                        } => {
                            refresh_live(sh, &mut snap);
                            if include_tunables {
                                refresh_cluster_tunables(sh, &mut snap);
                            }
                            let _ = evt_tx.send(WorkerEvt::LiveUpdate {
                                snap: Box::new(snap.clone()),
                                toast: if notify_toast {
                                    Some(("Data sensor diperbarui".to_string(), true))
                                } else {
                                    None
                                },
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ApplyPicker { target, value } => {
                            let mut applied = Vec::new();
                            let mut clear_tun = false;
                            let mut toast = None;
                            let mut do_live = false;

                            match target {
                                PickerTarget::CpuMin(idx) => {
                                    if let Some(p) = snap
                                        .clusters
                                        .get(idx)
                                        .map(|c| format!("{}/scaling_min_freq", c.policy_path))
                                    {
                                        if sh.write_file(&p, &value) {
                                            applied.push((p, value));
                                            do_live = true;
                                            toast = Some(("CPU Min diterapkan".to_string(), true));
                                        } else {
                                            toast = Some(("Gagal menulis CPU Min".to_string(), false));
                                        }
                                    }
                                }
                                PickerTarget::CpuMax(idx) => {
                                    if let Some(p) = snap
                                        .clusters
                                        .get(idx)
                                        .map(|c| format!("{}/scaling_max_freq", c.policy_path))
                                    {
                                        if sh.write_file(&p, &value) {
                                            applied.push((p, value));
                                            do_live = true;
                                            toast = Some(("CPU Max diterapkan".to_string(), true));
                                        } else {
                                            toast = Some(("Gagal menulis CPU Max".to_string(), false));
                                        }
                                    }
                                }
                                PickerTarget::CpuGov(idx) => {
                                    if let Some(p) = snap
                                        .clusters
                                        .get(idx)
                                        .map(|c| format!("{}/scaling_governor", c.policy_path))
                                    {
                                        if sh.write_file(&p, &value) {
                                            applied.push((p, value.clone()));
                                            refresh_live(sh, &mut snap);
                                            refresh_cluster_tunables(sh, &mut snap);
                                            clear_tun = true;
                                            toast = Some((format!("Governor: {}", value), true));
                                        } else {
                                            toast = Some(("Gagal mengubah governor".to_string(), false));
                                        }
                                    }
                                }
                                PickerTarget::GpuMin => {
                                    let p = snap.gpu.min_path.clone();
                                    if sh.write_file(&p, &value) {
                                        applied.push((p, value));
                                        do_live = true;
                                        toast = Some(("GPU Min diterapkan".to_string(), true));
                                    } else {
                                        toast = Some(("Gagal menulis GPU Min".to_string(), false));
                                    }
                                }
                                PickerTarget::GpuMax => {
                                    let p = snap.gpu.max_path.clone();
                                    if sh.write_file(&p, &value) {
                                        applied.push((p, value));
                                        do_live = true;
                                        toast = Some(("GPU Max diterapkan".to_string(), true));
                                    } else {
                                        toast = Some(("Gagal menulis GPU Max".to_string(), false));
                                    }
                                }
                                PickerTarget::GpuGov => {
                                    let p = snap.gpu.gov_path.clone();
                                    if sh.write_file(&p, &value) {
                                        applied.push((p, value.clone()));
                                        do_live = true;
                                        toast = Some((format!("GPU Governor: {}", value), true));
                                    } else {
                                        toast = Some(("Gagal mengubah GPU Governor".to_string(), false));
                                    }
                                }
                                PickerTarget::IoSched(idx) => {
                                    let p_opt = snap.blocks.get(idx).map(|b| b.sched_path.clone());
                                    if let Some(p) = p_opt {
                                        if sh.write_file(&p, &value) {
                                            if let Some(blk) = snap.blocks.get_mut(idx) {
                                                blk.scheduler = value.clone();
                                            }
                                            applied.push((p, value.clone()));
                                            toast = Some((format!("I/O Scheduler: {}", value), true));
                                        } else {
                                            toast = Some(("Gagal mengubah I/O Scheduler".to_string(), false));
                                        }
                                    }
                                }
                                PickerTarget::IoReadAhead(idx) => {
                                    let p_opt = snap.blocks.get(idx).map(|b| b.ra_path.clone());
                                    if let Some(p) = p_opt {
                                        if sh.write_file(&p, &value) {
                                            if let Some(blk) = snap.blocks.get_mut(idx) {
                                                blk.read_ahead_kb = value.clone();
                                            }
                                            applied.push((p, value.clone()));
                                            toast = Some((format!("Read-Ahead: {} KB", value), true));
                                        } else {
                                            toast = Some(("Gagal mengubah Read-Ahead".to_string(), false));
                                        }
                                    }
                                }
                                PickerTarget::ZramSize | PickerTarget::ZramAlgo => {}
                            }

                            if do_live {
                                refresh_live(sh, &mut snap);
                            }
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: clear_tun,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ToggleCore { id, online } => {
                            let p = format!("/sys/devices/system/cpu/cpu{}/online", id);
                            let v = if online { "1" } else { "0" };
                            let mut applied = Vec::new();
                            let toast = if sh.write_file(&p, v) {
                                applied.push((p, v.to_string()));
                                refresh_live(sh, &mut snap);
                                Some((
                                    format!("CPU {} {}", id, if online { "Online" } else { "Offline" }),
                                    true,
                                ))
                            } else {
                                Some((format!("CPU {} tidak dapat diubah", id), false))
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ApplyTweak { path, value, label } => {
                            let mut applied = Vec::new();
                            let toast = if sh.write_file(&path, &value) {
                                applied.push((path, value.clone()));
                                refresh_cluster_tunables(sh, &mut snap);
                                Some((format!("{} = {}", label, value), true))
                            } else {
                                Some((format!("Gagal set {}", label), false))
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ToggleFastCharge(on) => {
                            let mut applied = Vec::new();
                            let toast = if let Some(p) = snap.battery.fast_charge_path.clone() {
                                let v = if on { "1" } else { "0" };
                                if sh.write_file(&p, v) {
                                    applied.push((p, v.to_string()));
                                    refresh_live(sh, &mut snap);
                                    Some((
                                        format!("USB Fast Charge {}", if on { "Aktif" } else { "Mati" }),
                                        true,
                                    ))
                                } else {
                                    Some(("Gagal mengubah Fast Charge".to_string(), false))
                                }
                            } else {
                                None
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ToggleCharging(enable) => {
                            let toast = if let Some(p) = snap.battery.charge_ctrl_path.clone() {
                                let v = if p.contains("input_suspend") {
                                    if enable { "0" } else { "1" }
                                } else if enable {
                                    "1"
                                } else {
                                    "0"
                                };
                                if sh.write_file(&p, v) {
                                    refresh_live(sh, &mut snap);
                                    Some((
                                        if enable {
                                            "Pengisian daya dilanjutkan".to_string()
                                        } else {
                                            "Pengisian daya dijeda".to_string()
                                        },
                                        true,
                                    ))
                                } else {
                                    Some(("Gagal mengubah kontrol pengisian".to_string(), false))
                                }
                            } else {
                                None
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ApplyZram { size_mb, algo } => {
                            let (toast, zram_applied) = match apply_zram_config(sh, size_mb, &algo) {
                                Ok(msg) => {
                                    refresh_live(sh, &mut snap);
                                    (Some((msg, true)), Some((size_mb, algo)))
                                }
                                Err(e) => (Some((e, false)), None),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ApplyVmTweak { path, value, label } => {
                            let mut applied = Vec::new();
                            let mut sync_vm = false;
                            let toast = if sh.write_file(&path, &value) {
                                applied.push((path, value.clone()));
                                refresh_live(sh, &mut snap);
                                sync_vm = true;
                                Some((format!("{} = {}", label, value), true))
                            } else {
                                Some((format!("Gagal mengubah {}", label), false))
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ApplyKcal(k) => {
                            let mut applied = Vec::new();
                            let toast = if k.present {
                                let rgb = format!("{} {} {}", k.r, k.g, k.b);
                                let p_en = format!("{}/kcal_enable", k.base_path);
                                let p_rgb = format!("{}/kcal", k.base_path);
                                let p_sat = format!("{}/kcal_sat", k.base_path);
                                let p_val = format!("{}/kcal_val", k.base_path);
                                let p_cont = format!("{}/kcal_cont", k.base_path);
                                let ok = sh.write_file(&p_en, "1") && sh.write_file(&p_rgb, &rgb);
                                let _ = sh.write_file(&p_sat, &k.sat.to_string());
                                let _ = sh.write_file(&p_val, &k.val.to_string());
                                let _ = sh.write_file(&p_cont, &k.cont.to_string());
                                if ok {
                                    snap.kcal = k.clone();
                                    applied.push((p_en, "1".to_string()));
                                    applied.push((p_rgb, rgb));
                                    applied.push((p_sat, k.sat.to_string()));
                                    applied.push((p_val, k.val.to_string()));
                                    applied.push((p_cont, k.cont.to_string()));
                                    Some(("Kalibrasi KCAL diterapkan".to_string(), true))
                                } else {
                                    Some(("Gagal menerapkan KCAL".to_string(), false))
                                }
                            } else {
                                None
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: None,
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ToggleWakelock { idx, block } => {
                            let mut applied = Vec::new();
                            let info = snap
                                .wakelocks
                                .get(idx)
                                .map(|wl| (wl.path.clone(), wl.name.clone()));
                            let toast = if let Some((p, wl_name)) = info {
                                let val = if block { "N" } else { "Y" };
                                if sh.write_file(&p, val) {
                                    if let Some(wl) = snap.wakelocks.get_mut(idx) {
                                        wl.blocked = block;
                                    }
                                    applied.push((p, val.to_string()));
                                    Some((
                                        format!(
                                            "{}: {}",
                                            wl_name,
                                            if block { "Diblokir" } else { "Normal" }
                                        ),
                                        true,
                                    ))
                                } else {
                                    Some(("Gagal mengubah wakelock".to_string(), false))
                                }
                            } else {
                                None
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::SaveBootScript { tweaks, zram_cfg } => {
                            let toast = match save_boot_script(sh, &tweaks, zram_cfg) {
                                Ok(msg) => {
                                    snap.boot_script_active = true;
                                    Some((msg, true))
                                }
                                Err(e) => Some((e, false)),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::RemoveBootScript => {
                            let toast = match remove_boot_script(sh) {
                                Ok(msg) => {
                                    snap.boot_script_active = false;
                                    Some((msg, true))
                                }
                                Err(e) => Some((e, false)),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ExportProfile(profile) => {
                            let toast = match save_profile_json(sh, "/sdcard/KernelPulse", &profile) {
                                Ok(msg) => Some((msg, true)),
                                Err(e) => Some((e, false)),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: None,
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ImportProfile(path) => {
                            let mut applied = Vec::new();
                            let mut zram_applied = None;
                            let mut sync_zram_targets = None;
                            let mut sync_vm = false;
                            let toast = match load_profile_json(sh, &path) {
                                Ok(prof) => {
                                    let mut ok_cnt = 0usize;
                                    for (k, v) in &prof.tweaks {
                                        if sh.write_file(k, v) {
                                            applied.push((k.clone(), v.clone()));
                                            ok_cnt += 1;
                                        }
                                    }
                                    if let Some(mb) = prof.zram_size_mb {
                                        let algo = prof.zram_algo.unwrap_or_else(|| "lz4".to_string());
                                        let _ = apply_zram_config(sh, mb, &algo);
                                        zram_applied = Some((mb, algo.clone()));
                                        sync_zram_targets = Some((mb, algo));
                                    }
                                    refresh_live(sh, &mut snap);
                                    refresh_cluster_tunables(sh, &mut snap);
                                    sync_vm = true;
                                    Some((
                                        format!("Profil '{}' diterapkan ({} tweak)", prof.name, ok_cnt),
                                        true,
                                    ))
                                }
                                Err(e) => Some((e, false)),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: Some(Box::new(snap.clone())),
                                toast,
                                applied_tweaks: applied,
                                zram_applied,
                                clear_tunable_edits: true,
                                flash_log: None,
                                sync_vm,
                                sync_zram_targets,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::ListDir { dir, fallback } => {
                            let (final_dir, entries, error) = match sh.list_dir(&dir) {
                                Ok(list) => (dir, list, None),
                                Err(e) => {
                                    if let Some(fb) = fallback {
                                        match sh.list_dir(&fb) {
                                            Ok(list) => (fb, list, None),
                                            Err(e2) => (fb, Vec::new(), Some(e2)),
                                        }
                                    } else {
                                        (dir, Vec::new(), Some(e))
                                    }
                                }
                            };
                            let _ = evt_tx.send(WorkerEvt::DirListed {
                                dir: final_dir,
                                entries,
                                error,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::RunBootBackup(dir) => {
                            let toast = match backup_boot_partition(sh, &dir) {
                                Ok(msg) => Some((msg, true)),
                                Err(e) => Some((e, false)),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: None,
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log: None,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                        WorkerCmd::RunFlashZip(zip_path) => {
                            let (flash_log, toast) = match flash_anykernel3(sh, &zip_path) {
                                Ok(log) => (
                                    Some(log),
                                    Some(("Flash selesai! Reboot jika diperlukan.".to_string(), true)),
                                ),
                                Err(err) => (
                                    Some(err),
                                    Some(("Flash gagal — cek log di bawah".to_string(), false)),
                                ),
                            };
                            let _ = evt_tx.send(WorkerEvt::OpFinished {
                                snap: None,
                                toast,
                                applied_tweaks: Vec::new(),
                                zram_applied: None,
                                clear_tunable_edits: false,
                                flash_log,
                                sync_vm: false,
                                sync_zram_targets: None,
                            });
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
    });
}

pub struct KernelPulseApp {
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvt>,
    batmon: BatMonHandle,
    loading: bool,
    refresh_in_flight: bool,
    busy_label: Option<String>,

    snap: DeviceSnapshot,
    tab: Tab,
    accent: AccentTheme,
    last_refresh_sent: Instant,
    auto_refresh: bool,

    cpu_hist: VecDeque<f32>,
    bat_ma_hist: VecDeque<f32>,

    picker: Option<PickerSheet>,
    file_picker: FilePickerState,

    // Pending ZRAM configuration (separate from live readout)
    zram_target_mb: u64,
    zram_target_algo: String,
    zram_applied_cfg: Option<(u64, String)>,

    // Editable inputs
    tunable_edits: BTreeMap<String, String>,
    vm_swappiness: String,
    vm_vfs: String,
    vm_dirty: String,
    vm_dirty_bg: String,
    applied_tweaks: BTreeMap<String, String>,

    // Tools state
    profile_name: String,
    backup_dir: String,
    selected_zip: String,
    flash_log: String,
    confirm_flash: bool,

    // Toast notification
    toast: Option<(String, Instant, bool)>,
}

impl KernelPulseApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        bridge: Option<Arc<AndroidBridge>>,
    ) -> Self {
        let accent = AccentTheme::Cyan;
        let pal = Palette::new(accent);
        apply_theme(&cc.egui_ctx, &pal);

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();

        // Spawn dedicated background worker thread — UI thread NEVER blocks on `su`!
        spawn_worker(cc.egui_ctx.clone(), cmd_rx, evt_tx);
        let _ = cmd_tx.send(WorkerCmd::Init);

        // Spawn independent FKM-style silent Battery Monitor & Notification thread
        let batmon = BatMonHandle::start(bridge);

        let mut snap = DeviceSnapshot::default();
        snap.system.device_model = "Memuat perangkat...".to_string();
        snap.system.kernel_short = "Memindai kernel...".to_string();

        Self {
            cmd_tx,
            evt_rx,
            batmon,
            loading: true,
            refresh_in_flight: false,
            busy_label: None,
            snap,
            tab: Tab::Dashboard,
            accent,
            last_refresh_sent: Instant::now(),
            auto_refresh: true,
            cpu_hist: VecDeque::with_capacity(32),
            bat_ma_hist: VecDeque::with_capacity(32),
            picker: None,
            file_picker: FilePickerState::default(),
            zram_target_mb: 2048,
            zram_target_algo: "lz4".to_string(),
            zram_applied_cfg: None,
            tunable_edits: BTreeMap::new(),
            vm_swappiness: String::new(),
            vm_vfs: String::new(),
            vm_dirty: String::new(),
            vm_dirty_bg: String::new(),
            applied_tweaks: BTreeMap::new(),
            profile_name: "daily_balanced".to_string(),
            backup_dir: "/sdcard/KernelPulse".to_string(),
            selected_zip: String::new(),
            flash_log: String::new(),
            confirm_flash: false,
            toast: None,
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>, ok: bool) {
        self.toast = Some((msg.into(), Instant::now(), ok));
    }

    fn push_history(&mut self) {
        if self.cpu_hist.len() >= 30 {
            self.cpu_hist.pop_front();
        }
        self.cpu_hist.push_back(self.snap.cpu_load_pct);

        if self.bat_ma_hist.len() >= 30 {
            self.bat_ma_hist.pop_front();
        }
        self.bat_ma_hist.push_back(self.snap.battery.current_ma.abs());
    }

    fn apply_snapshot_preserving_kcal(&mut self, incoming: DeviceSnapshot) {
        let prev_kcal = self.snap.kcal.clone();
        self.snap = incoming;
        if prev_kcal.present {
            self.snap.kcal = prev_kcal;
        }
    }

    fn drain_worker_events(&mut self) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvt::InitialReady(new_snap) => {
                    self.snap = *new_snap;
                    self.loading = false;
                    self.refresh_in_flight = false;
                    self.last_refresh_sent = Instant::now();

                    if self.snap.zram.disksize_mb > 0 {
                        self.zram_target_mb = self.snap.zram.disksize_mb;
                    }
                    if !self.snap.zram.algorithm.is_empty() {
                        self.zram_target_algo = self.snap.zram.algorithm.clone();
                    }
                    self.vm_swappiness = self.snap.zram.swappiness.clone();
                    self.vm_vfs = self.snap.zram.vfs_cache_pressure.clone();
                    self.vm_dirty = self.snap.zram.dirty_ratio.clone();
                    self.vm_dirty_bg = self.snap.zram.dirty_bg_ratio.clone();
                    self.push_history();
                }
                WorkerEvt::LiveUpdate { snap, toast } => {
                    self.apply_snapshot_preserving_kcal(*snap);
                    self.refresh_in_flight = false;
                    self.push_history();
                    if let Some((msg, ok)) = toast {
                        self.show_toast(msg, ok);
                    }
                }
                WorkerEvt::DirListed {
                    dir,
                    entries,
                    error,
                } => {
                    self.file_picker.loading = false;
                    self.file_picker.current_dir = dir;
                    self.file_picker.entries = entries;
                    self.file_picker.error = error;
                }
                WorkerEvt::OpFinished {
                    snap,
                    toast,
                    applied_tweaks,
                    zram_applied,
                    clear_tunable_edits,
                    flash_log,
                    sync_vm,
                    sync_zram_targets,
                } => {
                    self.busy_label = None;
                    if let Some(s) = snap {
                        self.apply_snapshot_preserving_kcal(*s);
                        self.push_history();
                    }
                    for (k, v) in applied_tweaks {
                        self.applied_tweaks.insert(k, v);
                    }
                    if let Some(cfg) = zram_applied {
                        self.zram_applied_cfg = Some(cfg);
                    }
                    if let Some((mb, algo)) = sync_zram_targets {
                        self.zram_target_mb = mb;
                        self.zram_target_algo = algo;
                    }
                    if clear_tunable_edits {
                        self.tunable_edits.clear();
                    }
                    if sync_vm {
                        self.vm_swappiness = self.snap.zram.swappiness.clone();
                        self.vm_vfs = self.snap.zram.vfs_cache_pressure.clone();
                        self.vm_dirty = self.snap.zram.dirty_ratio.clone();
                        self.vm_dirty_bg = self.snap.zram.dirty_bg_ratio.clone();
                    }
                    if let Some(log) = flash_log {
                        self.flash_log = log;
                    }
                    if let Some((msg, ok)) = toast {
                        self.show_toast(msg, ok);
                    }
                }
            }
        }
    }

    fn handle_actions(&mut self, ctx: &egui::Context, actions: Vec<UiAction>) {
        for act in actions {
            match act {
                UiAction::RefreshNow => {
                    if !self.refresh_in_flight && self.busy_label.is_none() {
                        self.refresh_in_flight = true;
                        self.last_refresh_sent = Instant::now();
                        let _ = self.cmd_tx.send(WorkerCmd::RefreshLive {
                            include_tunables: true,
                            notify_toast: true,
                        });
                    }
                }
                UiAction::CycleAccent => {
                    self.accent = self.accent.next();
                    let pal = Palette::new(self.accent);
                    apply_theme(ctx, &pal);
                    let c = self.accent.color();
                    let argb = ((c.a() as u32) << 24)
                        | ((c.r() as u32) << 16)
                        | ((c.g() as u32) << 8)
                        | (c.b() as u32);
                    self.batmon.update_config(|cfg| cfg.accent_argb = argb);
                    self.show_toast(format!("Tema aksen: {}", self.accent.name()), true);
                }
                UiAction::OpenPicker(sheet) => {
                    self.picker = Some(sheet);
                }
                UiAction::ApplyPicker { target, value } => {
                    self.picker = None;
                    match target {
                        PickerTarget::ZramSize => {
                            if let Ok(mb) = value.parse::<u64>() {
                                self.zram_target_mb = mb;
                            }
                        }
                        PickerTarget::ZramAlgo => {
                            self.zram_target_algo = value;
                        }
                        other => {
                            let _ = self.cmd_tx.send(WorkerCmd::ApplyPicker {
                                target: other,
                                value,
                            });
                        }
                    }
                }
                UiAction::ToggleCore(id, online) => {
                    let _ = self.cmd_tx.send(WorkerCmd::ToggleCore { id, online });
                }
                UiAction::ApplyTweak { path, value, label } => {
                    let _ = self
                        .cmd_tx
                        .send(WorkerCmd::ApplyTweak { path, value, label });
                }
                UiAction::ToggleFastCharge(on) => {
                    let _ = self.cmd_tx.send(WorkerCmd::ToggleFastCharge(on));
                }
                UiAction::ToggleCharging(enable) => {
                    let _ = self.cmd_tx.send(WorkerCmd::ToggleCharging(enable));
                }
                UiAction::ApplyZramNow => {
                    self.busy_label = Some("Menerapkan konfigurasi ZRAM...".to_string());
                    let _ = self.cmd_tx.send(WorkerCmd::ApplyZram {
                        size_mb: self.zram_target_mb,
                        algo: self.zram_target_algo.clone(),
                    });
                }
                UiAction::ApplyVmTweak { path, value, label } => {
                    let _ = self
                        .cmd_tx
                        .send(WorkerCmd::ApplyVmTweak { path, value, label });
                }
                UiAction::ApplyKcal => {
                    let _ = self.cmd_tx.send(WorkerCmd::ApplyKcal(self.snap.kcal.clone()));
                }
                UiAction::ResetKcal => {
                    self.snap.kcal.r = 256;
                    self.snap.kcal.g = 256;
                    self.snap.kcal.b = 256;
                    self.snap.kcal.sat = 255;
                    self.snap.kcal.val = 255;
                    self.snap.kcal.cont = 255;
                    let _ = self.cmd_tx.send(WorkerCmd::ApplyKcal(self.snap.kcal.clone()));
                }
                UiAction::ToggleWakelock(idx, block) => {
                    let _ = self.cmd_tx.send(WorkerCmd::ToggleWakelock { idx, block });
                }
                UiAction::SaveBootScript => {
                    self.busy_label = Some("Menyimpan script Apply on Boot...".to_string());
                    let _ = self.cmd_tx.send(WorkerCmd::SaveBootScript {
                        tweaks: self.applied_tweaks.clone(),
                        zram_cfg: self.zram_applied_cfg.clone(),
                    });
                }
                UiAction::RemoveBootScript => {
                    self.busy_label = Some("Menghapus script boot...".to_string());
                    let _ = self.cmd_tx.send(WorkerCmd::RemoveBootScript);
                }
                UiAction::ExportProfile => {
                    let profile = KernelProfile {
                        name: self.profile_name.clone(),
                        version: 3,
                        tweaks: self.applied_tweaks.clone(),
                        zram_size_mb: self.zram_applied_cfg.as_ref().map(|(mb, _)| *mb),
                        zram_algo: self.zram_applied_cfg.as_ref().map(|(_, a)| a.clone()),
                    };
                    self.busy_label = Some("Menyimpan profil JSON...".to_string());
                    let _ = self.cmd_tx.send(WorkerCmd::ExportProfile(profile));
                }
                UiAction::OpenFilePicker(mode) => {
                    self.file_picker.open = true;
                    self.file_picker.loading = true;
                    self.file_picker.mode = mode;
                    self.file_picker.entries.clear();
                    self.file_picker.error = None;
                    let start = match mode {
                        FilePickerMode::FlashZip => "/sdcard/Download".to_string(),
                        FilePickerMode::ImportProfile => "/sdcard/KernelPulse".to_string(),
                        FilePickerMode::BackupDir => "/sdcard".to_string(),
                    };
                    self.file_picker.current_dir = start.clone();
                    let _ = self.cmd_tx.send(WorkerCmd::ListDir {
                        dir: start,
                        fallback: Some("/sdcard".to_string()),
                    });
                }
                UiAction::FilePickerNavigate(dir) => {
                    self.file_picker.loading = true;
                    self.file_picker.error = None;
                    let _ = self.cmd_tx.send(WorkerCmd::ListDir {
                        dir,
                        fallback: None,
                    });
                }
                UiAction::FilePickerSelectFile(path) => {
                    let mode = self.file_picker.mode;
                    self.file_picker.open = false;
                    match mode {
                        FilePickerMode::FlashZip => {
                            self.selected_zip = path;
                            self.confirm_flash = false;
                            self.show_toast("ZIP dipilih. Tekan Flash untuk memulai.", true);
                        }
                        FilePickerMode::ImportProfile => {
                            self.busy_label = Some("Menerapkan profil JSON...".to_string());
                            let _ = self.cmd_tx.send(WorkerCmd::ImportProfile(path));
                        }
                        FilePickerMode::BackupDir => {}
                    }
                }
                UiAction::FilePickerSelectCurrentDir => {
                    self.backup_dir = self.file_picker.current_dir.clone();
                    self.file_picker.open = false;
                    self.show_toast(format!("Folder backup: {}", self.backup_dir), true);
                }
                UiAction::RunBootBackup => {
                    self.busy_label = Some("Membackup partisi boot...".to_string());
                    let _ = self
                        .cmd_tx
                        .send(WorkerCmd::RunBootBackup(self.backup_dir.clone()));
                }
                UiAction::RunFlashZip => {
                    if self.selected_zip.is_empty() {
                        self.show_toast("Pilih file ZIP AnyKernel3 terlebih dahulu", false);
                    } else {
                        self.confirm_flash = false;
                        self.busy_label = Some("Flashing paket AnyKernel3...".to_string());
                        let _ = self
                            .cmd_tx
                            .send(WorkerCmd::RunFlashZip(self.selected_zip.clone()));
                    }
                }
                UiAction::ToggleBatNotif(on) => {
                    let c = self.accent.color();
                    let argb = ((c.a() as u32) << 24)
                        | ((c.r() as u32) << 16)
                        | ((c.g() as u32) << 8)
                        | (c.b() as u32);
                    self.batmon.update_config(|cfg| {
                        cfg.enabled = on;
                        cfg.accent_argb = argb;
                    });
                    self.show_toast(
                        if on {
                            "Notifikasi monitor baterai senyap diaktifkan"
                        } else {
                            "Notifikasi monitor baterai dimatikan"
                        },
                        true,
                    );
                }
                UiAction::ToggleBatNotifGpu(v) => {
                    self.batmon.update_config(|cfg| cfg.show_gpu_temp = v);
                }
                UiAction::ToggleBatNotifCpu(v) => {
                    self.batmon.update_config(|cfg| cfg.show_cpu_temp = v);
                }
                UiAction::ToggleBatNotifAutoReset(v) => {
                    self.batmon.update_config(|cfg| cfg.auto_reset_unplug = v);
                }
                UiAction::SetBatNotifInterval(secs) => {
                    self.batmon.update_config(|cfg| cfg.interval_secs = secs);
                    self.show_toast(format!("Interval update notifikasi: {} detik", secs), true);
                }
                UiAction::ResetBatMonSession => {
                    self.batmon.request_reset();
                    self.show_toast("Statistik sesi Active/Idle/Deep Sleep direset", true);
                }
            }
        }
    }

    fn render_top_bar(&self, ctx: &egui::Context, pal: &Palette, actions: &mut Vec<UiAction>) {
        let top_inset = if cfg!(target_os = "android") { 34.0 } else { 8.0 };
        egui::TopBottomPanel::top("top_bar")
            .frame(
                Frame::none()
                    .fill(pal.bg)
                    .inner_margin(Margin {
                        left: 14.0,
                        right: 14.0,
                        top: top_inset,
                        bottom: 10.0,
                    })
                    .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let (dot_r, _) =
                                ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            ui.painter().circle_filled(dot_r.center(), 4.5, pal.accent);
                            ui.label(
                                egui::RichText::new("KernelPulse")
                                    .size(18.0)
                                    .strong()
                                    .color(pal.text),
                            );
                        });
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                self.snap.system.device_model, self.snap.system.kernel_short
                            ))
                            .size(11.0)
                            .color(pal.text_dim),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (r_rect, r_resp) =
                            ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                        ui.painter()
                            .rect_filled(r_rect, Rounding::same(10.0), pal.surface_hi);
                        draw_icon(
                            ui.painter(),
                            r_rect.center(),
                            17.0,
                            IconKind::Refresh,
                            if self.refresh_in_flight {
                                pal.accent
                            } else {
                                pal.text
                            },
                        );
                        if r_resp.clicked() {
                            actions.push(UiAction::RefreshNow);
                        }

                        let (p_rect, p_resp) =
                            ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                        ui.painter()
                            .rect_filled(p_rect, Rounding::same(10.0), pal.surface_hi);
                        draw_icon(
                            ui.painter(),
                            p_rect.center(),
                            16.0,
                            IconKind::Palette,
                            pal.accent,
                        );
                        if p_resp.clicked() {
                            actions.push(UiAction::CycleAccent);
                        }

                        let (badge_col, badge_txt) = if self.loading {
                            (pal.accent, "SYNC")
                        } else if self.snap.system.is_rooted {
                            (pal.ok, "ROOT")
                        } else {
                            (pal.warn, "READ-ONLY")
                        };
                        Frame::none()
                            .fill(badge_col.gamma_multiply(0.16))
                            .stroke(Stroke::new(1.0_f32, badge_col.gamma_multiply(0.55)))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(8.0, 4.0))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(badge_txt)
                                        .size(10.5)
                                        .strong()
                                        .color(badge_col),
                                );
                            });
                    });
                });
            });
    }

    fn render_bottom_bar(&mut self, ctx: &egui::Context, pal: &Palette) {
        let bottom_inset = if cfg!(target_os = "android") { 16.0 } else { 8.0 };
        egui::TopBottomPanel::bottom("bottom_bar")
            .frame(
                Frame::none()
                    .fill(Color32::from_rgb(9, 11, 16))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin {
                        left: 6.0,
                        right: 6.0,
                        top: 8.0,
                        bottom: bottom_inset,
                    }),
            )
            .show(ctx, |ui| {
                let items = [
                    (Tab::Dashboard, IconKind::Dashboard, "Dash"),
                    (Tab::Cpu, IconKind::Cpu, "CPU"),
                    (Tab::GpuBat, IconKind::Gpu, "GPU"),
                    (Tab::Memory, IconKind::Memory, "Mem"),
                    (Tab::Tools, IconKind::Tools, "Tools"),
                ];
                let tab_w = (ui.available_width() / items.len() as f32).max(56.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (t, icon, label) in items {
                        let active = self.tab == t;
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(tab_w, 46.0), Sense::click());
                        let col = if active { pal.accent } else { pal.text_dim };

                        if active {
                            let pill = Rect::from_center_size(
                                Pos2::new(rect.center().x, rect.min.y + 15.0),
                                Vec2::new(46.0, 26.0),
                            );
                            ui.painter().rect_filled(
                                pill,
                                Rounding::same(13.0),
                                pal.accent.gamma_multiply(0.18),
                            );
                        }
                        draw_icon(
                            ui.painter(),
                            Pos2::new(rect.center().x, rect.min.y + 15.0),
                            18.0,
                            icon,
                            col,
                        );
                        ui.painter().text(
                            Pos2::new(rect.center().x, rect.max.y - 8.0),
                            Align2::CENTER_CENTER,
                            label,
                            FontId::proportional(11.0),
                            col,
                        );
                        if resp.clicked() {
                            self.tab = t;
                        }
                    }
                });
            });
    }

    fn render_dashboard(&self, ui: &mut egui::Ui, pal: &Palette) {
        if self.loading {
            card(ui, pal, |ui| {
                section_header(ui, IconKind::Bolt, "Menyiapkan Sensor Kernel...", pal);
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "Meminta izin root & membaca node sysfs di background thread.",
                    )
                    .size(12.5)
                    .color(pal.text_dim),
                );
            });
            return;
        }

        // 1. Hero KPI Grid
        ui.columns(3, |cols| {
            stat_box(
                &mut cols[0],
                "CPU Load",
                &format!("{:.0}%", self.snap.cpu_load_pct),
                &format!("{} core", self.snap.cores.len()),
                pal.accent,
                pal,
            );
            let bat_col = if self.snap.battery.level <= 20 {
                pal.danger
            } else if self.snap.battery.status == "Charging" {
                pal.ok
            } else {
                pal.text
            };
            stat_box(
                &mut cols[1],
                "Baterai",
                &format!("{}%", self.snap.battery.level),
                &format!("{:.0} mA", self.snap.battery.current_ma),
                bat_col,
                pal,
            );
            let temp_col = if self.snap.battery.temp_c >= 42.0 {
                pal.danger
            } else if self.snap.battery.temp_c >= 38.0 {
                pal.warn
            } else {
                pal.ok
            };
            stat_box(
                &mut cols[2],
                "Suhu",
                &format!("{:.1}°C", self.snap.battery.temp_c),
                &format!("{:.0} mV", self.snap.battery.voltage_mv),
                temp_col,
                pal,
            );
        });

        ui.add_space(10.0);

        // 2. CPU Live Sparkline + Clusters
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Cpu, "Aktivitas CPU Live", pal);
            ui.add_space(6.0);
            let hist: Vec<f32> = self.cpu_hist.iter().copied().collect();
            sparkline(ui, &hist, 0.0, 100.0, 74.0, pal.accent, pal);
            ui.add_space(8.0);

            for cl in &self.snap.clusters {
                let top = cl.avail_freqs.last().copied().unwrap_or(cl.max_freq).max(1);
                let frac = cl.cur_freq as f32 / top as f32;
                let right = format!("{} · {}", format_freq_khz(cl.cur_freq), cl.governor);
                metric_bar(ui, &cl.label, &right, frac, pal.accent, pal);
                ui.add_space(4.0);
            }
        });

        ui.add_space(10.0);

        // 3. RAM & Live ZRAM Overview
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Memory, "Memori & ZRAM Aktif", pal);
            ui.add_space(6.0);
            let ram_frac = if self.snap.ram.total_mb > 0 {
                self.snap.ram.used_mb as f32 / self.snap.ram.total_mb as f32
            } else {
                0.0
            };
            metric_bar(
                ui,
                "RAM Terpakai",
                &format!("{} / {} MB", self.snap.ram.used_mb, self.snap.ram.total_mb),
                ram_frac,
                pal.accent,
                pal,
            );
            ui.add_space(8.0);

            if self.snap.zram.present {
                let z = &self.snap.zram;
                let z_used = if z.orig_data_mb > 0.0 {
                    z.orig_data_mb
                } else {
                    z.swap_used_mb
                };
                let z_frac = if z.disksize_mb > 0 {
                    z_used / z.disksize_mb as f32
                } else {
                    0.0
                };
                let status_txt = if z.is_active && z.disksize_mb > 0 {
                    format!("{:.0} / {} MB ({})", z_used, z.disksize_mb, z.algorithm)
                } else {
                    "Nonaktif (0 MB)".to_string()
                };
                let z_col = if z.is_active { pal.ok } else { pal.text_dim };
                metric_bar(ui, "ZRAM Aktif", &status_txt, z_frac, z_col, pal);
                if z.is_active && z.comp_ratio > 0.1 {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "Kompresi: {:.0} MB asli → {:.0} MB di RAM (rasio {:.2}x)",
                            z.orig_data_mb, z.compr_data_mb, z.comp_ratio
                        ))
                        .size(11.5)
                        .color(pal.text_dim),
                    );
                }
            }
        });

        ui.add_space(10.0);

        // 4. Battery Current Sparkline
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Battery, "Grafik Arus Baterai (mA)", pal);
            ui.add_space(6.0);
            let hist: Vec<f32> = self.bat_ma_hist.iter().copied().collect();
            let max_ma = hist.iter().copied().fold(500.0_f32, f32::max) * 1.15;
            let col = if self.snap.battery.status == "Charging" {
                pal.ok
            } else {
                pal.warn
            };
            sparkline(ui, &hist, 0.0, max_ma, 64.0, col, pal);
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "Status: {} · Kesehatan: {} · Uptime: {}",
                    self.snap.battery.status, self.snap.battery.health, self.snap.system.uptime
                ))
                .size(11.5)
                .color(pal.text_dim),
            );

            let (bm, bm_cfg) = self.batmon.snapshot_and_config();
            ui.add_space(6.0);
            let act_s = match bm.active_drain_pct_h {
                Some(v) if bm.active_drain_is_est => format!("~{:.1}%/j", v),
                Some(v) => format!("{:.1}%/j", v),
                None => "--".to_string(),
            };
            let idle_s = bm
                .idle_drain_pct_h
                .map(|v| format!("{:.1}%/j", v))
                .unwrap_or_else(|| "--".to_string());
            let ds_s = bm
                .deep_sleep_pct
                .map(|v| format!("{:.0}%", v))
                .unwrap_or_else(|| "--".to_string());
            let gpu_t = bm
                .gpu_temp_c
                .map(|t| format!(" · GPU {:.0}°C", t))
                .unwrap_or_default();
            let notif_tag = if bm_cfg.enabled { "Notif ON" } else { "Notif OFF" };
            let notif_col = if bm_cfg.enabled { pal.ok } else { pal.text_dim };

            Frame::none()
                .fill(pal.surface_hi)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "Aktif {} · Idle {} · Deep Sleep {}{}",
                                act_s, idle_s, ds_s, gpu_t
                            ))
                            .size(11.5)
                            .color(pal.text),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(notif_tag)
                                    .size(10.5)
                                    .strong()
                                    .color(notif_col),
                            );
                        });
                    });
                });
        });

        ui.add_space(10.0);

        // 5. Device & Kernel Info Card
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Shield, "Informasi Sistem", pal);
            ui.add_space(6.0);
            let android_soc = format!(
                "Android {} · {}",
                self.snap.system.android_ver, self.snap.system.soc
            );
            let rows = [
                ("Perangkat", self.snap.system.device_model.as_str()),
                ("Android / SoC", android_soc.as_str()),
                ("SELinux", self.snap.system.selinux.as_str()),
                ("Root", self.snap.system.root_provider.as_str()),
                (
                    "Apply on Boot",
                    if self.snap.boot_script_active {
                        "Aktif (/data/adb/service.d)"
                    } else {
                        "Tidak aktif (default sistem)"
                    },
                ),
            ];
            for (k, v) in rows {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(k).size(12.0).color(pal.text_dim));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(v).size(12.0).color(pal.text));
                    });
                });
            }
            if !self.snap.system.kernel_ver.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(&self.snap.system.kernel_ver)
                        .size(10.5)
                        .color(pal.text_dim),
                );
            }
        });
    }

    fn render_cpu(&mut self, ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<UiAction>) {
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Cpu, "Status Core CPU", pal);
            ui.add_space(6.0);
            let cols = 4.min(self.snap.cores.len().max(1));
            egui::Grid::new("core_grid")
                .num_columns(cols)
                .spacing([8.0, 8.0])
                .show(ui, |ui| {
                    for (i, core) in self.snap.cores.iter().enumerate() {
                        let label = format!(
                            "C{}\n{}",
                            core.id,
                            if core.online {
                                format!("{}M", core.cur_freq / 1000)
                            } else {
                                "OFF".to_string()
                            }
                        );
                        if pill_button(ui, &label, core.online, pal.accent, pal) {
                            if core.id > 0 {
                                actions.push(UiAction::ToggleCore(core.id, !core.online));
                            }
                        }
                        if (i + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                });
        });

        ui.add_space(10.0);

        for idx in 0..self.snap.clusters.len() {
            let cl = self.snap.clusters[idx].clone();
            card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&cl.label).size(14.0).strong().color(pal.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format_freq_khz(cl.cur_freq))
                                .size(13.0)
                                .strong()
                                .color(pal.accent),
                        );
                    });
                });
                ui.add_space(6.0);

                if setting_row(
                    ui,
                    "Frekuensi Minimum",
                    "Batas bawah clock cluster",
                    &format_freq_khz(cl.min_freq),
                    pal,
                ) {
                    let opts = cl
                        .avail_freqs
                        .iter()
                        .map(|&f| (format_freq_khz(f), f.to_string()))
                        .collect();
                    actions.push(UiAction::OpenPicker(PickerSheet {
                        title: format!("CPU Min · Cluster {}", idx),
                        subtitle: cl.label.clone(),
                        options: opts,
                        current_raw: cl.min_freq.to_string(),
                        target: PickerTarget::CpuMin(idx),
                    }));
                }

                ui.add_space(6.0);

                if setting_row(
                    ui,
                    "Frekuensi Maksimum",
                    "Batas atas performa cluster",
                    &format_freq_khz(cl.max_freq),
                    pal,
                ) {
                    let opts = cl
                        .avail_freqs
                        .iter()
                        .map(|&f| (format_freq_khz(f), f.to_string()))
                        .collect();
                    actions.push(UiAction::OpenPicker(PickerSheet {
                        title: format!("CPU Max · Cluster {}", idx),
                        subtitle: cl.label.clone(),
                        options: opts,
                        current_raw: cl.max_freq.to_string(),
                        target: PickerTarget::CpuMax(idx),
                    }));
                }

                ui.add_space(6.0);

                if setting_row(
                    ui,
                    "CPU Governor",
                    "Algoritma penjadwalan frekuensi",
                    &cl.governor,
                    pal,
                ) {
                    let opts = cl
                        .avail_governors
                        .iter()
                        .map(|g| (g.clone(), g.clone()))
                        .collect();
                    actions.push(UiAction::OpenPicker(PickerSheet {
                        title: format!("Governor · Cluster {}", idx),
                        subtitle: cl.label.clone(),
                        options: opts,
                        current_raw: cl.governor.clone(),
                        target: PickerTarget::CpuGov(idx),
                    }));
                }

                if !cl.tunables.is_empty() {
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!("Governor Tunables ({})", cl.tunables.len()))
                            .size(12.5)
                            .color(pal.accent),
                    )
                    .id_salt(format!("tun_cl_{}", idx))
                    .show(ui, |ui| {
                        for (t_name, t_path, t_val) in &cl.tunables {
                            let buf = self
                                .tunable_edits
                                .entry(t_path.clone())
                                .or_insert_with(|| t_val.clone());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(t_name).size(12.0).color(pal.text_dim));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button("Set").clicked() {
                                        actions.push(UiAction::ApplyTweak {
                                            path: t_path.clone(),
                                            value: buf.clone(),
                                            label: t_name.clone(),
                                        });
                                    }
                                    ui.add(egui::TextEdit::singleline(buf).desired_width(84.0));
                                });
                            });
                        }
                    });
                }
            });
            ui.add_space(10.0);
        }
    }

    fn render_gpu_battery(&self, ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<UiAction>) {
        card(ui, pal, |ui| {
            let gpu_title = if self.snap.gpu.present {
                format!("GPU · {}", self.snap.gpu.vendor)
            } else {
                "GPU".to_string()
            };
            section_header(ui, IconKind::Gpu, &gpu_title, pal);
            ui.add_space(6.0);

            if !self.snap.gpu.present {
                ui.label(
                    egui::RichText::new("Node sysfs GPU tidak ditemukan pada kernel ini.")
                        .size(12.5)
                        .color(pal.text_dim),
                );
            } else {
                let g = &self.snap.gpu;
                ui.columns(2, |cols| {
                    stat_box(
                        &mut cols[0],
                        "Clock Saat Ini",
                        &format_gpu_freq(g.cur_freq, g.freq_is_hz),
                        &g.governor,
                        pal.accent,
                        pal,
                    );
                    let load_s = g
                        .busy_pct
                        .map(|b| format!("{:.0}%", b))
                        .unwrap_or_else(|| "--".to_string());
                    stat_box(&mut cols[1], "Beban GPU", &load_s, "Real-time", pal.ok, pal);
                });
                ui.add_space(8.0);

                if !g.avail_freqs.is_empty() {
                    if setting_row(
                        ui,
                        "GPU Frekuensi Min",
                        "Clock minimum saat idle",
                        &format_gpu_freq(g.min_freq, g.freq_is_hz),
                        pal,
                    ) {
                        let opts = g
                            .avail_freqs
                            .iter()
                            .map(|&f| (format_gpu_freq(f, g.freq_is_hz), f.to_string()))
                            .collect();
                        actions.push(UiAction::OpenPicker(PickerSheet {
                            title: "GPU Min Frequency".to_string(),
                            subtitle: g.vendor.clone(),
                            options: opts,
                            current_raw: g.min_freq.to_string(),
                            target: PickerTarget::GpuMin,
                        }));
                    }
                    ui.add_space(6.0);
                    if setting_row(
                        ui,
                        "GPU Frekuensi Max",
                        "Batas puncak performa grafis",
                        &format_gpu_freq(g.max_freq, g.freq_is_hz),
                        pal,
                    ) {
                        let opts = g
                            .avail_freqs
                            .iter()
                            .map(|&f| (format_gpu_freq(f, g.freq_is_hz), f.to_string()))
                            .collect();
                        actions.push(UiAction::OpenPicker(PickerSheet {
                            title: "GPU Max Frequency".to_string(),
                            subtitle: g.vendor.clone(),
                            options: opts,
                            current_raw: g.max_freq.to_string(),
                            target: PickerTarget::GpuMax,
                        }));
                    }
                }
                if !g.avail_governors.is_empty() {
                    ui.add_space(6.0);
                    if setting_row(
                        ui,
                        "GPU Governor",
                        "Kontrol penskalaan GPU",
                        &g.governor,
                        pal,
                    ) {
                        let opts = g
                            .avail_governors
                            .iter()
                            .map(|x| (x.clone(), x.clone()))
                            .collect();
                        actions.push(UiAction::OpenPicker(PickerSheet {
                            title: "GPU Governor".to_string(),
                            subtitle: g.vendor.clone(),
                            options: opts,
                            current_raw: g.governor.clone(),
                            target: PickerTarget::GpuGov,
                        }));
                    }
                }
            }
        });

        ui.add_space(10.0);

        card(ui, pal, |ui| {
            section_header(ui, IconKind::Battery, "Baterai & Pengisian Daya", pal);
            ui.add_space(6.0);
            let b = &self.snap.battery;
            ui.columns(2, |cols| {
                stat_box(
                    &mut cols[0],
                    "Arus Listrik",
                    &format!("{:.0} mA", b.current_ma),
                    &b.status,
                    pal.accent,
                    pal,
                );
                stat_box(
                    &mut cols[1],
                    "Tegangan & Suhu",
                    &format!("{:.1}°C", b.temp_c),
                    &format!("{:.0} mV · {}", b.voltage_mv, b.health),
                    pal.warn,
                    pal,
                );
            });

            if b.fast_charge_path.is_some() {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("USB Fast Charge").size(13.5).color(pal.text));
                        ui.label(
                            egui::RichText::new("Izinkan arus lebih tinggi via USB PC")
                                .size(11.0)
                                .color(pal.text_dim),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, b.fast_charge_on, pal.accent, pal).clicked() {
                            actions.push(UiAction::ToggleFastCharge(!b.fast_charge_on));
                        }
                    });
                });
            }

            if b.charge_ctrl_path.is_some() {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("Izinkan Pengisian Daya")
                                .size(13.5)
                                .color(pal.text),
                        );
                        ui.label(
                            egui::RichText::new("Matikan sementara untuk bypass/jeda cas")
                                .size(11.0)
                                .color(pal.text_dim),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, b.charging_enabled, pal.ok, pal).clicked() {
                            actions.push(UiAction::ToggleCharging(!b.charging_enabled));
                        }
                    });
                });
            }
        });

        ui.add_space(10.0);

        // FKM-Style Silent Battery Monitor & Persistent Notification Card
        card(ui, pal, |ui| {
            let (bm, bm_cfg) = self.batmon.snapshot_and_config();

            ui.horizontal(|ui| {
                section_header(
                    ui,
                    IconKind::Bell,
                    "Notifikasi Monitor Baterai (Senyap)",
                    pal,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (st_col, st_txt) = if bm_cfg.enabled {
                        (pal.ok, "AKTIF")
                    } else {
                        (pal.text_dim, "NONAKTIF")
                    };
                    Frame::none()
                        .fill(st_col.gamma_multiply(0.16))
                        .stroke(Stroke::new(1.0_f32, st_col.gamma_multiply(0.5)))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::symmetric(8.0, 3.0))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(st_txt)
                                    .size(10.0)
                                    .strong()
                                    .color(st_col),
                            );
                        });
                });
            });
            ui.add_space(6.0);

            // Main Silent Ongoing Notification Switch
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Notifikasi Persisten Senyap (ala FKM)")
                            .size(13.5)
                            .strong()
                            .color(pal.text),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Tanpa suara, getar, atau pop-up · Info arus, suhu Bat/GPU/CPU & idle drain",
                        )
                        .size(11.0)
                        .color(pal.text_dim),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if material_switch(ui, bm_cfg.enabled, pal.accent, pal).clicked() {
                        actions.push(UiAction::ToggleBatNotif(!bm_cfg.enabled));
                    }
                });
            });

            ui.add_space(10.0);

            // Live 2x2 FKM Telemetry KPI Grid
            let (arus_title, arus_val, arus_col) = if bm.is_charging {
                (
                    "Arus Masuk",
                    format!("+{:.0} mA", bm.current_ma.abs()),
                    pal.ok,
                )
            } else {
                (
                    "Arus Keluar",
                    format!("-{:.0} mA", bm.current_ma.abs()),
                    pal.warn,
                )
            };
            let arus_sub = format!(
                "{:.2} W · Rata2 {}{:.0} mA",
                bm.power_watts.abs(),
                if bm.is_charging { "+" } else { "-" },
                bm.avg_current_ma.abs()
            );

            let gpu_t_txt = bm
                .gpu_temp_c
                .map(|t| format!("GPU {:.1}°C", t))
                .unwrap_or_else(|| "GPU --".to_string());
            let cpu_t_txt = bm
                .cpu_temp_c
                .map(|t| format!("CPU {:.1}°C", t))
                .unwrap_or_else(|| "CPU --".to_string());
            let temp_col = if bm.battery_temp_c >= 42.0 {
                pal.danger
            } else if bm.battery_temp_c >= 38.0 {
                pal.warn
            } else {
                pal.accent
            };

            ui.columns(2, |cols| {
                stat_box(&mut cols[0], arus_title, &arus_val, &arus_sub, arus_col, pal);
                stat_box(
                    &mut cols[1],
                    "Suhu Bat · GPU · CPU",
                    &format!("Bat {:.1}°C", bm.battery_temp_c),
                    &format!("{} · {}", gpu_t_txt, cpu_t_txt),
                    temp_col,
                    pal,
                );
            });

            ui.add_space(6.0);

            let act_val = match bm.active_drain_pct_h {
                Some(v) if bm.active_drain_is_est => format!("~{:.1}%/j", v),
                Some(v) => format!("{:.1}%/j", v),
                None => "--".to_string(),
            };
            let act_sub = format!(
                "SoT {} · -{:.0}%",
                format_duration_ms(bm.session.screen_on_ms),
                bm.session.active_drop_pct
            );

            let idle_val = bm
                .idle_drain_pct_h
                .map(|v| format!("{:.1}%/j", v))
                .unwrap_or_else(|| "--".to_string());
            let ds_pct_txt = bm
                .deep_sleep_pct
                .map(|v| format!("{:.0}%", v))
                .unwrap_or_else(|| "--".to_string());
            let idle_sub = format!(
                "Off {} · DS {}",
                format_duration_ms(bm.session.screen_off_ms),
                ds_pct_txt
            );

            ui.columns(2, |cols| {
                stat_box(
                    &mut cols[0],
                    "Active Drain (SoT)",
                    &act_val,
                    &act_sub,
                    pal.accent,
                    pal,
                );
                stat_box(
                    &mut cols[1],
                    "Idle & Deep Sleep",
                    &idle_val,
                    &idle_sub,
                    pal.ok,
                    pal,
                );
            });

            ui.add_space(6.0);
            let est_txt = match (bm.is_charging, bm.est_minutes) {
                (true, Some(m)) => format!("Estimasi Penuh: ~{}", format_duration_min(m)),
                (false, Some(m)) => format!("Estimasi Sisa: ~{}", format_duration_min(m)),
                _ => format!("Status: {}", bm.status),
            };
            ui.label(
                egui::RichText::new(format!(
                    "{} · Deep Sleep {} · Awake Off {} · {:.0} mAh",
                    est_txt,
                    format_duration_ms(bm.session.deep_sleep_ms),
                    format_duration_ms(bm.session.awake_off_ms),
                    bm.capacity_mah
                ))
                .size(11.0)
                .color(pal.text_dim),
            );

            ui.add_space(10.0);

            // Toggles: GPU Temp, CPU Temp, Auto-Reset
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Tampilkan Suhu GPU di Notifikasi")
                            .size(12.5)
                            .color(pal.text),
                    );
                    ui.label(
                        egui::RichText::new(format!("Sensor terdeteksi: {}", bm.gpu_sensor_name))
                            .size(10.5)
                            .color(pal.text_dim),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if material_switch(ui, bm_cfg.show_gpu_temp, pal.accent, pal).clicked() {
                        actions.push(UiAction::ToggleBatNotifGpu(!bm_cfg.show_gpu_temp));
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Tampilkan Suhu CPU di Notifikasi")
                            .size(12.5)
                            .color(pal.text),
                    );
                    ui.label(
                        egui::RichText::new(format!("Sensor terdeteksi: {}", bm.cpu_sensor_name))
                            .size(10.5)
                            .color(pal.text_dim),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if material_switch(ui, bm_cfg.show_cpu_temp, pal.accent, pal).clicked() {
                        actions.push(UiAction::ToggleBatNotifCpu(!bm_cfg.show_cpu_temp));
                    }
                });
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new("Auto-Reset Sesi saat Cabut Charger (≥90%)")
                            .size(12.5)
                            .color(pal.text),
                    );
                    ui.label(
                        egui::RichText::new("Otomatis hitung ulang Active/Idle drain dari awal")
                            .size(10.5)
                            .color(pal.text_dim),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if material_switch(ui, bm_cfg.auto_reset_unplug, pal.ok, pal).clicked() {
                        actions.push(UiAction::ToggleBatNotifAutoReset(!bm_cfg.auto_reset_unplug));
                    }
                });
            });

            ui.add_space(8.0);

            // Interval selector + Reset Session button
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("Update (layar nyala):")
                        .size(11.5)
                        .color(pal.text_dim),
                );
                for secs in [2_u64, 3, 5, 10, 15] {
                    if pill_button(
                        ui,
                        &format!("{}d", secs),
                        bm_cfg.interval_secs == secs,
                        pal.accent,
                        pal,
                    ) {
                        actions.push(UiAction::SetBatNotifInterval(secs));
                    }
                }
                if pill_button(ui, "Reset Sesi", false, pal.warn, pal) {
                    actions.push(UiAction::ResetBatMonSession);
                }
            });

            ui.add_space(10.0);

            // Live Notification Preview Box
            Frame::none()
                .fill(Color32::from_rgb(8, 10, 14))
                .stroke(Stroke::new(1.0_f32, pal.border))
                .rounding(Rounding::same(10.0))
                .inner_margin(Margin::symmetric(10.0, 8.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        egui::RichText::new("PREVIEW NOTIFIKASI (EXPANDED)")
                            .size(10.0)
                            .strong()
                            .color(pal.accent),
                    );
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new(&bm.notif_title)
                            .size(12.5)
                            .strong()
                            .color(pal.text),
                    );
                    ui.label(
                        egui::RichText::new(&bm.notif_compact)
                            .size(11.0)
                            .color(pal.accent.gamma_multiply(0.9)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(&bm.notif_big)
                            .size(11.0)
                            .color(pal.text_dim),
                    );
                });

            if let Some(ref err) = bm.last_error {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("Catatan Notif: {}", err))
                        .size(11.0)
                        .color(pal.danger),
                );
            }
        });

        ui.add_space(10.0);

        card(ui, pal, |ui| {
            section_header(ui, IconKind::Thermometer, "Sensor Suhu (Thermal Zones)", pal);
            ui.add_space(6.0);
            if self.snap.thermals.is_empty() {
                ui.label(
                    egui::RichText::new("Tidak ada sensor thermal terbaca.").color(pal.text_dim),
                );
            } else {
                for tz in self.snap.thermals.iter().take(8) {
                    let frac = ((tz.temp_c - 20.0) / 65.0).clamp(0.0, 1.0);
                    let col = if tz.temp_c >= 55.0 {
                        pal.danger
                    } else if tz.temp_c >= 42.0 {
                        pal.warn
                    } else {
                        pal.ok
                    };
                    metric_bar(ui, &tz.name, &format!("{:.1}°C", tz.temp_c), frac, col, pal);
                    ui.add_space(4.0);
                }
            }
        });
    }

    fn render_memory(&mut self, ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<UiAction>) {
        card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                section_header(ui, IconKind::Memory, "ZRAM Status Saat Ini (Live)", pal);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let active = self.snap.zram.is_active && self.snap.zram.disksize_mb > 0;
                    let col = if active { pal.ok } else { pal.text_dim };
                    let txt = if active { "AKTIF" } else { "MATI" };
                    Frame::none()
                        .fill(col.gamma_multiply(0.16))
                        .stroke(Stroke::new(1.0_f32, col.gamma_multiply(0.5)))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(Margin::symmetric(8.0, 3.0))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(txt).size(10.5).strong().color(col));
                        });
                });
            });
            ui.add_space(8.0);

            if !self.snap.zram.present {
                ui.label(
                    egui::RichText::new("Kernel ini tidak menyediakan /sys/block/zram0.")
                        .color(pal.text_dim),
                );
            } else {
                let z = &self.snap.zram;
                ui.columns(3, |cols| {
                    stat_box(
                        &mut cols[0],
                        "Kapasitas Aktif",
                        &format!("{} MB", z.disksize_mb),
                        if z.is_active { "Mounted Swap" } else { "Belum Swap" },
                        pal.accent,
                        pal,
                    );
                    let used = if z.orig_data_mb > 0.0 {
                        z.orig_data_mb
                    } else {
                        z.swap_used_mb
                    };
                    stat_box(
                        &mut cols[1],
                        "Data Asli",
                        &format!("{:.0} MB", used),
                        &format!("RAM: {:.0} MB", z.compr_data_mb),
                        pal.ok,
                        pal,
                    );
                    let ratio_s = if z.comp_ratio > 0.1 {
                        format!("{:.2}x", z.comp_ratio)
                    } else {
                        "--".to_string()
                    };
                    stat_box(
                        &mut cols[2],
                        "Rasio / Algo",
                        &ratio_s,
                        if z.algorithm.is_empty() { "-" } else { &z.algorithm },
                        pal.warn,
                        pal,
                    );
                });

                ui.add_space(8.0);
                let used = if z.orig_data_mb > 0.0 {
                    z.orig_data_mb
                } else {
                    z.swap_used_mb
                };
                let frac = if z.disksize_mb > 0 {
                    used / z.disksize_mb as f32
                } else {
                    0.0
                };
                metric_bar(
                    ui,
                    "Penggunaan ZRAM",
                    &format!(
                        "{:.0} / {} MB ({:.0}%)",
                        used,
                        z.disksize_mb,
                        (frac * 100.0).min(100.0)
                    ),
                    frac,
                    pal.accent,
                    pal,
                );
            }
        });

        ui.add_space(10.0);

        if self.snap.zram.present {
            card(ui, pal, |ui| {
                section_header(ui, IconKind::Tools, "Ubah Konfigurasi ZRAM", pal);
                ui.add_space(6.0);

                let target_size_lbl = if self.zram_target_mb == 0 {
                    "Matikan (0 MB)".to_string()
                } else {
                    format!("{} MB", self.zram_target_mb)
                };
                if setting_row(
                    ui,
                    "Target Ukuran ZRAM",
                    "Dipakai saat tombol Terapkan ditekan",
                    &target_size_lbl,
                    pal,
                ) {
                    let presets = [0u64, 512, 1024, 1536, 2048, 3072, 4096, 6144, 8192];
                    let opts = presets
                        .iter()
                        .map(|&mb| {
                            let l = if mb == 0 {
                                "Matikan (0 MB)".to_string()
                            } else {
                                format!("{} MB ({:.1} GB)", mb, mb as f32 / 1024.0)
                            };
                            (l, mb.to_string())
                        })
                        .collect();
                    actions.push(UiAction::OpenPicker(PickerSheet {
                        title: "Pilih Ukuran ZRAM".to_string(),
                        subtitle: format!("Aktif sekarang: {} MB", self.snap.zram.disksize_mb),
                        options: opts,
                        current_raw: self.zram_target_mb.to_string(),
                        target: PickerTarget::ZramSize,
                    }));
                }

                ui.add_space(6.0);

                if !self.snap.zram.avail_algorithms.is_empty() {
                    if setting_row(
                        ui,
                        "Algoritma Kompresi",
                        "zstd hemat RAM · lz4 paling cepat",
                        &self.zram_target_algo,
                        pal,
                    ) {
                        let opts = self
                            .snap
                            .zram
                            .avail_algorithms
                            .iter()
                            .map(|a| (a.clone(), a.clone()))
                            .collect();
                        actions.push(UiAction::OpenPicker(PickerSheet {
                            title: "Algoritma ZRAM".to_string(),
                            subtitle: format!("Aktif sekarang: {}", self.snap.zram.algorithm),
                            options: opts,
                            current_raw: self.zram_target_algo.clone(),
                            target: PickerTarget::ZramAlgo,
                        }));
                    }
                    ui.add_space(8.0);
                }

                let apply_btn = egui::Button::new(
                    egui::RichText::new("Terapkan Konfigurasi ZRAM Sekarang")
                        .size(13.5)
                        .strong()
                        .color(Color32::BLACK),
                )
                .fill(pal.accent)
                .rounding(Rounding::same(12.0))
                .min_size(Vec2::new(ui.available_width(), 40.0));
                if ui.add(apply_btn).clicked() {
                    actions.push(UiAction::ApplyZramNow);
                }
            });
            ui.add_space(10.0);
        }

        card(ui, pal, |ui| {
            section_header(ui, IconKind::Tools, "Virtual Memory (VM)", pal);
            ui.add_space(6.0);
            let mut vm_row = |label: &str, path: &str, val: &mut String| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(label).size(12.5).color(pal.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Set").clicked() {
                            actions.push(UiAction::ApplyVmTweak {
                                path: path.to_string(),
                                value: val.clone(),
                                label: label.to_string(),
                            });
                        }
                        ui.add(egui::TextEdit::singleline(val).desired_width(72.0));
                    });
                });
            };
            vm_row(
                "Swappiness (0-100)",
                "/proc/sys/vm/swappiness",
                &mut self.vm_swappiness,
            );
            vm_row(
                "VFS Cache Pressure",
                "/proc/sys/vm/vfs_cache_pressure",
                &mut self.vm_vfs,
            );
            vm_row("Dirty Ratio", "/proc/sys/vm/dirty_ratio", &mut self.vm_dirty);
            vm_row(
                "Dirty Background Ratio",
                "/proc/sys/vm/dirty_background_ratio",
                &mut self.vm_dirty_bg,
            );
        });

        ui.add_space(10.0);

        card(ui, pal, |ui| {
            section_header(ui, IconKind::Memory, "I/O Scheduler & Read-Ahead", pal);
            ui.add_space(6.0);
            if self.snap.blocks.is_empty() {
                ui.label(
                    egui::RichText::new("Tidak ada block device terbaca.").color(pal.text_dim),
                );
            } else {
                for idx in 0..self.snap.blocks.len() {
                    let b = self.snap.blocks[idx].clone();
                    ui.label(
                        egui::RichText::new(format!("Storage: /dev/block/{}", b.name))
                            .size(12.5)
                            .strong()
                            .color(pal.accent),
                    );
                    ui.add_space(4.0);
                    if setting_row(
                        ui,
                        "I/O Scheduler",
                        "Antrean baca/tulis storage",
                        &b.scheduler,
                        pal,
                    ) {
                        let opts = b
                            .avail_schedulers
                            .iter()
                            .map(|s| (s.clone(), s.clone()))
                            .collect();
                        actions.push(UiAction::OpenPicker(PickerSheet {
                            title: format!("I/O Scheduler ({})", b.name),
                            subtitle: "Pilih algoritma antrean I/O".to_string(),
                            options: opts,
                            current_raw: b.scheduler.clone(),
                            target: PickerTarget::IoSched(idx),
                        }));
                    }
                    ui.add_space(4.0);
                    if setting_row(
                        ui,
                        "Read-Ahead Buffer",
                        "Ukuran prefetch baca sekuensial",
                        &format!("{} KB", b.read_ahead_kb),
                        pal,
                    ) {
                        let opts = ["128", "256", "512", "1024", "2048"]
                            .iter()
                            .map(|s| (format!("{} KB", s), s.to_string()))
                            .collect();
                        actions.push(UiAction::OpenPicker(PickerSheet {
                            title: format!("Read-Ahead ({})", b.name),
                            subtitle: "Rekomendasi umum: 128 KB – 512 KB".to_string(),
                            options: opts,
                            current_raw: b.read_ahead_kb.clone(),
                            target: PickerTarget::IoReadAhead(idx),
                        }));
                    }
                    ui.add_space(8.0);
                }
            }
        });
    }

    fn render_tools(&mut self, ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<UiAction>) {
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Bolt, "Apply on Boot (Magisk / KSU / APatch)", pal);
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "Status saat ini: {} · Perubahan sesi ini: {} tweak",
                    if self.snap.boot_script_active {
                        "AKTIF (/data/adb/service.d/99kernelpulse.sh)"
                    } else {
                        "NONAKTIF (mengikuti bawaan sistem & modul)"
                    },
                    self.applied_tweaks.len()
                ))
                .size(12.0)
                .color(pal.text_dim),
            );
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                let save_btn = egui::Button::new(
                    egui::RichText::new("Simpan ke Boot").strong().color(Color32::BLACK),
                )
                .fill(pal.accent)
                .rounding(Rounding::same(10.0))
                .min_size(Vec2::new(cols[0].available_width(), 38.0));
                if cols[0].add(save_btn).clicked() {
                    actions.push(UiAction::SaveBootScript);
                }

                let del_btn = egui::Button::new(
                    egui::RichText::new("Hapus Script Boot").color(pal.danger),
                )
                .fill(pal.danger.gamma_multiply(0.14))
                .stroke(Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.5)))
                .rounding(Rounding::same(10.0))
                .min_size(Vec2::new(cols[1].available_width(), 38.0));
                if cols[1].add(del_btn).clicked() {
                    actions.push(UiAction::RemoveBootScript);
                }
            });
        });

        ui.add_space(10.0);

        card(ui, pal, |ui| {
            section_header(ui, IconKind::Bolt, "AnyKernel3 ZIP Flasher", pal);
            ui.add_space(6.0);
            let zip_disp = if self.selected_zip.is_empty() {
                "Belum ada file ZIP dipilih".to_string()
            } else {
                self.selected_zip.clone()
            };
            ui.label(egui::RichText::new(zip_disp).size(12.0).color(pal.text_dim));
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                if pill_button(ui, "Pilih File .ZIP", false, pal.accent, pal) {
                    actions.push(UiAction::OpenFilePicker(FilePickerMode::FlashZip));
                }
                if !self.selected_zip.is_empty() {
                    if !self.confirm_flash {
                        if pill_button(ui, "Flash Sekarang", true, pal.warn, pal) {
                            self.confirm_flash = true;
                        }
                    } else {
                        if pill_button(ui, "Konfirmasi FLASH!", true, pal.danger, pal) {
                            actions.push(UiAction::RunFlashZip);
                        }
                        if pill_button(ui, "Batal", false, pal.text_dim, pal) {
                            self.confirm_flash = false;
                        }
                    }
                }
            });

            if !self.flash_log.is_empty() {
                ui.add_space(8.0);
                Frame::none()
                    .fill(Color32::from_rgb(8, 10, 14))
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .rounding(Rounding::same(10.0))
                    .inner_margin(Margin::same(8.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(&self.flash_log)
                                .monospace()
                                .size(11.0)
                                .color(pal.ok),
                        );
                    });
            }
        });

        ui.add_space(10.0);

        card(ui, pal, |ui| {
            section_header(ui, IconKind::Folder, "Profil JSON & Backup Boot", pal);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Nama Profil:").size(12.5).color(pal.text_dim));
                ui.add(egui::TextEdit::singleline(&mut self.profile_name).desired_width(150.0));
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Export JSON", true, pal.accent, pal) {
                    actions.push(UiAction::ExportProfile);
                }
                if pill_button(ui, "Import Profil (.json)", false, pal.accent, pal) {
                    actions.push(UiAction::OpenFilePicker(FilePickerMode::ImportProfile));
                }
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!("Folder Backup Boot: {}", self.backup_dir))
                    .size(12.0)
                    .color(pal.text_dim),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Pilih Folder", false, pal.accent, pal) {
                    actions.push(UiAction::OpenFilePicker(FilePickerMode::BackupDir));
                }
                if pill_button(ui, "Backup Partisi Boot", true, pal.ok, pal) {
                    actions.push(UiAction::RunBootBackup);
                }
            });
        });

        ui.add_space(10.0);

        if self.snap.kcal.present {
            card(ui, pal, |ui| {
                section_header(ui, IconKind::Palette, "Kalibrasi Layar (KCAL)", pal);
                ui.add_space(6.0);
                ui.add(egui::Slider::new(&mut self.snap.kcal.r, 35..=256).text("Red"));
                ui.add(egui::Slider::new(&mut self.snap.kcal.g, 35..=256).text("Green"));
                ui.add(egui::Slider::new(&mut self.snap.kcal.b, 35..=256).text("Blue"));
                ui.add(egui::Slider::new(&mut self.snap.kcal.sat, 128..=383).text("Saturation"));
                ui.add(egui::Slider::new(&mut self.snap.kcal.val, 128..=383).text("Value"));
                ui.add(egui::Slider::new(&mut self.snap.kcal.cont, 128..=383).text("Contrast"));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if pill_button(ui, "Terapkan KCAL", true, pal.accent, pal) {
                        actions.push(UiAction::ApplyKcal);
                    }
                    if pill_button(ui, "Reset Default", false, pal.text_dim, pal) {
                        actions.push(UiAction::ResetKcal);
                    }
                });
            });
            ui.add_space(10.0);
        }

        if !self.snap.wakelocks.is_empty() {
            card(ui, pal, |ui| {
                section_header(ui, IconKind::Shield, "Wakelock Blocker", pal);
                ui.add_space(6.0);
                for (idx, wl) in self.snap.wakelocks.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&wl.name).size(13.0).color(pal.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if material_switch(ui, wl.blocked, pal.warn, pal).clicked() {
                                actions.push(UiAction::ToggleWakelock(idx, !wl.blocked));
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            });
        }
    }

    fn render_picker_modal(&mut self, ctx: &egui::Context, pal: &Palette, actions: &mut Vec<UiAction>) {
        let sheet = match self.picker.clone() {
            Some(s) => s,
            None => return,
        };
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("picker_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 175),
                );
                if resp.clicked() {
                    self.picker = None;
                }
            });

        let sheet_h = (screen.height() * 0.62).clamp(280.0, 520.0);
        let sheet_w = (screen.width() - 20.0).min(460.0);
        let pos = Pos2::new(
            screen.center().x - sheet_w * 0.5,
            screen.max.y - sheet_h - 16.0,
        );

        egui::Area::new(egui::Id::new("picker_sheet"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.2_f32, pal.border))
                    .rounding(Rounding::same(20.0))
                    .inner_margin(Margin::symmetric(16.0, 14.0))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(sheet_w - 32.0, sheet_h - 28.0));
                        ui.set_max_size(Vec2::new(sheet_w - 32.0, sheet_h - 28.0));

                        let (h_rect, _) = ui
                            .allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                        let bar = Rect::from_center_size(h_rect.center(), Vec2::new(42.0, 4.0));
                        ui.painter().rect_filled(bar, Rounding::same(2.0), pal.border);
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    egui::RichText::new(&sheet.title)
                                        .size(16.0)
                                        .strong()
                                        .color(pal.text),
                                );
                                if !sheet.subtitle.is_empty() {
                                    ui.label(
                                        egui::RichText::new(&sheet.subtitle)
                                            .size(11.5)
                                            .color(pal.text_dim),
                                    );
                                }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("Tutup").clicked() {
                                    self.picker = None;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (label, raw) in &sheet.options {
                                    let selected = *raw == sheet.current_raw;
                                    let fill = if selected {
                                        pal.accent.gamma_multiply(0.22)
                                    } else {
                                        pal.surface_hi
                                    };
                                    let stroke = if selected {
                                        Stroke::new(1.2_f32, pal.accent)
                                    } else {
                                        Stroke::new(1.0_f32, pal.border)
                                    };
                                    let txt_col = if selected { pal.accent } else { pal.text };
                                    let btn = egui::Button::new(
                                        egui::RichText::new(if selected {
                                            format!("●  {}", label)
                                        } else {
                                            label.clone()
                                        })
                                        .size(14.0)
                                        .color(txt_col),
                                    )
                                    .fill(fill)
                                    .stroke(stroke)
                                    .rounding(Rounding::same(12.0))
                                    .min_size(Vec2::new(ui.available_width(), 44.0));

                                    if ui.add(btn).clicked() {
                                        actions.push(UiAction::ApplyPicker {
                                            target: sheet.target.clone(),
                                            value: raw.clone(),
                                        });
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                    });
            });
    }

    fn render_file_picker_modal(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        actions: &mut Vec<UiAction>,
    ) {
        if !self.file_picker.open {
            return;
        }
        let screen = ctx.screen_rect();

        egui::Area::new(egui::Id::new("fp_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 190),
                );
                if resp.clicked() {
                    self.file_picker.open = false;
                }
            });

        let w = (screen.width() - 20.0).min(480.0);
        let h = (screen.height() * 0.78).clamp(340.0, 680.0);
        let pos = Pos2::new(screen.center().x - w * 0.5, screen.center().y - h * 0.5);

        let title = match self.file_picker.mode {
            FilePickerMode::FlashZip => "Pilih Paket AnyKernel3 (.zip)",
            FilePickerMode::ImportProfile => "Pilih Profil JSON (.json)",
            FilePickerMode::BackupDir => "Pilih Folder Backup",
        };
        let ext_filter: Option<&str> = match self.file_picker.mode {
            FilePickerMode::FlashZip => Some(".zip"),
            FilePickerMode::ImportProfile => Some(".json"),
            FilePickerMode::BackupDir => None,
        };

        let cur_dir = self.file_picker.current_dir.clone();
        let entries = self.file_picker.entries.clone();
        let err_msg = self.file_picker.error.clone();
        let mode = self.file_picker.mode;
        let is_loading = self.file_picker.loading;

        egui::Area::new(egui::Id::new("fp_dialog"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.2_f32, pal.border))
                    .rounding(Rounding::same(18.0))
                    .inner_margin(Margin::symmetric(14.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_min_size(Vec2::new(w - 28.0, h - 24.0));
                        ui.set_max_size(Vec2::new(w - 28.0, h - 24.0));

                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(title).size(15.5).strong().color(pal.text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("Tutup").clicked() {
                                    self.file_picker.open = false;
                                }
                            });
                        });

                        ui.label(egui::RichText::new(&cur_dir).size(11.5).color(pal.accent));
                        ui.add_space(6.0);

                        ui.horizontal_wrapped(|ui| {
                            if pill_button(ui, ".. Naik", false, pal.accent, pal) {
                                let parent = match cur_dir.trim_end_matches('/').rsplit_once('/') {
                                    Some(("", _)) => "/".to_string(),
                                    Some((p, _)) => p.to_string(),
                                    None => "/".to_string(),
                                };
                                actions.push(UiAction::FilePickerNavigate(parent));
                            }
                            if pill_button(ui, "Internal", cur_dir == "/sdcard", pal.accent, pal) {
                                actions.push(UiAction::FilePickerNavigate("/sdcard".to_string()));
                            }
                            if pill_button(
                                ui,
                                "Download",
                                cur_dir == "/sdcard/Download",
                                pal.accent,
                                pal,
                            ) {
                                actions
                                    .push(UiAction::FilePickerNavigate("/sdcard/Download".to_string()));
                            }
                            if pill_button(
                                ui,
                                "KernelPulse",
                                cur_dir == "/sdcard/KernelPulse",
                                pal.accent,
                                pal,
                            ) {
                                actions.push(UiAction::FilePickerNavigate(
                                    "/sdcard/KernelPulse".to_string(),
                                ));
                            }
                        });

                        if mode == FilePickerMode::BackupDir {
                            ui.add_space(6.0);
                            let pick_btn = egui::Button::new(
                                egui::RichText::new("Pilih Folder Ini")
                                    .strong()
                                    .color(Color32::BLACK),
                            )
                            .fill(pal.ok)
                            .rounding(Rounding::same(10.0))
                            .min_size(Vec2::new(ui.available_width(), 38.0));
                            if ui.add(pick_btn).clicked() {
                                actions.push(UiAction::FilePickerSelectCurrentDir);
                            }
                        }

                        if let Some(e) = err_msg {
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new(e).size(12.0).color(pal.danger));
                        }

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);

                        if is_loading {
                            ui.add_space(16.0);
                            ui.label(
                                egui::RichText::new("Memuat isi folder...")
                                    .size(12.5)
                                    .color(pal.accent),
                            );
                        } else {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let mut shown = 0usize;
                                    for entry in &entries {
                                        if !entry.is_dir {
                                            if mode == FilePickerMode::BackupDir {
                                                continue;
                                            }
                                            if let Some(ext) = ext_filter {
                                                if !entry.name.to_lowercase().ends_with(ext) {
                                                    continue;
                                                }
                                            }
                                        }
                                        shown += 1;
                                        let row_w = ui.available_width();
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(row_w, 44.0),
                                            Sense::click(),
                                        );
                                        let bg = if resp.hovered() {
                                            pal.accent.gamma_multiply(0.14)
                                        } else {
                                            pal.surface_hi
                                        };
                                        ui.painter().rect_filled(rect, Rounding::same(10.0), bg);
                                        ui.painter().rect_stroke(
                                            rect,
                                            Rounding::same(10.0),
                                            Stroke::new(0.8_f32, pal.border),
                                        );

                                        let icon_pos = Pos2::new(rect.min.x + 20.0, rect.center().y);
                                        draw_icon(
                                            ui.painter(),
                                            icon_pos,
                                            17.0,
                                            if entry.is_dir {
                                                IconKind::Folder
                                            } else {
                                                IconKind::File
                                            },
                                            if entry.is_dir { pal.warn } else { pal.accent },
                                        );

                                        ui.painter().text(
                                            Pos2::new(rect.min.x + 38.0, rect.center().y),
                                            Align2::LEFT_CENTER,
                                            &entry.name,
                                            FontId::proportional(13.0),
                                            pal.text,
                                        );

                                        if !entry.is_dir {
                                            ui.painter().text(
                                                Pos2::new(rect.max.x - 10.0, rect.center().y),
                                                Align2::RIGHT_CENTER,
                                                format_bytes(entry.size_bytes),
                                                FontId::proportional(11.0),
                                                pal.text_dim,
                                            );
                                        }

                                        if resp.clicked() {
                                            if entry.is_dir {
                                                actions.push(UiAction::FilePickerNavigate(
                                                    entry.path.clone(),
                                                ));
                                            } else {
                                                actions.push(UiAction::FilePickerSelectFile(
                                                    entry.path.clone(),
                                                ));
                                            }
                                        }
                                        ui.add_space(4.0);
                                    }

                                    if shown == 0 {
                                        ui.add_space(16.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "Tidak ada file yang cocok di folder ini.",
                                            )
                                            .size(12.5)
                                            .color(pal.text_dim),
                                        );
                                    }
                                });
                        }
                    });
            });
    }

    fn render_toast(&mut self, ctx: &egui::Context, pal: &Palette) {
        let expired = self
            .toast
            .as_ref()
            .map(|(_, ts, _)| ts.elapsed() > Duration::from_millis(3200))
            .unwrap_or(false);
        if expired {
            self.toast = None;
            return;
        }
        if let Some((ref msg, _, ok)) = self.toast {
            let screen = ctx.screen_rect();
            let col = if ok { pal.ok } else { pal.danger };
            let w = (screen.width() - 32.0).min(420.0);
            let pos = Pos2::new(screen.center().x - w * 0.5, screen.max.y - 122.0);
            egui::Area::new(egui::Id::new("toast_banner"))
                .order(egui::Order::Tooltip)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    Frame::none()
                        .fill(Color32::from_rgb(18, 22, 30))
                        .stroke(Stroke::new(1.2_f32, col))
                        .rounding(Rounding::same(12.0))
                        .inner_margin(Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_min_width(w - 28.0);
                            ui.label(egui::RichText::new(msg).size(12.5).strong().color(pal.text));
                        });
                });
        }
    }
}

impl eframe::App for KernelPulseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 1. Drain any completed background worker results (non-blocking, <0.05ms)
        self.drain_worker_events();

        // 2. Schedule non-blocking background telemetry refresh adaptively (low-overhead)
        let app_focused = ctx.input(|i| i.viewport().focused != Some(false));
        let tab_refresh_interval = match self.tab {
            Tab::Dashboard | Tab::Cpu | Tab::GpuBat => Some(Duration::from_millis(3000)),
            Tab::Memory => Some(Duration::from_millis(5000)),
            Tab::Tools => None,
        };
        if app_focused
            && self.auto_refresh
            && !self.loading
            && !self.refresh_in_flight
            && self.busy_label.is_none()
            && self.picker.is_none()
            && !self.file_picker.open
        {
            if let Some(interval) = tab_refresh_interval {
                if self.last_refresh_sent.elapsed() >= interval {
                    self.refresh_in_flight = true;
                    self.last_refresh_sent = Instant::now();
                    let _ = self.cmd_tx.send(WorkerCmd::RefreshLive {
                        include_tunables: false,
                        notify_toast: false,
                    });
                }
                ctx.request_repaint_after(interval);
            }
        }

        let pal = Palette::new(self.accent);
        let mut actions = Vec::new();

        self.render_top_bar(ctx, &pal, &mut actions);
        self.render_bottom_bar(ctx, &pal);

        egui::CentralPanel::default()
            .frame(
                Frame::none()
                    .fill(pal.bg)
                    .inner_margin(Margin::symmetric(12.0, 10.0)),
            )
            .show(ctx, |ui| {
                if let Some(ref busy_msg) = self.busy_label {
                    Frame::none()
                        .fill(pal.accent.gamma_multiply(0.14))
                        .stroke(Stroke::new(1.0_f32, pal.accent.gamma_multiply(0.5)))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                egui::RichText::new(busy_msg)
                                    .size(12.0)
                                    .strong()
                                    .color(pal.accent),
                            );
                        });
                    ui.add_space(8.0);
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.tab {
                            Tab::Dashboard => self.render_dashboard(ui, &pal),
                            Tab::Cpu => self.render_cpu(ui, &pal, &mut actions),
                            Tab::GpuBat => self.render_gpu_battery(ui, &pal, &mut actions),
                            Tab::Memory => self.render_memory(ui, &pal, &mut actions),
                            Tab::Tools => self.render_tools(ui, &pal, &mut actions),
                        }
                        ui.add_space(24.0);
                    });
            });

        self.render_picker_modal(ctx, &pal, &mut actions);
        self.render_file_picker_modal(ctx, &pal, &mut actions);
        self.render_toast(ctx, &pal);

        if !actions.is_empty() {
            self.handle_actions(ctx, actions);
        }
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    std::env::set_var("RUST_BACKTRACE", "full");

    let bridge = unsafe {
        AndroidBridge::from_raw(app.vm_as_ptr(), app.activity_as_ptr())
    }
    .map(Arc::new);

    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |builder| {
            builder.with_android_app(app);
        })),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "KernelPulse",
        options,
        Box::new(move |cc| Ok(Box::new(KernelPulseApp::new(cc, bridge)))),
    );
}
