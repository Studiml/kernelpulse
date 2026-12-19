mod kernel;
mod shell;
mod ui;

use eframe::egui;
use kernel::*;
use shell::RootShell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use ui::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    CpuGpu,
    BatteryThermal,
    MemoryIo,
    Misc,
    Tools,
}

struct KernelPulseApp {
    tab: Tab,
    shared_snap: Arc<Mutex<SystemSnapshot>>,
    async_log: Arc<Mutex<String>>,
    busy_task: Arc<Mutex<bool>>,
    cpu_history: VecDeque<f32>,
    temp_history: VecDeque<f32>,
    ma_history: VecDeque<f32>,
    saved_tweaks: HashMap<String, String>,
    apply_on_boot: bool,
    boot_delay_sec: u32,
    json_path: String,
    ak3_zip_path: String,
    custom_script: String,
    explorer_path: String,
    explorer_entries: Vec<String>,
    explorer_value: String,
    explorer_selected_file: String,
    tunable_edits: HashMap<String, String>,
    zram_size_mb: u64,
    status_toast: String,
}

impl KernelPulseApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_fkm_theme(&cc.egui_ctx);

        let shared_snap = Arc::new(Mutex::new(SystemSnapshot::default()));
        let bg_snap = Arc::clone(&shared_snap);
        let ctx_clone = cc.egui_ctx.clone();

        thread::spawn(move || {
            let mut reader = KernelReader::new();
            loop {
                let snap = reader.read_snapshot();
                if let Ok(mut guard) = bg_snap.lock() {
                    // Pertahankan tunables lama jika tick ini tidak membaca ulang tunables
                    let prev_clusters = guard.clusters.clone();
                    let mut next = snap;
                    for c in &mut next.clusters {
                        if c.tunables.is_empty() {
                            if let Some(old) = prev_clusters.iter().find(|o| o.path == c.path) {
                                c.tunables = old.tunables.clone();
                            }
                        }
                    }
                    *guard = next;
                }
                ctx_clone.request_repaint();
                thread::sleep(Duration::from_millis(1200));
            }
        });

        Self {
            tab: Tab::Dashboard,
            shared_snap,
            async_log: Arc::new(Mutex::new(String::new())),
            busy_task: Arc::new(Mutex::new(false)),
            cpu_history: VecDeque::with_capacity(40),
            temp_history: VecDeque::with_capacity(40),
            ma_history: VecDeque::with_capacity(40),
            saved_tweaks: HashMap::new(),
            apply_on_boot: false,
            boot_delay_sec: 45,
            json_path: "/sdcard/Download/kernelpulse_profile.json".into(),
            ak3_zip_path: "/sdcard/Download/kernel.zip".into(),
            custom_script: "uname -a\ngetprop ro.product.model\nuptime".into(),
            explorer_path: "/sys/devices/system/cpu/cpufreq".into(),
            explorer_entries: Vec::new(),
            explorer_value: String::new(),
            explorer_selected_file: String::new(),
            tunable_edits: HashMap::new(),
            zram_size_mb: 2048,
            status_toast: "KernelPulse v2 siap.".into(),
        }
    }

    fn apply_tweak(&mut self, path: &str, val: &str, label: &str) {
        match RootShell::write_node(path, val) {
            Ok(_) => {
                self.saved_tweaks.insert(path.to_string(), val.to_string());
                self.status_toast = format!("{} -> {}", label, val);
            }
            Err(e) => self.status_toast = format!("Gagal ({}): {}", label, e),
        }
    }

    fn run_background_task(&mut self, label: &str, task: impl FnOnce() -> Result<String, String> + Send + 'static) {
        if let Ok(mut b) = self.busy_task.lock() {
            if *b {
                self.status_toast = "Tunggu proses sebelumnya selesai...".into();
                return;
            }
            *b = true;
        }
        self.status_toast = format!("Menjalankan {}...", label);
        let log_arc = Arc::clone(&self.async_log);
        let busy_arc = Arc::clone(&self.busy_task);
        let title = label.to_string();

        thread::spawn(move || {
            let text = match task() {
                Ok(out) => format!("[OK] {}\n{}", title, out),
                Err(err) => format!("[ERROR] {}\n{}", title, err),
            };
            if let Ok(mut l) = log_arc.lock() {
                *l = text;
            }
            if let Ok(mut b) = busy_arc.lock() {
                *b = false;
            }
        });
    }
}

