mod kernel;

use eframe::egui;
use kernel::*;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    CpuGpu,
    BatteryIo,
    DisplayNet,
    Tools,
}

struct KernelPulseApp {
    tab: Tab,
    shared_snap: Arc<Mutex<SystemSnapshot>>,
    cpu_history: VecDeque<f32>,
    temp_history: VecDeque<f32>,
    saved_tweaks: HashMap<String, String>,
    apply_on_boot: bool,
    boot_delay_sec: u32,
    json_path: String,
    ak3_zip_path: String,
    custom_script: String,
    status_log: String,
}

impl KernelPulseApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_mobile_amoled_theme(&cc.egui_ctx);

        let shared_snap = Arc::new(Mutex::new(SystemSnapshot::default()));
        let bg_snap = Arc::clone(&shared_snap);
        let ctx_clone = cc.egui_ctx.clone();

        // Thread latar belakang: baca sensor tiap 1.5 detik tanpa membebani UI
        thread::spawn(move || {
            let mut reader = KernelReader::new();
            loop {
                let snap = reader.read_snapshot();
                if let Ok(mut guard) = bg_snap.lock() {
                    *guard = snap;
                }
                ctx_clone.request_repaint();
                thread::sleep(Duration::from_millis(1500));
            }
        });

        Self {
            tab: Tab::Dashboard,
            shared_snap,
            cpu_history: VecDeque::with_capacity(40),
            temp_history: VecDeque::with_capacity(40),
            saved_tweaks: HashMap::new(),
            apply_on_boot: false,
            boot_delay_sec: 40,
            json_path: "/sdcard/Download/kernelpulse_profile.json".into(),
            ak3_zip_path: "/sdcard/Download/kernel.zip".into(),
            custom_script: "uname -a\ngetprop ro.product.model".into(),
            status_log: "Siap. Pilih menu di atas untuk mulai tuning.".into(),
        }
    }

    fn apply_tweak(&mut self, path: &str, val: &str, label: &str) {
        match RootShell::write_node(path, val) {
            Ok(_) => {
                self.saved_tweaks.insert(path.to_string(), val.to_string());
                self.status_log = format!("{} berhasil diubah ke {}", label, val);
            }
            Err(e) => self.status_log = format!("Gagal mengubah {}: {}", label, e),
        }
    }
}

impl eframe::App for KernelPulseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let snap = self.shared_snap.lock().map(|g| g.clone()).unwrap_or_default();

        // Update data grafik live
        if self.cpu_history.len() >= 40 { self.cpu_history.pop_front(); }
        self.cpu_history.push_back(snap.cpu_load_pct);
        if self.temp_history.len() >= 40 { self.temp_history.pop_front(); }
        self.temp_history.push_back(snap.cpu_temp_c);

        // Header + Navigasi Tab (dengan jarak aman untuk status bar Android)
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                ui.heading("KernelPulse Rust");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let badge = if snap.has_root { "ROOT OK" } else { "NO ROOT" };
                    let color = if snap.has_root {
                        egui::Color32::from_rgb(76, 175, 80)
                    } else {
                        egui::Color32::RED
                    };
                    ui.colored_label(color, badge);
                });
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Dashboard, "Dashboard");
                ui.selectable_value(&mut self.tab, Tab::CpuGpu, "CPU/GPU");
                ui.selectable_value(&mut self.tab, Tab::BatteryIo, "Bat/I/O");
                ui.selectable_value(&mut self.tab, Tab::DisplayNet, "Display");
                ui.selectable_value(&mut self.tab, Tab::Tools, "Tools");
            });
            ui.add_space(4.0);
        });

        // Status Bar Bawah
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(&self.status_log).small().color(egui::Color32::LIGHT_BLUE));
            ui.add_space(16.0);
        });

        // Isi Halaman Utama
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                match self.tab {
                    Tab::Dashboard => self.ui_dashboard(ui, &snap),
                    Tab::CpuGpu => self.ui_cpu_gpu(ui, &snap),
                    Tab::BatteryIo => self.ui_battery_io(ui, &snap),
                    Tab::DisplayNet => self.ui_display_net(ui, &snap),
                    Tab::Tools => self.ui_tools(ui),
                }
            });
        });
    }
}

