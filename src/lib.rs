mod kernel;
mod shell;
mod ui;

use eframe::egui;
use egui::{Align2, Color32, FontId, Frame, Margin, Pos2, Rect, Rounding, Sense, Stroke, Vec2};
use kernel::{
    apply_zram_config, backup_boot_partition, flash_anykernel3, format_bytes, format_freq_khz,
    format_gpu_freq, load_profile_json, refresh_cluster_tunables, refresh_live, remove_boot_script,
    save_boot_script, save_profile_json, scan_initial, DeviceSnapshot, KernelProfile,
};
use shell::{FileEntry, RootShell};
use std::collections::{BTreeMap, VecDeque};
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
    options: Vec<(String, String)>, // (display_label, raw_value)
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
    mode: FilePickerMode,
    current_dir: String,
    entries: Vec<FileEntry>,
    error: Option<String>,
}

impl Default for FilePickerState {
    fn default() -> Self {
        Self {
            open: false,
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
}

pub struct KernelPulseApp {
    shell: RootShell,
    snap: DeviceSnapshot,
    tab: Tab,
    accent: AccentTheme,
    last_refresh: Instant,
    auto_refresh: bool,

    cpu_hist: VecDeque<f32>,
    bat_ma_hist: VecDeque<f32>,
    bat_temp_hist: VecDeque<f32>,

    picker: Option<PickerSheet>,
    file_picker: FilePickerState,

    // Pending ZRAM configuration (separate from live readout!)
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
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut shell = RootShell::new();
        let snap = scan_initial(&mut shell);

        let accent = AccentTheme::Cyan;
        let pal = Palette::new(accent);
        apply_theme(&cc.egui_ctx, &pal);

        let mut cpu_hist = VecDeque::with_capacity(32);
        let mut bat_ma_hist = VecDeque::with_capacity(32);
        let mut bat_temp_hist = VecDeque::with_capacity(32);
        cpu_hist.push_back(snap.cpu_load_pct);
        bat_ma_hist.push_back(snap.battery.current_ma.abs());
        bat_temp_hist.push_back(snap.battery.temp_c);

        let zram_target_mb = if snap.zram.disksize_mb > 0 {
            snap.zram.disksize_mb
        } else {
            2048
        };
        let zram_target_algo = if !snap.zram.algorithm.is_empty() {
            snap.zram.algorithm.clone()
        } else {
            "lz4".to_string()
        };

        let vm_swappiness = snap.zram.swappiness.clone();
        let vm_vfs = snap.zram.vfs_cache_pressure.clone();
        let vm_dirty = snap.zram.dirty_ratio.clone();
        let vm_dirty_bg = snap.zram.dirty_bg_ratio.clone();

        Self {
            shell,
            snap,
            tab: Tab::Dashboard,
            accent,
            last_refresh: Instant::now(),
            auto_refresh: true,
            cpu_hist,
            bat_ma_hist,
            bat_temp_hist,
            picker: None,
            file_picker: FilePickerState::default(),
            zram_target_mb,
            zram_target_algo,
            zram_applied_cfg: None,
            tunable_edits: BTreeMap::new(),
            vm_swappiness,
            vm_vfs,
            vm_dirty,
            vm_dirty_bg,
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

        if self.bat_temp_hist.len() >= 30 {
            self.bat_temp_hist.pop_front();
        }
        self.bat_temp_hist.push_back(self.snap.battery.temp_c);
    }

    fn do_refresh(&mut self) {
        refresh_live(&mut self.shell, &mut self.snap);
        self.push_history();
        self.last_refresh = Instant::now();
    }

    fn navigate_file_picker(&mut self, dir: String) {
        match self.shell.list_dir(&dir) {
            Ok(entries) => {
                self.file_picker.current_dir = dir;
                self.file_picker.entries = entries;
                self.file_picker.error = None;
            }
            Err(e) => {
                self.file_picker.error = Some(e);
            }
        }
    }

    fn handle_actions(&mut self, ctx: &egui::Context, actions: Vec<UiAction>) {
        for act in actions {
            match act {
                UiAction::RefreshNow => {
                    self.do_refresh();
                    refresh_cluster_tunables(&mut self.shell, &mut self.snap);
                    self.show_toast("Data sensor diperbarui", true);
                }
                UiAction::CycleAccent => {
                    self.accent = self.accent.next();
                    let pal = Palette::new(self.accent);
                    apply_theme(ctx, &pal);
                    self.show_toast(format!("Tema aksen: {}", self.accent.name()), true);
                }
                UiAction::OpenPicker(sheet) => {
                    self.picker = Some(sheet);
                }
                UiAction::ApplyPicker { target, value } => {
                    self.picker = None;
                    match target {
                        PickerTarget::CpuMin(idx) => {
                            if let Some(c) = self.snap.clusters.get(idx) {
                                let p = format!("{}/scaling_min_freq", c.policy_path);
                                if self.shell.write_file(&p, &value) {
                                    self.applied_tweaks.insert(p, value.clone());
                                    self.do_refresh();
                                    self.show_toast("CPU Min diterapkan", true);
                                } else {
                                    self.show_toast("Gagal menulis CPU Min", false);
                                }
                            }
                        }
                        PickerTarget::CpuMax(idx) => {
                            if let Some(c) = self.snap.clusters.get(idx) {
                                let p = format!("{}/scaling_max_freq", c.policy_path);
                                if self.shell.write_file(&p, &value) {
                                    self.applied_tweaks.insert(p, value.clone());
                                    self.do_refresh();
                                    self.show_toast("CPU Max diterapkan", true);
                                } else {
                                    self.show_toast("Gagal menulis CPU Max", false);
                                }
                            }
                        }
                        PickerTarget::CpuGov(idx) => {
                            if let Some(c) = self.snap.clusters.get(idx) {
                                let p = format!("{}/scaling_governor", c.policy_path);
                                if self.shell.write_file(&p, &value) {
                                    self.applied_tweaks.insert(p, value.clone());
                                    self.do_refresh();
                                    refresh_cluster_tunables(&mut self.shell, &mut self.snap);
                                    self.tunable_edits.clear();
                                    self.show_toast(format!("Governor: {}", value), true);
                                } else {
                                    self.show_toast("Gagal mengubah governor", false);
                                }
                            }
                        }
                        PickerTarget::GpuMin => {
                            let p = self.snap.gpu.min_path.clone();
                            if self.shell.write_file(&p, &value) {
                                self.applied_tweaks.insert(p, value);
                                self.do_refresh();
                                self.show_toast("GPU Min diterapkan", true);
                            } else {
                                self.show_toast("Gagal menulis GPU Min", false);
                            }
                        }
                        PickerTarget::GpuMax => {
                            let p = self.snap.gpu.max_path.clone();
                            if self.shell.write_file(&p, &value) {
                                self.applied_tweaks.insert(p, value);
                                self.do_refresh();
                                self.show_toast("GPU Max diterapkan", true);
                            } else {
                                self.show_toast("Gagal menulis GPU Max", false);
                            }
                        }
                        PickerTarget::GpuGov => {
                            let p = self.snap.gpu.gov_path.clone();
                            if self.shell.write_file(&p, &value) {
                                self.applied_tweaks.insert(p, value.clone());
                                self.do_refresh();
                                self.show_toast(format!("GPU Governor: {}", value), true);
                            } else {
                                self.show_toast("Gagal mengubah GPU Governor", false);
                            }
                        }
                        PickerTarget::ZramSize => {
                            if let Ok(mb) = value.parse::<u64>() {
                                self.zram_target_mb = mb;
                            }
                        }
                        PickerTarget::ZramAlgo => {
                            self.zram_target_algo = value;
                        }
                        PickerTarget::IoSched(idx) => {
                            if let Some(blk) = self.snap.blocks.get_mut(idx) {
                                let p = blk.sched_path.clone();
                                if self.shell.write_file(&p, &value) {
                                    blk.scheduler = value.clone();
                                    self.applied_tweaks.insert(p, value.clone());
                                    self.show_toast(format!("I/O Scheduler: {}", value), true);
                                } else {
                                    self.show_toast("Gagal mengubah I/O Scheduler", false);
                                }
                            }
                        }
                        PickerTarget::IoReadAhead(idx) => {
                            if let Some(blk) = self.snap.blocks.get_mut(idx) {
                                let p = blk.ra_path.clone();
                                if self.shell.write_file(&p, &value) {
                                    blk.read_ahead_kb = value.clone();
                                    self.applied_tweaks.insert(p, value.clone());
                                    self.show_toast(format!("Read-Ahead: {} KB", value), true);
                                } else {
                                    self.show_toast("Gagal mengubah Read-Ahead", false);
                                }
                            }
                        }
                    }
                }
                UiAction::ToggleCore(id, online) => {
                    let p = format!("/sys/devices/system/cpu/cpu{}/online", id);
                    let v = if online { "1" } else { "0" };
                    if self.shell.write_file(&p, v) {
                        self.applied_tweaks.insert(p, v.to_string());
                        self.do_refresh();
                        self.show_toast(
                            format!("CPU {} {}", id, if online { "Online" } else { "Offline" }),
                            true,
                        );
                    } else {
                        self.show_toast(format!("CPU {} tidak dapat diubah", id), false);
                    }
                }
                UiAction::ApplyTweak { path, value, label } => {
                    if self.shell.write_file(&path, &value) {
                        self.applied_tweaks.insert(path, value.clone());
                        refresh_cluster_tunables(&mut self.shell, &mut self.snap);
                        self.show_toast(format!("{} = {}", label, value), true);
                    } else {
                        self.show_toast(format!("Gagal set {}", label), false);
                    }
                }
                UiAction::ToggleFastCharge(on) => {
                    if let Some(p) = self.snap.battery.fast_charge_path.clone() {
                        let v = if on { "1" } else { "0" };
                        if self.shell.write_file(&p, v) {
                            self.applied_tweaks.insert(p, v.to_string());
                            self.do_refresh();
                            self.show_toast(
                                format!("USB Fast Charge {}", if on { "Aktif" } else { "Mati" }),
                                true,
                            );
                        } else {
                            self.show_toast("Gagal mengubah Fast Charge", false);
                        }
                    }
                }
                UiAction::ToggleCharging(enable) => {
                    if let Some(p) = self.snap.battery.charge_ctrl_path.clone() {
                        let v = if p.contains("input_suspend") {
                            if enable { "0" } else { "1" }
                        } else if enable {
                            "1"
                        } else {
                            "0"
                        };
                        if self.shell.write_file(&p, v) {
                            self.do_refresh();
                            self.show_toast(
                                if enable {
                                    "Pengisian daya dilanjutkan"
                                } else {
                                    "Pengisian daya dijeda"
                                },
                                true,
                            );
                        } else {
                            self.show_toast("Gagal mengubah kontrol pengisian", false);
                        }
                    }
                }
                UiAction::ApplyZramNow => {
                    match apply_zram_config(&mut self.shell, self.zram_target_mb, &self.zram_target_algo) {
                        Ok(msg) => {
                            self.zram_applied_cfg =
                                Some((self.zram_target_mb, self.zram_target_algo.clone()));
                            self.do_refresh();
                            self.show_toast(msg, true);
                        }
                        Err(e) => self.show_toast(e, false),
                    }
                }
                UiAction::ApplyVmTweak { path, value, label } => {
                    if self.shell.write_file(&path, &value) {
                        self.applied_tweaks.insert(path, value.clone());
                        self.do_refresh();
                        self.show_toast(format!("{} = {}", label, value), true);
                    } else {
                        self.show_toast(format!("Gagal mengubah {}", label), false);
                    }
                }
                UiAction::ApplyKcal => {
                    let k = self.snap.kcal.clone();
                    if k.present {
                        let rgb = format!("{} {} {}", k.r, k.g, k.b);
                        let p_en = format!("{}/kcal_enable", k.base_path);
                        let p_rgb = format!("{}/kcal", k.base_path);
                        let p_sat = format!("{}/kcal_sat", k.base_path);
                        let p_val = format!("{}/kcal_val", k.base_path);
                        let p_cont = format!("{}/kcal_cont", k.base_path);
                        let ok = self.shell.write_file(&p_en, "1")
                            && self.shell.write_file(&p_rgb, &rgb);
                        let _ = self.shell.write_file(&p_sat, &k.sat.to_string());
                        let _ = self.shell.write_file(&p_val, &k.val.to_string());
                        let _ = self.shell.write_file(&p_cont, &k.cont.to_string());
                        if ok {
                            self.applied_tweaks.insert(p_en, "1".to_string());
                            self.applied_tweaks.insert(p_rgb, rgb);
                            self.applied_tweaks.insert(p_sat, k.sat.to_string());
                            self.applied_tweaks.insert(p_val, k.val.to_string());
                            self.applied_tweaks.insert(p_cont, k.cont.to_string());
                            self.show_toast("Kalibrasi KCAL diterapkan", true);
                        } else {
                            self.show_toast("Gagal menerapkan KCAL", false);
                        }
                    }
                }
                UiAction::ResetKcal => {
                    self.snap.kcal.r = 256;
                    self.snap.kcal.g = 256;
                    self.snap.kcal.b = 256;
                    self.snap.kcal.sat = 255;
                    self.snap.kcal.val = 255;
                    self.snap.kcal.cont = 255;
                    self.handle_actions(ctx, vec![UiAction::ApplyKcal]);
                }
                UiAction::ToggleWakelock(idx, block) => {
                    let info = self
                        .snap
                        .wakelocks
                        .get(idx)
                        .map(|wl| (wl.path.clone(), wl.name.clone()));
                    if let Some((p, wl_name)) = info {
                        let val = if block { "N" } else { "Y" };
                        if self.shell.write_file(&p, val) {
                            if let Some(wl) = self.snap.wakelocks.get_mut(idx) {
                                wl.blocked = block;
                            }
                            self.applied_tweaks.insert(p, val.to_string());
                            self.show_toast(
                                format!(
                                    "{}: {}",
                                    wl_name,
                                    if block { "Diblokir" } else { "Normal" }
                                ),
                                true,
                            );
                        } else {
                            self.show_toast("Gagal mengubah wakelock", false);
                        }
                    }
                }
                UiAction::SaveBootScript => {
                    match save_boot_script(
                        &mut self.shell,
                        &self.applied_tweaks,
                        self.zram_applied_cfg.clone(),
                    ) {
                        Ok(msg) => {
                            self.snap.boot_script_active = true;
                            self.show_toast(msg, true);
                        }
                        Err(e) => self.show_toast(e, false),
                    }
                }
                UiAction::RemoveBootScript => match remove_boot_script(&mut self.shell) {
                    Ok(msg) => {
                        self.snap.boot_script_active = false;
                        self.show_toast(msg, true);
                    }
                    Err(e) => self.show_toast(e, false),
                },
                UiAction::ExportProfile => {
                    let profile = KernelProfile {
                        name: self.profile_name.clone(),
                        version: 3,
                        tweaks: self.applied_tweaks.clone(),
                        zram_size_mb: self.zram_applied_cfg.as_ref().map(|(mb, _)| *mb),
                        zram_algo: self.zram_applied_cfg.as_ref().map(|(_, a)| a.clone()),
                    };
                    match save_profile_json(&mut self.shell, "/sdcard/KernelPulse", &profile) {
                        Ok(msg) => self.show_toast(msg, true),
                        Err(e) => self.show_toast(e, false),
                    }
                }
                UiAction::OpenFilePicker(mode) => {
                    self.file_picker.open = true;
                    self.file_picker.mode = mode;
                    let start = match mode {
                        FilePickerMode::FlashZip => "/sdcard/Download".to_string(),
                        FilePickerMode::ImportProfile => "/sdcard/KernelPulse".to_string(),
                        FilePickerMode::BackupDir => "/sdcard".to_string(),
                    };
                    let check = self.shell.list_dir(&start);
                    match check {
                        Ok(entries) => {
                            self.file_picker.current_dir = start;
                            self.file_picker.entries = entries;
                            self.file_picker.error = None;
                        }
                        Err(_) => {
                            self.navigate_file_picker("/sdcard".to_string());
                        }
                    }
                }
                UiAction::FilePickerNavigate(dir) => {
                    self.navigate_file_picker(dir);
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
                        FilePickerMode::ImportProfile => match load_profile_json(&mut self.shell, &path) {
                            Ok(prof) => {
                                let mut ok_cnt = 0usize;
                                for (k, v) in &prof.tweaks {
                                    if self.shell.write_file(k, v) {
                                        self.applied_tweaks.insert(k.clone(), v.clone());
                                        ok_cnt += 1;
                                    }
                                }
                                if let Some(mb) = prof.zram_size_mb {
                                    let algo = prof.zram_algo.unwrap_or_else(|| "lz4".to_string());
                                    let _ = apply_zram_config(&mut self.shell, mb, &algo);
                                    self.zram_target_mb = mb;
                                    self.zram_target_algo = algo.clone();
                                    self.zram_applied_cfg = Some((mb, algo));
                                }
                                self.do_refresh();
                                self.show_toast(
                                    format!("Profil '{}' diterapkan ({} tweak)", prof.name, ok_cnt),
                                    true,
                                );
                            }
                            Err(e) => self.show_toast(e, false),
                        },
                        FilePickerMode::BackupDir => {}
                    }
                }
                UiAction::FilePickerSelectCurrentDir => {
                    self.backup_dir = self.file_picker.current_dir.clone();
                    self.file_picker.open = false;
                    self.show_toast(format!("Folder backup: {}", self.backup_dir), true);
                }
                UiAction::RunBootBackup => {
                    match backup_boot_partition(&mut self.shell, &self.backup_dir) {
                        Ok(msg) => self.show_toast(msg, true),
                        Err(e) => self.show_toast(e, false),
                    }
                }
                UiAction::RunFlashZip => {
                    if self.selected_zip.is_empty() {
                        self.show_toast("Pilih file ZIP AnyKernel3 terlebih dahulu", false);
                    } else {
                        self.confirm_flash = false;
                        match flash_anykernel3(&mut self.shell, &self.selected_zip) {
                            Ok(log) => {
                                self.flash_log = log;
                                self.show_toast("Flash selesai! Reboot jika diperlukan.", true);
                            }
                            Err(err) => {
                                self.flash_log = err;
                                self.show_toast("Flash gagal — cek log di bawah", false);
                            }
                        }
                    }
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
                    // Left title + short kernel info
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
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
                        // Refresh button
                        let (r_rect, r_resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                        ui.painter()
                            .rect_filled(r_rect, Rounding::same(10.0), pal.surface_hi);
                        draw_icon(ui.painter(), r_rect.center(), 17.0, IconKind::Refresh, pal.text);
                        if r_resp.clicked() {
                            actions.push(UiAction::RefreshNow);
                        }

                        // Accent theme button
                        let (p_rect, p_resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                        ui.painter()
                            .rect_filled(p_rect, Rounding::same(10.0), pal.surface_hi);
                        draw_icon(ui.painter(), p_rect.center(), 16.0, IconKind::Palette, pal.accent);
                        if p_resp.clicked() {
                            actions.push(UiAction::CycleAccent);
                        }

                        // Root badge
                        let badge_col = if self.snap.system.is_rooted {
                            pal.ok
                        } else {
                            pal.warn
                        };
                        let badge_txt = if self.snap.system.is_rooted {
                            "ROOT"
                        } else {
                            "READ-ONLY"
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
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(tab_w, 46.0), Sense::click());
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
        // 1. Hero KPI Grid (CPU Load, Battery, Temp)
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
                let right = format!(
                    "{} · {}",
                    format_freq_khz(cl.cur_freq),
                    cl.governor
                );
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
                    format!(
                        "{:.0} / {} MB ({})",
                        z_used, z.disksize_mb, z.algorithm
                    )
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
        // Core Online/Offline grid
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

        // Per-cluster FKM controls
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

                // Collapsible Governor Tunables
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
        // 1. GPU Card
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

        // 2. Battery Control & Monitor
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
                        ui.label(egui::RichText::new("Izinkan Pengisian Daya").size(13.5).color(pal.text));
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

        // 3. Thermal Zones
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Thermometer, "Sensor Suhu (Thermal Zones)", pal);
            ui.add_space(6.0);
            if self.snap.thermals.is_empty() {
                ui.label(egui::RichText::new("Tidak ada sensor thermal terbaca.").color(pal.text_dim));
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
        // 1. LIVE ZRAM Status Card (Read-Only accurate readout)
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
                    &format!("{:.0} / {} MB ({:.0}%)", used, z.disksize_mb, (frac * 100.0).min(100.0)),
                    frac,
                    pal.accent,
                    pal,
                );
            }
        });

        ui.add_space(10.0);

        // 2. ZRAM Configurator (Explicit Apply — never touches kernel until user clicks Apply!)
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

        // 3. Virtual Memory (VM) Tunables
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
            vm_row("Swappiness (0-100)", "/proc/sys/vm/swappiness", &mut self.vm_swappiness);
            vm_row("VFS Cache Pressure", "/proc/sys/vm/vfs_cache_pressure", &mut self.vm_vfs);
            vm_row("Dirty Ratio", "/proc/sys/vm/dirty_ratio", &mut self.vm_dirty);
            vm_row("Dirty Background Ratio", "/proc/sys/vm/dirty_background_ratio", &mut self.vm_dirty_bg);
        });

        ui.add_space(10.0);

        // 4. I/O Schedulers
        card(ui, pal, |ui| {
            section_header(ui, IconKind::Memory, "I/O Scheduler & Read-Ahead", pal);
            ui.add_space(6.0);
            if self.snap.blocks.is_empty() {
                ui.label(egui::RichText::new("Tidak ada block device terbaca.").color(pal.text_dim));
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
                    if setting_row(ui, "I/O Scheduler", "Antrean baca/tulis storage", &b.scheduler, pal) {
                        let opts = b.avail_schedulers.iter().map(|s| (s.clone(), s.clone())).collect();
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
        // 1. Apply on Boot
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

        // 2. AnyKernel3 Flasher with Built-in File Picker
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

        // 3. Profiles (Export / Import with File Picker) & Boot Backup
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

        // 4. KCAL Color Control (only shown if kernel supports it)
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

        // 5. Wakelock Blocker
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

        // Dimmed backdrop
        egui::Area::new(egui::Id::new("picker_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (_, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 175));
                if resp.clicked() {
                    self.picker = None;
                }
            });

        // Bottom-sheet style panel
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

                        // Top drag handle bar
                        let (h_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                        let bar = Rect::from_center_size(h_rect.center(), Vec2::new(42.0, 4.0));
                        ui.painter().rect_filled(bar, Rounding::same(2.0), pal.border);
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(&sheet.title).size(16.0).strong().color(pal.text));
                                if !sheet.subtitle.is_empty() {
                                    ui.label(egui::RichText::new(&sheet.subtitle).size(11.5).color(pal.text_dim));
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
                ui.painter()
                    .rect_filled(screen, Rounding::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 190));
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

                        // Quick shortcut pills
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
                                actions.push(UiAction::FilePickerNavigate("/sdcard/Download".to_string()));
                            }
                            if pill_button(
                                ui,
                                "KernelPulse",
                                cur_dir == "/sdcard/KernelPulse",
                                pal.accent,
                                pal,
                            ) {
                                actions.push(UiAction::FilePickerNavigate("/sdcard/KernelPulse".to_string()));
                            }
                        });

                        if mode == FilePickerMode::BackupDir {
                            ui.add_space(6.0);
                            let pick_btn = egui::Button::new(
                                egui::RichText::new("Pilih Folder Ini").strong().color(Color32::BLACK),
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
                                    let (rect, resp) =
                                        ui.allocate_exact_size(Vec2::new(row_w, 44.0), Sense::click());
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
                                            actions.push(UiAction::FilePickerNavigate(entry.path.clone()));
                                        } else {
                                            actions.push(UiAction::FilePickerSelectFile(entry.path.clone()));
                                        }
                                    }
                                    ui.add_space(4.0);
                                }

                                if shown == 0 {
                                    ui.add_space(16.0);
                                    ui.label(
                                        egui::RichText::new("Tidak ada file yang cocok di folder ini.")
                                            .size(12.5)
                                            .color(pal.text_dim),
                                    );
                                }
                            });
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
        // Periodic read-only sensor refresh (paused while modal open)
        if self.auto_refresh
            && self.picker.is_none()
            && !self.file_picker.open
            && self.last_refresh.elapsed() >= Duration::from_millis(1500)
        {
            self.do_refresh();
        }
        ctx.request_repaint_after(Duration::from_millis(1500));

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
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |builder| {
            builder.with_android_app(app);
        })),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "KernelPulse",
        options,
        Box::new(|cc| Ok(Box::new(KernelPulseApp::new(cc)))),
    );
}