impl eframe::App for KernelPulseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let snap = self.shared_snap.lock().map(|g| g.clone()).unwrap_or_default();

        if self.cpu_history.len() >= 40 { self.cpu_history.pop_front(); }
        self.cpu_history.push_back(snap.cpu_load_pct);
        if self.temp_history.len() >= 40 { self.temp_history.pop_front(); }
        self.temp_history.push_back(snap.cpu_temp_c);
        if self.ma_history.len() >= 40 { self.ma_history.pop_front(); }
        self.ma_history.push_back(snap.battery.current_ma.abs());

        // Top App Bar Material 3
        let top_frame = egui::Frame::none()
            .fill(SURFACE_CARD)
            .inner_margin(egui::Margin {
                left: 14.0_f32,
                right: 14.0_f32,
                top: 34.0_f32,
                bottom: 10.0_f32,
            })
            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE));

        egui::TopBottomPanel::top("top_header").frame(top_frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new("KernelPulse").size(20.0_f32).strong().color(TEXT_PRIMARY));
                    let sub = if snap.has_root && !snap.device.model.is_empty() {
                        format!("{} • {}", snap.device.model, snap.device.soc)
                    } else {
                        "Android Kernel Manager".into()
                    };
                    ui.label(egui::RichText::new(sub).size(11.5_f32).color(TEXT_MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if snap.has_root {
                        status_pill(ui, &snap.device.root_provider, ACCENT_EMERALD);
                    } else {
                        status_pill(ui, "NO ROOT", ACCENT_RED);
                    }
                });
            });
        });

        // Bottom Navigation Bar Material 3 (ala Franco Kernel Manager)
        let nav_frame = egui::Frame::none()
            .fill(SURFACE_CARD)
            .inner_margin(egui::Margin {
                left: 4.0_f32,
                right: 4.0_f32,
                top: 4.0_f32,
                bottom: 18.0_f32,
            })
            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE));

        egui::TopBottomPanel::bottom("bottom_nav").frame(nav_frame).show(ctx, |ui| {
            // Mini toast bar tepat di atas nav jika ada pesan
            ui.horizontal(|ui| {
                ui.add_space(10.0_f32);
                ui.label(egui::RichText::new(&self.status_toast).size(11.0_f32).color(ACCENT_CYAN));
            });
            ui.add_space(2.0_f32);

            let items = [
                (Tab::Dashboard, NavIcon::Dashboard, "Home"),
                (Tab::CpuGpu, NavIcon::Cpu, "CPU/GPU"),
                (Tab::BatteryThermal, NavIcon::Battery, "Battery"),
                (Tab::MemoryIo, NavIcon::Memory, "Mem/IO"),
                (Tab::Misc, NavIcon::Tune, "Misc"),
                (Tab::Tools, NavIcon::Tools, "Tools"),
            ];
            let w = (ui.available_width() / items.len() as f32).max(46.0_f32);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0_f32;
                for (t, icon, label) in items {
                    if bottom_nav_item(ui, icon, label, self.tab == t, w) {
                        self.tab = t;
                    }
                }
            });
        });

        // Konten Utama
        let body_frame = egui::Frame::none()
            .fill(BG_AMOLED)
            .inner_margin(egui::Margin::symmetric(12.0_f32, 10.0_f32));

        egui::CentralPanel::default().frame(body_frame).show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match self.tab {
                        Tab::Dashboard => self.screen_dashboard(ui, &snap),
                        Tab::CpuGpu => self.screen_cpu_gpu(ui, &snap),
                        Tab::BatteryThermal => self.screen_battery_thermal(ui, &snap),
                        Tab::MemoryIo => self.screen_memory_io(ui, &snap),
                        Tab::Misc => self.screen_misc(ui, &snap),
                        Tab::Tools => self.screen_tools(ui, &snap),
                    }
                    ui.add_space(12.0_f32);
                });
        });
    }
}