impl KernelPulseApp {
    fn ui_dashboard(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        if !snap.has_root {
            card(ui, |ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(255, 110, 110),
                    "Akses root belum aktif. Izinkan aplikasi ini di Magisk / KernelSU / APatch.",
                );
            });
        }

        card(ui, |ui| {
            ui.strong(format!("CPU Load: {:.0}%  |  Suhu: {:.1} °C", snap.cpu_load_pct, snap.cpu_temp_c));
            ui.add(egui::ProgressBar::new((snap.cpu_load_pct / 100.0).clamp(0.0, 1.0)));
            ui.small(format!("Kernel: {}", snap.kernel_version));
        });

        draw_live_chart(ui, "Grafik CPU Load (%)", &self.cpu_history, 0.0, 100.0, egui::Color32::from_rgb(79, 195, 247));
        draw_live_chart(ui, "Grafik Suhu SoC (°C)", &self.temp_history, 20.0, 85.0, egui::Color32::from_rgb(255, 112, 67));

        card(ui, |ui| {
            ui.strong(format!("RAM: {} / {} MB", snap.mem_io.ram_used_mb, snap.mem_io.ram_total_mb));
            let ram_pct = if snap.mem_io.ram_total_mb > 0 {
                snap.mem_io.ram_used_mb as f32 / snap.mem_io.ram_total_mb as f32
            } else { 0.0 };
            ui.add(egui::ProgressBar::new(ram_pct));
            ui.label(format!(
                "Baterai: {}% ({}) | {:.0} mA | {:.1} °C",
                snap.battery.level, snap.battery.status, snap.battery.current_ma, snap.battery.temp_c
            ));
        });

        card(ui, |ui| {
            ui.strong("Preset Performa Cepat");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Battery").clicked() {
                    self.status_log = apply_profile(PerfProfile::Battery, snap, &mut self.saved_tweaks);
                }
                if ui.button("Balanced").clicked() {
                    self.status_log = apply_profile(PerfProfile::Balanced, snap, &mut self.saved_tweaks);
                }
                if ui.button("Performance").clicked() {
                    self.status_log = apply_profile(PerfProfile::Performance, snap, &mut self.saved_tweaks);
                }
                if ui.button("Gaming").clicked() {
                    self.status_log = apply_profile(PerfProfile::Gaming, snap, &mut self.saved_tweaks);
                }
            });
        });
    }

    fn ui_cpu_gpu(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        for c in &snap.clusters {
            card(ui, |ui| {
                ui.strong(format!("{} — {} MHz", c.name, c.cur_khz / 1000));
                ui.label(format!("Range: {} - {} MHz | Governor: {}", c.min_khz / 1000, c.max_khz / 1000, c.governor));

                ui.label("Pilih Governor:");
                ui.horizontal_wrapped(|ui| {
                    for g in c.available_governors.iter().take(5) {
                        if ui.selectable_label(g == &c.governor, g).clicked() {
                            self.apply_tweak(&format!("{}/scaling_governor", c.path), g, &format!("{} Governor", c.name));
                        }
                    }
                });

                ui.label("Set Max Frequency:");
                ui.horizontal_wrapped(|ui| {
                    for f in c.available_freqs.iter().step_by((c.available_freqs.len() / 5).max(1)) {
                        let label = format!("{} MHz", f / 1000);
                        if ui.selectable_label(*f == c.max_khz, label).clicked() {
                            self.apply_tweak(&format!("{}/scaling_max_freq", c.path), &f.to_string(), &format!("{} Max Freq", c.name));
                        }
                    }
                });
            });
        }

        if snap.gpu.supported {
            card(ui, |ui| {
                ui.strong(format!("GPU ({}) — {} MHz", snap.gpu.governor, snap.gpu.cur_mhz));
                ui.label(format!("Max: {} MHz | Beban GPU: {}%", snap.gpu.max_mhz, snap.gpu.busy_pct));
            });
        }
    }

    fn ui_battery_io(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        card(ui, |ui| {
            ui.strong("Battery Monitor");
            ui.label(format!("Level: {}% | Health: {}", snap.battery.level, snap.battery.health));
            ui.label(format!("Arus: {:.1} mA | Tegangan: {} mV | Suhu: {:.1} °C", snap.battery.current_ma, snap.battery.voltage_mv, snap.battery.temp_c));
            if let Some(ref path) = snap.battery.charge_toggle_path {
                let btn_text = if snap.battery.charging_enabled { "Hentikan Pengisian Daya" } else { "Aktifkan Pengisian Daya" };
                if ui.button(btn_text).clicked() {
                    let next = !snap.battery.charging_enabled;
                    let val = if path.contains("suspend") { if next { "0" } else { "1" } } else { if next { "1" } else { "0" } };
                    self.apply_tweak(path, val, "Kontrol Charging");
                }
            }
        });

        card(ui, |ui| {
            ui.strong("Virtual Memory & I/O Scheduler");
            ui.label(format!("VM Swappiness saat ini: {}", snap.mem_io.swappiness));
            ui.horizontal_wrapped(|ui| {
                for v in [10, 30, 60, 100] {
                    if ui.selectable_label(snap.mem_io.swappiness == v, v.to_string()).clicked() {
                        self.apply_tweak("/proc/sys/vm/swappiness", &v.to_string(), "VM Swappiness");
                    }
                }
            });

            if let Some(ref dev) = snap.mem_io.block_dev {
                ui.add_space(6.0);
                ui.label(format!("I/O Scheduler: {} | Read-Ahead: {} KB", snap.mem_io.active_scheduler, snap.mem_io.read_ahead_kb));
                ui.horizontal_wrapped(|ui| {
                    for s in &snap.mem_io.available_schedulers {
                        if ui.selectable_label(s == &snap.mem_io.active_scheduler, s).clicked() {
                            self.apply_tweak(&format!("{}/queue/scheduler", dev), s, "I/O Scheduler");
                        }
                    }
                });
            }
        });
    }

    fn ui_display_net(&mut self, ui: &mut egui::Ui, snap: &SystemSnapshot) {
        card(ui, |ui| {
            ui.strong("Display & Gestur");
            if snap.misc.kcal_supported {
                ui.label(format!("KCAL Saturation: {}", snap.misc.kcal_sat));
                ui.horizontal_wrapped(|ui| {
                    for (name, val) in [("Natural", 255), ("Vivid", 285), ("Punchy", 310)] {
                        if ui.button(name).clicked() {
                            let _ = RootShell::write_node("/sys/devices/platform/kcal_ctrl.0/kcal_enable", "1");
                            self.apply_tweak("/sys/devices/platform/kcal_ctrl.0/kcal_sat", &val.to_string(), "KCAL Saturation");
                        }
                    }
                });
            } else {
                ui.label("Kernel HP ini tidak menyediakan node KCAL.");
            }

            if let Some(ref p) = snap.misc.dt2w_path {
                let label = if snap.misc.dt2w_enabled { "Matikan Double Tap to Wake" } else { "Aktifkan Double Tap to Wake" };
                if ui.button(label).clicked() {
                    self.apply_tweak(p, if snap.misc.dt2w_enabled { "0" } else { "1" }, "DT2W");
                }
            }
        });

        card(ui, |ui| {
            ui.strong(format!("TCP Congestion: {}", snap.misc.tcp_algo));
            ui.horizontal_wrapped(|ui| {
                for algo in &snap.misc.available_tcp {
                    if ui.selectable_label(algo == &snap.misc.tcp_algo, algo).clicked() {
                        self.apply_tweak("/proc/sys/net/ipv4/tcp_congestion_control", algo, "TCP Congestion");
                    }
                }
            });
        });
    }

    fn ui_tools(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.strong("Apply on Boot (Magisk / KernelSU / APatch)");
            ui.add(egui::Slider::new(&mut self.boot_delay_sec, 15..=120).text("Delay aman (detik)"));
            if ui.checkbox(&mut self.apply_on_boot, "Terapkan tweak otomatis saat HP menyala").changed() {
                match sync_boot_script(self.apply_on_boot, self.boot_delay_sec, &self.saved_tweaks) {
                    Ok(m) | Err(m) => self.status_log = m,
                }
            }
        });

        card(ui, |ui| {
            ui.strong("Export / Import Profil JSON");
            ui.text_edit_singleline(&mut self.json_path);
            ui.horizontal(|ui| {
                if ui.button("Export JSON").clicked() {
                    let data = SavedProfileJson {
                        schema_version: 1,
                        apply_on_boot: self.apply_on_boot,
                        boot_delay_sec: self.boot_delay_sec,
                        tweaks: self.saved_tweaks.clone(),
                    };
                    match export_profile_json(&self.json_path, &data) {
                        Ok(m) | Err(m) => self.status_log = m,
                    }
                }
                if ui.button("Import & Terapkan").clicked() {
                    match import_profile_json(&self.json_path, true) {
                        Ok((loaded, msg)) => {
                            self.apply_on_boot = loaded.apply_on_boot;
                            self.boot_delay_sec = loaded.boot_delay_sec;
                            self.saved_tweaks = loaded.tweaks;
                            self.status_log = msg;
                        }
                        Err(e) => self.status_log = e,
                    }
                }
            });
        });

        card(ui, |ui| {
            ui.strong("Backup & AnyKernel3 ZIP Flasher");
            if ui.button("Backup Partisi Boot (.img + SHA-256)").clicked() {
                match backup_boot_partition() {
                    Ok(m) | Err(m) => self.status_log = m,
                }
            }
            ui.add_space(6.0);
            ui.text_edit_singleline(&mut self.ak3_zip_path);
            if ui.button("Flash AnyKernel3 ZIP (Risiko Tinggi)").clicked() {
                match flash_anykernel_zip(&self.ak3_zip_path) {
                    Ok(out) => self.status_log = format!("Flash selesai:\n{}", out),
                    Err(e) => self.status_log = format!("Flash gagal:\n{}", e),
                }
            }
        });

        card(ui, |ui| {
            ui.strong("Root Script Executor");
            ui.text_edit_multiline(&mut self.custom_script);
            if ui.button("Jalankan Script").clicked() {
                match RootShell::run(&self.custom_script) {
                    Ok(out) => self.status_log = if out.is_empty() { "Selesai (exit 0)".into() } else { out },
                    Err(e) => self.status_log = format!("Error: {}", e),
                }
            }
        });
    }
}

fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(18, 20, 24))
        .rounding(10.0)
        .inner_margin(12.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
    ui.add_space(8.0);
}

fn draw_live_chart(ui: &mut egui::Ui, title: &str, data: &VecDeque<f32>, min_y: f32, max_y: f32, color: egui::Color32) {
    card(ui, |ui| {
        ui.strong(title);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 75.0), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, egui::Color32::from_rgb(10, 12, 15));

        if data.len() < 2 { return; }
        let span = (max_y - min_y).max(1.0);
        let step_x = rect.width() / (data.len() - 1) as f32;
        let points: Vec<egui::Pos2> = data
            .iter()
            .enumerate()
            .map(|(i, &val)| {
                let x = rect.left() + i as f32 * step_x;
                let norm = ((val - min_y) / span).clamp(0.0, 1.0);
                let y = rect.bottom() - norm * rect.height();
                egui::pos2(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(points, egui::Stroke::new(2.5_f32, color)));
    });
}

fn setup_mobile_amoled_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = egui::Color32::BLACK;
    visuals.window_fill = egui::Color32::from_rgb(14, 16, 20);
    ctx.set_visuals(visuals);

    // Perbesar ukuran tombol & teks agar nyaman untuk layar sentuh HP
    let mut style = (*ctx.style()).clone();
    style.spacing.interact_size.y = 38.0;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    for font_id in style.text_styles.values_mut() {
        font_id.size *= 1.25;
    }
    ctx.set_style(style);
}

// Entry point resmi Android (dipanggil langsung oleh sistem Android)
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