impl KernelPulseApp {
    fn screen_dashboard(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        if !snap.has_root {
            m3_card(ui, |ui| {
                section_title(ui, "Akses Root Diperlukan", None, ACCENT_RED);
                ui.label("Berikan izin Superuser di Magisk / KernelSU / APatch agar semua sensor dan kontrol kernel aktif.");
            });
        }

        // 4 Arc Gauges dalam Grid 2x2 (Persis gaya dashboard FKM)
        let ram_frac = if snap.mem_io.ram_total_mb > 0 {
            snap.mem_io.ram_used_mb as f32 / snap.mem_io.ram_total_mb as f32
        } else {
            0.0_f32
        };

        ui.columns(2, |cols| {
            arc_gauge_card(
                &mut cols[0],
                "CPU LOAD",
                &format!("{:.0}%", snap.cpu_load_pct),
                &format!("{:.1}°C", snap.cpu_temp_c),
                snap.cpu_load_pct / 100.0_f32,
                ACCENT_CYAN,
            );
            arc_gauge_card(
                &mut cols[1],
                "GPU LOAD",
                &format!("{}%", snap.gpu.busy_pct),
                &format!("{} MHz", snap.gpu.cur_hz / 1_000_000),
                snap.gpu.busy_pct as f32 / 100.0_f32,
                ACCENT_PURPLE,
            );
        });
        ui.add_space(8.0_f32);
        ui.columns(2, |cols| {
            arc_gauge_card(
                &mut cols[0],
                "RAM USAGE",
                &format!("{:.0}%", ram_frac * 100.0_f32),
                &format!("{}/{} MB", snap.mem_io.ram_used_mb, snap.mem_io.ram_total_mb),
                ram_frac,
                ACCENT_AMBER,
            );
            arc_gauge_card(
                &mut cols[1],
                "BATTERY",
                &format!("{}%", snap.battery.level),
                &format!("{:.0} mA • {:.1}°C", snap.battery.current_ma, snap.battery.temp_c),
                snap.battery.level as f32 / 100.0_f32,
                ACCENT_EMERALD,
            );
        });
        ui.add_space(10.0_f32);

        // Quick Performance Profiles
        m3_card(ui, |ui| {
            section_title(ui, "Performance Profiles", Some("1-Tap"), ACCENT_CYAN);
            ui.columns(2, |cols| {
                if action_button(&mut cols[0], "Battery Saver", ACCENT_EMERALD) {
                    self.status_toast = apply_profile(PerfProfile::Battery, snap, &mut self.saved_tweaks);
                }
                if action_button(&mut cols[1], "Balanced", ACCENT_CYAN) {
                    self.status_toast = apply_profile(PerfProfile::Balanced, snap, &mut self.saved_tweaks);
                }
            });
            ui.add_space(6.0_f32);
            ui.columns(2, |cols| {
                if action_button(&mut cols[0], "Performance", ACCENT_AMBER) {
                    self.status_toast = apply_profile(PerfProfile::Performance, snap, &mut self.saved_tweaks);
                }
                if action_button(&mut cols[1], "Gaming Max", ACCENT_CORAL) {
                    self.status_toast = apply_profile(PerfProfile::Gaming, snap, &mut self.saved_tweaks);
                }
            });
        });

        // Live Per-Core Frequencies Grid (ala FKM Dashboard)
        if !snap.cores.is_empty() {
            m3_card(ui, |ui| {
                section_title(ui, "CPU Cores Live", Some(&format!("{} Cores", snap.cores.len())), ACCENT_CYAN);
                for pair in snap.cores.chunks(2) {
                    ui.columns(2, |cols| {
                        for (idx, core) in pair.iter().enumerate() {
                            let pct = if core.online && core.max_mhz > 0 {
                                (core.cur_mhz as f32 / core.max_mhz as f32).clamp(0.0_f32, 1.0_f32)
                            } else {
                                0.0_f32
                            };
                            let bar_col = if !core.online {
                                TEXT_MUTED
                            } else if pct > 0.8_f32 {
                                ACCENT_CORAL
                            } else {
                                ACCENT_CYAN
                            };
                            egui::Frame::none()
                                .fill(SURFACE_ELEVATED)
                                .rounding(egui::Rounding::same(10.0_f32))
                                .inner_margin(egui::Margin::symmetric(10.0_f32, 6.0_f32))
                                .show(&mut cols[idx], |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(format!("CPU{}", core.index)).size(12.0_f32).strong());
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let txt = if core.online { format!("{} MHz", core.cur_mhz) } else { "OFFLINE".into() };
                                            ui.label(egui::RichText::new(txt).size(11.5_f32).color(bar_col));
                                        });
                                    });
                                    ui.add(egui::ProgressBar::new(pct).desired_height(4.0_f32).fill(bar_col));
                                });
                        }
                    });
                    ui.add_space(6.0_f32);
                }
            });
        }

        // Live Sparklines
        sparkline_card(
            ui,
            "CPU Load History",
            &format!("{:.0}%", snap.cpu_load_pct),
            &self.cpu_history,
            0.0_f32,
            100.0_f32,
            ACCENT_CYAN,
        );
        sparkline_card(
            ui,
            "SoC Temperature",
            &format!("{:.1} °C", snap.cpu_temp_c),
            &self.temp_history,
            20.0_f32,
            85.0_f32,
            ACCENT_CORAL,
        );

        // Info Kernel & Sistem
        m3_card(ui, |ui| {
            section_title(ui, "System Info", Some(&format!("Slot {}", snap.device.active_slot)), ACCENT_PURPLE);
            ui.label(egui::RichText::new(&snap.device.kernel_version).size(12.0_f32).color(TEXT_MUTED));
            ui.add_space(4.0_f32);
            ui.horizontal(|ui| {
                status_pill(ui, &format!("Uptime: {}", snap.uptime_text), ACCENT_CYAN);
                status_pill(ui, &format!("Saved Tweaks: {}", self.saved_tweaks.len()), ACCENT_EMERALD);
            });
        });
    }

    fn screen_cpu_gpu(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        // CPU Clusters (Min/Max Freq + Governor + Governor Tunables)
        for c in &snap.clusters {
            m3_card(ui, |ui| {
                section_title(
                    ui,
                    &format!("{} (CPU {})", c.friendly_name, c.affected_cpus),
                    Some(&format!("{} MHz", c.cur_khz / 1000)),
                    ACCENT_CYAN,
                );

                // Min Frequency Chips
                ui.label(egui::RichText::new(format!("Min Frequency: {} MHz", c.min_khz / 1000)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    let step = (c.available_freqs.len() / 6).max(1);
                    for (i, &f) in c.available_freqs.iter().enumerate() {
                        if i % step == 0 || i == c.available_freqs.len() - 1 || f == c.min_khz {
                            if pill_chip(ui, &format!("{}M", f / 1000), f == c.min_khz, ACCENT_EMERALD) {
                                self.apply_tweak(&format!("{}/scaling_min_freq", c.path), &f.to_string(), &format!("{} Min", c.name));
                            }
                        }
                    }
                });

                ui.add_space(6.0_f32);
                // Max Frequency Chips
                ui.label(egui::RichText::new(format!("Max Frequency: {} MHz", c.max_khz / 1000)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    let step = (c.available_freqs.len() / 6).max(1);
                    for (i, &f) in c.available_freqs.iter().enumerate() {
                        if i % step == 0 || i == c.available_freqs.len() - 1 || f == c.max_khz {
                            if pill_chip(ui, &format!("{}M", f / 1000), f == c.max_khz, ACCENT_CYAN) {
                                self.apply_tweak(&format!("{}/scaling_max_freq", c.path), &f.to_string(), &format!("{} Max", c.name));
                            }
                        }
                    }
                });

                ui.add_space(6.0_f32);
                // Governor Chips
                ui.label(egui::RichText::new(format!("Governor: {}", c.governor)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    for g in &c.available_governors {
                        if pill_chip(ui, g, g == &c.governor, ACCENT_PURPLE) {
                            self.apply_tweak(&format!("{}/scaling_governor", c.path), g, &format!("{} Gov", c.name));
                        }
                    }
                });

                // Governor Tunables (Expandable)
                if !c.tunables.is_empty() {
                    ui.add_space(6.0_f32);
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!("Governor Tunables ({})", c.governor)).color(ACCENT_AMBER),
                    )
                    .id_salt(format!("tun_{}", c.name))
                    .show(ui, |ui| {
                        for (t_name, t_path, t_val) in &c.tunables {
                            let mut clicked_val: Option<String> = None;
                            {
                                let buf = self
                                    .tunable_edits
                                    .entry(t_path.clone())
                                    .or_insert_with(|| t_val.clone());
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(t_name).size(12.0_f32));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.button("Set").clicked() {
                                            clicked_val = Some(buf.clone());
                                        }
                                        ui.add(egui::TextEdit::singleline(buf).desired_width(82.0_f32));
                                    });
                                });
                            }
                            if let Some(v) = clicked_val {
                                self.apply_tweak(t_path, &v, t_name);
                            }
                        }
                    });
                }
            });
        }

        // CPU Core Control (Online / Offline)
        if snap.cores.len() > 1 {
            m3_card(ui, |ui| {
                section_title(ui, "CPU Core Control", Some("CPU0 Protected"), ACCENT_EMERALD);
                for core in &snap.cores {
                    if core.index == 0 {
                        continue;
                    }
                    let mut on = core.online;
                    ui.horizontal(|ui| {
                        ui.label(format!("CPU Core {} ({} MHz)", core.index, core.cur_mhz));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if material_switch(ui, &mut on) {
                                let p = format!("/sys/devices/system/cpu/cpu{}/online", core.index);
                                self.apply_tweak(&p, if on { "1" } else { "0" }, &format!("CPU{}", core.index));
                            }
                        });
                    });
                }
            });
        }

        // GPU Manager (Adreno / Mali / Devfreq)
        m3_card(ui, |ui| {
            let gpu_sub = if snap.gpu.supported {
                format!("{} MHz • {}%", snap.gpu.cur_hz / 1_000_000, snap.gpu.busy_pct)
            } else {
                "Unsupported".into()
            };
            section_title(
                ui,
                if snap.gpu.supported { &snap.gpu.label } else { "GPU Manager" },
                Some(&gpu_sub),
                ACCENT_PURPLE,
            );
            if !snap.gpu.supported {
                ui.label(egui::RichText::new("Node devfreq GPU tidak ditemukan di perangkat ini.").color(TEXT_MUTED));
                return;
            }

            if !snap.gpu.available_freqs_hz.is_empty() {
                ui.label(egui::RichText::new(format!("Max GPU Freq: {} MHz", snap.gpu.max_hz / 1_000_000)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    for &f in &snap.gpu.available_freqs_hz {
                        if pill_chip(ui, &format!("{}M", f / 1_000_000), f == snap.gpu.max_hz, ACCENT_PURPLE) {
                            self.apply_tweak(&format!("{}/max_freq", snap.gpu.devfreq_path), &f.to_string(), "GPU Max Freq");
                        }
                    }
                });
                ui.add_space(6.0_f32);
                ui.label(egui::RichText::new(format!("Min GPU Freq: {} MHz", snap.gpu.min_hz / 1_000_000)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    for &f in &snap.gpu.available_freqs_hz {
                        if pill_chip(ui, &format!("{}M", f / 1_000_000), f == snap.gpu.min_hz, ACCENT_CYAN) {
                            self.apply_tweak(&format!("{}/min_freq", snap.gpu.devfreq_path), &f.to_string(), "GPU Min Freq");
                        }
                    }
                });
            }

            if !snap.gpu.available_governors.is_empty() {
                ui.add_space(6.0_f32);
                ui.label(egui::RichText::new(format!("GPU Governor: {}", snap.gpu.governor)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    for g in &snap.gpu.available_governors {
                        if pill_chip(ui, g, g == &snap.gpu.governor, ACCENT_AMBER) {
                            self.apply_tweak(&format!("{}/governor", snap.gpu.devfreq_path), g, "GPU Governor");
                        }
                    }
                });
            }

            if let Some(ref bp) = snap.gpu.adreno_boost_path {
                ui.add_space(6.0_f32);
                ui.label(egui::RichText::new(format!("Adreno Boost: Level {}", snap.gpu.adreno_boost)).size(12.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    for (lvl, name) in [(0, "Off"), (1, "Low"), (2, "Med"), (3, "High")] {
                        if pill_chip(ui, name, snap.gpu.adreno_boost == lvl, ACCENT_CORAL) {
                            self.apply_tweak(bp, &lvl.to_string(), "Adreno Boost");
                        }
                    }
                });
            }
        });
    }

    fn screen_battery_thermal(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        m3_card(ui, |ui| {
            section_title(ui, "Battery Telemetry", Some(&snap.battery.status), ACCENT_EMERALD);
            ui.columns(2, |cols| {
                cols[0].label(egui::RichText::new(format!("Level: {}%", snap.battery.level)).strong());
                cols[0].label(format!("Arus: {:.0} mA", snap.battery.current_ma));
                cols[0].label(format!("Daya: {:.2} W", snap.battery.power_watts));
                cols[1].label(format!("Tegangan: {} mV", snap.battery.voltage_mv));
                cols[1].label(format!("Suhu: {:.1} °C", snap.battery.temp_c));
                cols[1].label(format!("Health: {} ({})", snap.battery.health, snap.battery.technology));
            });
            if let Some(cycles) = snap.battery.cycle_count {
                ui.label(egui::RichText::new(format!("Charge Cycles: {}", cycles)).size(12.0_f32).color(TEXT_MUTED));
            }
        });

        sparkline_card(
            ui,
            "Battery Current Flow (mA)",
            &format!("{:.0} mA", snap.battery.current_ma),
            &self.ma_history,
            0.0_f32,
            4000.0_f32,
            ACCENT_EMERALD,
        );

        m3_card(ui, |ui| {
            section_title(ui, "Charging Controls", None, ACCENT_AMBER);
            if let Some(ref p) = snap.battery.charge_toggle_path {
                let mut en = snap.battery.charging_enabled;
                ui.horizontal(|ui| {
                    ui.label("Izinkan Pengisian Daya (Charging)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, &mut en) {
                            let val = if p.contains("suspend") || p.contains("slate") {
                                if en { "0" } else { "1" }
                            } else if en {
                                "1"
                            } else {
                                "0"
                            };
                            self.apply_tweak(p, val, "Charging Switch");
                        }
                    });
                });
            } else {
                ui.label(egui::RichText::new("Kernel ini tidak menyediakan sakelar stop charging.").color(TEXT_MUTED));
            }

            if let Some(ref fp) = snap.battery.fast_charge_path {
                let mut fc = snap.battery.fast_charge_enabled;
                ui.horizontal(|ui| {
                    ui.label("USB Fast Charge");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, &mut fc) {
                            self.apply_tweak(fp, if fc { "1" } else { "0" }, "USB Fast Charge");
                        }
                    });
                });
            }
        });

        // Thermal Zones Monitor
        m3_card(ui, |ui| {
            section_title(ui, "Thermal Sensors Live", Some(&format!("{} Zones", snap.thermals.len())), ACCENT_CORAL);
            for z in snap.thermals.iter().take(12) {
                let frac = ((z.temp_c - 20.0_f32) / 65.0_f32).clamp(0.0_f32, 1.0_f32);
                let col = if z.temp_c >= 65.0_f32 {
                    ACCENT_RED
                } else if z.temp_c >= 48.0_f32 {
                    ACCENT_CORAL
                } else {
                    ACCENT_EMERALD
                };
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&z.name).size(12.0_f32));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(format!("{:.1} °C", z.temp_c)).size(12.0_f32).strong().color(col));
                    });
                });
                ui.add(egui::ProgressBar::new(frac).desired_height(4.0_f32).fill(col));
                ui.add_space(4.0_f32);
            }
        });
    }

    fn screen_memory_io(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        // RAM & Drop Caches
        m3_card(ui, |ui| {
            section_title(ui, "RAM & ZRAM Overview", None, ACCENT_AMBER);
            let ram_f = if snap.mem_io.ram_total_mb > 0 {
                snap.mem_io.ram_used_mb as f32 / snap.mem_io.ram_total_mb as f32
            } else { 0.0_f32 };
            let swap_f = if snap.mem_io.swap_total_mb > 0 {
                snap.mem_io.swap_used_mb as f32 / snap.mem_io.swap_total_mb as f32
            } else { 0.0_f32 };

            ui.label(format!("RAM: {} / {} MB", snap.mem_io.ram_used_mb, snap.mem_io.ram_total_mb));
            ui.add(egui::ProgressBar::new(ram_f).fill(ACCENT_AMBER));
            ui.add_space(4.0_f32);
            ui.label(format!("Swap / ZRAM: {} / {} MB", snap.mem_io.swap_used_mb, snap.mem_io.swap_total_mb));
            ui.add(egui::ProgressBar::new(swap_f).fill(ACCENT_PURPLE));
            ui.add_space(8.0_f32);

            if action_button(ui, "Bersihkan Cache RAM (Drop Caches)", ACCENT_CYAN) {
                match drop_ram_caches() {
                    Ok(m) | Err(m) => self.status_toast = m,
                }
            }
        });

        // ZRAM Configurator
        if snap.mem_io.zram_supported {
            m3_card(ui, |ui| {
                section_title(ui, "ZRAM Configurator", Some(&snap.mem_io.zram_algo_active), ACCENT_PURPLE);
                ui.label("Pilih Ukuran ZRAM:");
                ui.horizontal_wrapped(|ui| {
                    for mb in [1024u64, 2048, 3072, 4096, 6144] {
                        if pill_chip(ui, &format!("{} GB", mb / 1024), self.zram_size_mb == mb, ACCENT_PURPLE) {
                            self.zram_size_mb = mb;
                        }
                    }
                });
                ui.add_space(6.0_f32);
                ui.label("Terapkan dengan Algoritma Kompresi:");
                ui.horizontal_wrapped(|ui| {
                    for algo in &snap.mem_io.zram_algos {
                        if pill_chip(ui, algo, algo == &snap.mem_io.zram_algo_active, ACCENT_CYAN) {
                            let sz = self.zram_size_mb;
                            let a = algo.clone();
                            self.run_background_task("ZRAM Reconfig", move || configure_zram(sz, &a));
                        }
                    }
                });
            });
        }

        // Virtual Memory Tunables
        m3_card(ui, |ui| {
            section_title(ui, "Virtual Memory (VM)", None, ACCENT_CYAN);
            ui.label(format!("Swappiness: {}", snap.mem_io.swappiness));
            ui.horizontal_wrapped(|ui| {
                for v in [10, 30, 60, 100, 130] {
                    if pill_chip(ui, &v.to_string(), snap.mem_io.swappiness == v, ACCENT_CYAN) {
                        self.apply_tweak("/proc/sys/vm/swappiness", &v.to_string(), "Swappiness");
                    }
                }
            });
            ui.add_space(4.0_f32);
            ui.label(format!("VFS Cache Pressure: {}", snap.mem_io.vfs_cache_pressure));
            ui.horizontal_wrapped(|ui| {
                for v in [50, 75, 100, 150] {
                    if pill_chip(ui, &v.to_string(), snap.mem_io.vfs_cache_pressure == v, ACCENT_EMERALD) {
                        self.apply_tweak("/proc/sys/vm/vfs_cache_pressure", &v.to_string(), "VFS Cache Pressure");
                    }
                }
            });
            ui.add_space(4.0_f32);
            ui.label(format!("Dirty Ratio / BG Ratio: {}% / {}%", snap.mem_io.dirty_ratio, snap.mem_io.dirty_bg_ratio));
            ui.horizontal_wrapped(|ui| {
                for (lbl, dr, bg) in [("Low Latency", 10, 5), ("Balanced", 20, 10), ("Throughput", 40, 20)] {
                    if pill_chip(ui, lbl, snap.mem_io.dirty_ratio == dr, ACCENT_AMBER) {
                        self.apply_tweak("/proc/sys/vm/dirty_ratio", &dr.to_string(), "Dirty Ratio");
                        self.apply_tweak("/proc/sys/vm/dirty_background_ratio", &bg.to_string(), "Dirty BG");
                    }
                }
            });
        });

        // I/O Scheduler & Read-Ahead
        m3_card(ui, |ui| {
            section_title(
                ui,
                "I/O Scheduler & Storage",
                Some(&snap.mem_io.active_scheduler),
                ACCENT_EMERALD,
            );
            if let Some(ref dev) = snap.mem_io.block_dev {
                ui.label(egui::RichText::new(format!("Block Device: {}", dev)).size(11.5_f32).color(TEXT_MUTED));
                ui.horizontal_wrapped(|ui| {
                    for s in &snap.mem_io.available_schedulers {
                        if pill_chip(ui, s, s == &snap.mem_io.active_scheduler, ACCENT_EMERALD) {
                            self.apply_tweak(&format!("{}/queue/scheduler", dev), s, "I/O Scheduler");
                        }
                    }
                });
                ui.add_space(6.0_f32);
                ui.label(format!("Read-Ahead Buffer: {} KB", snap.mem_io.read_ahead_kb));
                ui.horizontal_wrapped(|ui| {
                    for kb in [128, 256, 512, 1024, 2048] {
                        if pill_chip(ui, &format!("{} KB", kb), snap.mem_io.read_ahead_kb == kb, ACCENT_CYAN) {
                            self.apply_tweak(&format!("{}/queue/read_ahead_kb", dev), &kb.to_string(), "Read-Ahead");
                        }
                    }
                });
                ui.add_space(6.0_f32);
                let mut io_st = snap.mem_io.iostats_enabled;
                ui.horizontal(|ui| {
                    ui.label("I/O Stats (Matikan untuk hemat overhead)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, &mut io_st) {
                            self.apply_tweak(&format!("{}/queue/iostats", dev), if io_st { "1" } else { "0" }, "I/O Stats");
                        }
                    });
                });
            }
        });
    }

    fn screen_misc(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        // Display & KCAL
        m3_card(ui, |ui| {
            section_title(ui, "Display & KCAL Color", None, ACCENT_CYAN);
            if snap.misc.kcal_supported {
                ui.label(format!(
                    "RGB: {} / {} / {}  |  Sat: {}  |  Cont: {}",
                    snap.misc.kcal_r, snap.misc.kcal_g, snap.misc.kcal_b, snap.misc.kcal_sat, snap.misc.kcal_cont
                ));
                ui.horizontal_wrapped(|ui| {
                    if pill_chip(ui, "Stock Natural", snap.misc.kcal_sat == 255, ACCENT_CYAN) {
                        let _ = RootShell::write_node("/sys/devices/platform/kcal_ctrl.0/kcal_enable", "1");
                        self.apply_tweak("/sys/devices/platform/kcal_ctrl.0/kcal", "256 256 256", "KCAL RGB");
                        self.apply_tweak("/sys/devices/platform/kcal_ctrl.0/kcal_sat", "255", "KCAL Sat");
                    }
                    if pill_chip(ui, "AMOLED Vivid", snap.misc.kcal_sat == 285, ACCENT_PURPLE) {
                        let _ = RootShell::write_node("/sys/devices/platform/kcal_ctrl.0/kcal_enable", "1");
                        self.apply_tweak("/sys/devices/platform/kcal_ctrl.0/kcal", "256 256 256", "KCAL RGB");
                        self.apply_tweak("/sys/devices/platform/kcal_ctrl.0/kcal_sat", "285", "KCAL Sat");
                    }
                    if pill_chip(ui, "Warm Eye-Care", snap.misc.kcal_b < 230, ACCENT_AMBER) {
                        let _ = RootShell::write_node("/sys/devices/platform/kcal_ctrl.0/kcal_enable", "1");
                        self.apply_tweak("/sys/devices/platform/kcal_ctrl.0/kcal", "256 242 215", "KCAL Warm");
                    }
                });
            } else {
                ui.label(egui::RichText::new("Kernel ini belum menyertakan driver KCAL.").color(TEXT_MUTED));
            }

            if let Some(ref p) = snap.misc.dt2w_path {
                let mut en = snap.misc.dt2w_enabled;
                ui.horizontal(|ui| {
                    ui.label("Double Tap to Wake (DT2W)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, &mut en) {
                            self.apply_tweak(p, if en { "1" } else { "0" }, "DT2W");
                        }
                    });
                });
            }
            if let Some(ref p) = snap.misc.hbm_path {
                let mut en = snap.misc.hbm_enabled;
                ui.horizontal(|ui| {
                    ui.label("High Brightness Mode (HBM)");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if material_switch(ui, &mut en) {
                            self.apply_tweak(p, if en { "1" } else { "0" }, "HBM");
                        }
                    });
                });
            }
        });

        // Sound & Vibration
        if snap.misc.hp_gain_path.is_some() || snap.misc.vib_path.is_some() {
            m3_card(ui, |ui| {
                section_title(ui, "Sound & Haptics", None, ACCENT_PURPLE);
                if let Some(ref p) = snap.misc.hp_gain_path {
                    ui.label(format!("Headphone Gain: {} dB", snap.misc.hp_gain));
                    ui.horizontal_wrapped(|ui| {
                        for g in [-5, 0, 3, 6, 10] {
                            if pill_chip(ui, &format!("{} dB", g), snap.misc.hp_gain == g, ACCENT_PURPLE) {
                                self.apply_tweak(p, &format!("{} {}", g, g), "Headphone Gain");
                            }
                        }
                    });
                }
                if let Some(ref p) = snap.misc.vib_path {
                    ui.label(format!("Vibration Gain: {}", snap.misc.vib_val));
                    ui.horizontal_wrapped(|ui| {
                        for v in [30, 60, 80, 100] {
                            if pill_chip(ui, &format!("{}%", v), snap.misc.vib_val == v, ACCENT_CYAN) {
                                self.apply_tweak(p, &v.to_string(), "Vibration");
                            }
                        }
                    });
                }
            });
        }

        // Network TCP Congestion
        m3_card(ui, |ui| {
            section_title(ui, "TCP Congestion Control", Some(&snap.misc.tcp_algo), ACCENT_EMERALD);
            ui.horizontal_wrapped(|ui| {
                for algo in &snap.misc.available_tcp {
                    if pill_chip(ui, algo, algo == &snap.misc.tcp_algo, ACCENT_EMERALD) {
                        self.apply_tweak("/proc/sys/net/ipv4/tcp_congestion_control", algo, "TCP Algo");
                    }
                }
            });
        });

        // Wakelock Blocker
        m3_card(ui, |ui| {
            section_title(ui, "Kernel Wakelock Blocker", None, ACCENT_CORAL);
            if let Some(ref p) = snap.misc.wakelock_path {
                ui.label(egui::RichText::new("Aktif diblokir:").size(12.0_f32).color(TEXT_MUTED));
                ui.label(if snap.misc.blocked_wakelocks.is_empty() {
                    "(Belum ada)"
                } else {
                    snap.misc.blocked_wakelocks.as_str()
                });
                let common = ["qcom_rx_wakelock", "wlan_rx_wake", "NETLINK", "IPA_WS", "boeffla_wl"];
                ui.horizontal_wrapped(|ui| {
                    for wl in common {
                        let is_blocked = snap.misc.blocked_wakelocks.split(';').any(|x| x == wl);
                        if pill_chip(ui, wl, is_blocked, ACCENT_CORAL) {
                            let mut list: Vec<String> = snap
                                .misc
                                .blocked_wakelocks
                                .split(';')
                                .filter(|x| !x.is_empty())
                                .map(|s| s.to_string())
                                .collect();
                            if is_blocked {
                                list.retain(|x| x != wl);
                            } else {
                                list.push(wl.to_string());
                            }
                            let joined = list.join(";");
                            self.apply_tweak(p, &joined, "Wakelock Blocker");
                        }
                    }
                });
            } else {
                ui.label(egui::RichText::new("Kernel tidak mendukung boeffla_wl_blocker.").color(TEXT_MUTED));
            }
        });
    }

    fn screen_tools(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        let is_busy = self.busy_task.lock().map(|b| *b).unwrap_or(false);
        let log_output = self.async_log.lock().map(|l| l.clone()).unwrap_or_default();

        // 1. Apply on Boot
        m3_card(ui, |ui| {
            section_title(
                ui,
                "Apply on Boot",
                Some(&format!("{} tweaks", self.saved_tweaks.len())),
                ACCENT_EMERALD,
            );
            ui.horizontal(|ui| {
                ui.label("Aktifkan (/data/adb/service.d/)");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if material_switch(ui, &mut self.apply_on_boot) {
                        match sync_boot_script(self.apply_on_boot, self.boot_delay_sec, &self.saved_tweaks) {
                            Ok(m) | Err(m) => self.status_toast = m,
                        }
                    }
                });
            });
            ui.add(egui::Slider::new(&mut self.boot_delay_sec, 15..=120).text("Delay aman (dtk)"));
            ui.horizontal_wrapped(|ui| {
                if pill_chip(ui, "Simpan Ulang Script Boot", false, ACCENT_CYAN) {
                    match sync_boot_script(self.apply_on_boot, self.boot_delay_sec, &self.saved_tweaks) {
                        Ok(m) | Err(m) => self.status_toast = m,
                    }
                }
                if pill_chip(ui, "Reset Daftar Tweak", false, ACCENT_RED) {
                    self.saved_tweaks.clear();
                    self.status_toast = "Daftar tweak boot dikosongkan.".into();
                }
            });
        });

        // 2. Export / Import JSON
        m3_card(ui, |ui| {
            section_title(ui, "Profile Export / Import (JSON)", None, ACCENT_CYAN);
            ui.add(egui::TextEdit::singleline(&mut self.json_path).desired_width(f32::INFINITY));
            ui.add_space(6.0_f32);
            ui.columns(2, |cols| {
                if action_button(&mut cols[0], "Export JSON", ACCENT_CYAN) {
                    let data = SavedProfileJson {
                        schema_version: 2,
                        device_model: snap.device.model.clone(),
                        apply_on_boot: self.apply_on_boot,
                        boot_delay_sec: self.boot_delay_sec,
                        tweaks: self.saved_tweaks.clone(),
                    };
                    match export_profile_json(&self.json_path, &data) {
                        Ok(m) | Err(m) => self.status_toast = m,
                    }
                }
                if action_button(&mut cols[1], "Import & Apply", ACCENT_EMERALD) {
                    match import_profile_json(&self.json_path, true) {
                        Ok((loaded, msg)) => {
                            self.apply_on_boot = loaded.apply_on_boot;
                            self.boot_delay_sec = loaded.boot_delay_sec;
                            self.saved_tweaks = loaded.tweaks;
                            self.status_toast = msg;
                        }
                        Err(e) => self.status_toast = e,
                    }
                }
            });
        });

        // 3. Backup & AnyKernel3 Flasher
        m3_card(ui, |ui| {
            section_title(ui, "Kernel Backup & AnyKernel3 Flasher", Some(&snap.device.active_slot), ACCENT_CORAL);
            ui.columns(2, |cols| {
                if action_button(&mut cols[0], "Backup boot.img", ACCENT_CYAN) {
                    self.run_background_task("Backup boot", || backup_partition("boot"));
                }
                if action_button(&mut cols[1], "Backup dtbo.img", ACCENT_PURPLE) {
                    self.run_background_task("Backup dtbo", || backup_partition("dtbo"));
                }
            });
            ui.add_space(8.0_f32);
            ui.add(egui::TextEdit::singleline(&mut self.ak3_zip_path).desired_width(f32::INFINITY));
            ui.add_space(6.0_f32);
            if action_button(ui, "Flash AnyKernel3 ZIP (Hati-hati!)", ACCENT_RED) {
                let p = self.ak3_zip_path.clone();
                self.run_background_task("AnyKernel3 Flash", move || flash_anykernel_zip(&p));
            }
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                if pill_chip(ui, "Reboot System", false, ACCENT_AMBER) {
                    let _ = RootShell::exec_isolated("svc power reboot");
                }
                if pill_chip(ui, "Reboot Recovery", false, ACCENT_CORAL) {
                    let _ = RootShell::exec_isolated("svc power reboot recovery");
                }
                if pill_chip(ui, "Reboot Bootloader", false, ACCENT_RED) {
                    let _ = RootShell::exec_isolated("svc power reboot bootloader");
                }
            });
        });

        // 4. Root Script Executor
        m3_card(ui, |ui| {
            section_title(ui, "Root Script Manager", if is_busy { Some("Running...") } else { None }, ACCENT_PURPLE);
            ui.add(
                egui::TextEdit::multiline(&mut self.custom_script)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .code_editor(),
            );
            ui.add_space(6.0_f32);
            if action_button(ui, "Jalankan Script Root", ACCENT_PURPLE) {
                let sc = self.custom_script.clone();
                self.run_background_task("Script Root", move || RootShell::exec_isolated(&sc));
            }
            if !log_output.is_empty() {
                ui.add_space(6.0_f32);
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(8, 10, 14))
                    .rounding(egui::Rounding::same(10.0_f32))
                    .inner_margin(egui::Margin::same(10.0_f32))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new(&log_output).monospace().size(11.5_f32).color(ACCENT_EMERALD));
                    });
            }
        });

        // 5. Interactive Sysfs / Procfs Explorer (Advanced Tuning)
        m3_card(ui, |ui| {
            section_title(ui, "Sysfs / Procfs Explorer", Some("Advanced"), ACCENT_AMBER);
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.explorer_path).desired_width(ui.available_width() - 68.0_f32));
                if ui.button("Buka").clicked() {
                    self.explorer_entries = RootShell::list_dir(&self.explorer_path);
                }
            });
            if !self.explorer_entries.is_empty() {
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if pill_chip(ui, ".. (Naik)", false, TEXT_MUTED) {
                        if let Some((parent, _)) = self.explorer_path.rsplit_once('/') {
                            self.explorer_path = if parent.is_empty() { "/sys".into() } else { parent.into() };
                            self.explorer_entries = RootShell::list_dir(&self.explorer_path);
                        }
                    }
                    for entry in self.explorer_entries.clone().into_iter().take(24) {
                        if pill_chip(ui, &entry, false, ACCENT_CYAN) {
                            let full = format!("{}/{}", self.explorer_path.trim_end_matches('/'), entry);
                            let children = RootShell::list_dir(&full);
                            if children.len() > 1 || (children.len() == 1 && children[0] != full) {
                                // Direktori
                                let is_dir = RootShell::fast_run(&format!("[ -d \"{}\" ] && echo 1 || echo 0", full))
                                    .map(|s| s.trim() == "1")
                                    .unwrap_or(false);
                                if is_dir {
                                    self.explorer_path = full;
                                    self.explorer_entries = children;
                                } else {
                                    self.explorer_selected_file = full.clone();
                                    self.explorer_value = RootShell::read_node(&full).unwrap_or_default();
                                }
                            } else {
                                self.explorer_selected_file = full.clone();
                                self.explorer_value = RootShell::read_node(&full).unwrap_or_default();
                            }
                        }
                    }
                });
            }
            if !self.explorer_selected_file.is_empty() {
                ui.add_space(6.0_f32);
                ui.label(egui::RichText::new(&self.explorer_selected_file).size(11.5_f32).color(ACCENT_AMBER));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.explorer_value).desired_width(ui.available_width() - 78.0_f32));
                    if ui.button("Tulis").clicked() {
                        let p = self.explorer_selected_file.clone();
                        let v = self.explorer_value.clone();
                        self.apply_tweak(&p, &v, "Custom Node");
                    }
                });
            }
        });
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(app: android_activity::AndroidApp) {
    use winit::platform::android::EventLoopBuilderExtAndroid;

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
