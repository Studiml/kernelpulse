use crate::shell::{is_safe_kernel_path, RootShell};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct CpuCoreInfo {
    pub index: usize,
    pub online: bool,
    pub cur_mhz: u64,
    pub max_mhz: u64,
}

#[derive(Clone, Debug, Default)]
pub struct CpuCluster {
    pub name: String,
    pub friendly_name: String,
    pub path: String,
    pub affected_cpus: String,
    pub cur_khz: u64,
    pub min_khz: u64,
    pub max_khz: u64,
    pub available_freqs: Vec<u64>,
    pub governor: String,
    pub available_governors: Vec<String>,
    pub tunables: Vec<(String, String, String)>, // (name, full_path, value)
}

#[derive(Clone, Debug, Default)]
pub struct GpuState {
    pub supported: bool,
    pub label: String,
    pub devfreq_path: String,
    pub cur_hz: u64,
    pub min_hz: u64,
    pub max_hz: u64,
    pub available_freqs_hz: Vec<u64>,
    pub governor: String,
    pub available_governors: Vec<String>,
    pub busy_pct: u32,
    pub adreno_boost_path: Option<String>,
    pub adreno_boost: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ThermalZone {
    pub name: String,
    pub temp_c: f32,
}

#[derive(Clone, Debug, Default)]
pub struct BatteryState {
    pub level: i32,
    pub status: String,
    pub current_ma: f32,
    pub voltage_mv: i32,
    pub power_watts: f32,
    pub temp_c: f32,
    pub health: String,
    pub technology: String,
    pub cycle_count: Option<i32>,
    pub charge_toggle_path: Option<String>,
    pub charging_enabled: bool,
    pub fast_charge_path: Option<String>,
    pub fast_charge_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryIoState {
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub swap_used_mb: u64,
    pub swap_total_mb: u64,
    pub zram_supported: bool,
    pub zram_algo_active: String,
    pub zram_algos: Vec<String>,
    pub swappiness: i32,
    pub dirty_ratio: i32,
    pub dirty_bg_ratio: i32,
    pub vfs_cache_pressure: i32,
    pub block_dev: Option<String>,
    pub active_scheduler: String,
    pub available_schedulers: Vec<String>,
    pub read_ahead_kb: i32,
    pub iostats_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MiscState {
    pub kcal_supported: bool,
    pub kcal_r: i32,
    pub kcal_g: i32,
    pub kcal_b: i32,
    pub kcal_sat: i32,
    pub kcal_cont: i32,
    pub kcal_val: i32,
    pub dt2w_path: Option<String>,
    pub dt2w_enabled: bool,
    pub hbm_path: Option<String>,
    pub hbm_enabled: bool,
    pub vib_path: Option<String>,
    pub vib_val: i32,
    pub hp_gain_path: Option<String>,
    pub hp_gain: i32,
    pub tcp_algo: String,
    pub available_tcp: Vec<String>,
    pub wakelock_path: Option<String>,
    pub blocked_wakelocks: String,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceStaticInfo {
    pub model: String,
    pub soc: String,
    pub kernel_version: String,
    pub root_provider: String,
    pub active_slot: String,
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub has_root: bool,
    pub device: DeviceStaticInfo,
    pub cpu_load_pct: f32,
    pub cpu_temp_c: f32,
    pub uptime_text: String,
    pub cores: Vec<CpuCoreInfo>,
    pub clusters: Vec<CpuCluster>,
    pub gpu: GpuState,
    pub battery: BatteryState,
    pub thermals: Vec<ThermalZone>,
    pub mem_io: MemoryIoState,
    pub misc: MiscState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PerfProfile {
    Battery,
    Balanced,
    Performance,
    Gaming,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedProfileJson {
    pub schema_version: u32,
    pub device_model: String,
    pub apply_on_boot: bool,
    pub boot_delay_sec: u32,
    pub tweaks: HashMap<String, String>,
}

/// Scanner statis yang hanya dijalankan sekali untuk menemukan semua path unik HP ini
#[derive(Clone, Debug, Default)]
struct DiscoveredPaths {
    scanned: bool,
    device: DeviceStaticInfo,
    cpu_count: usize,
    policy_dirs: Vec<String>,
    gpu_devfreq: Option<(String, String)>, // (label, path)
    gpu_busy_path: Option<String>,
    adreno_boost_path: Option<String>,
    thermal_zones: Vec<(String, String)>, // (type, temp_path)
    charge_toggle_path: Option<String>,
    fast_charge_path: Option<String>,
    block_dev: Option<String>,
    zram_supported: bool,
    kcal_supported: bool,
    dt2w_path: Option<String>,
    hbm_path: Option<String>,
    vib_path: Option<String>,
    hp_gain_path: Option<String>,
    wakelock_path: Option<String>,
}

pub struct KernelReader {
    paths: DiscoveredPaths,
    prev_total: u64,
    prev_idle: u64,
    tick_count: u64,
}

impl KernelReader {
    pub fn new() -> Self {
        Self {
            paths: DiscoveredPaths::default(),
            prev_total: 0,
            prev_idle: 0,
            tick_count: 0,
        }
    }

    fn discover_once(&mut self) {
        if self.paths.scanned {
            return;
        }

        let prop_cmd = r#"
echo "M:$(getprop ro.product.manufacturer) $(getprop ro.product.model)"
echo "S:$(getprop ro.soc.model 2>/dev/null || getprop ro.board.platform)"
echo "L:$(getprop ro.boot.slot_suffix)"
if [ -d /data/adb/ksu ]; then echo "R:KernelSU"
elif [ -d /data/adb/ap ]; then echo "R:APatch"
elif command -v magisk >/dev/null 2>&1; then echo "R:Magisk"
else echo "R:Superuser"
fi
"#;
        let props = RootShell::fast_run(prop_cmd).unwrap_or_default();
        let mut dev = DeviceStaticInfo::default();
        for line in props.lines() {
            if let Some(v) = line.strip_prefix("M:") {
                dev.model = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("S:") {
                dev.soc = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("L:") {
                dev.active_slot = if v.trim().is_empty() {
                    "A-Only".into()
                } else {
                    v.trim().to_uppercase()
                };
            } else if let Some(v) = line.strip_prefix("R:") {
                dev.root_provider = v.trim().to_string();
            }
        }
        dev.kernel_version = RootShell::read_node("/proc/version")
            .unwrap_or_else(|| "-".into())
            .split('(')
            .next()
            .unwrap_or("-")
            .trim()
            .to_string();

        // Hitung jumlah CPU core
        let cpu_entries = RootShell::list_dir("/sys/devices/system/cpu");
        let mut cpu_count = 0usize;
        for i in 0..16 {
            if cpu_entries.iter().any(|e| e == &format!("cpu{}", i)) {
                cpu_count = i + 1;
            } else {
                break;
            }
        }

        // Temukan semua CPU policy
        let mut policies: Vec<String> = RootShell::list_dir("/sys/devices/system/cpu/cpufreq")
            .into_iter()
            .filter(|p| p.starts_with("policy"))
            .collect();
        policies.sort_by_key(|p| p.trim_start_matches("policy").parse::<u32>().unwrap_or(99));

        // Auto-scan GPU (Adreno, Mali, PowerVR, Exynos, Tensor)
        let gpu_devfreq = discover_gpu_devfreq();
        let gpu_busy_candidates = [
            "/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage",
            "/sys/class/misc/mali0/device/utilization",
            "/sys/kernel/gpu/gpu_busy",
        ];
        let gpu_busy_path = gpu_busy_candidates
            .iter()
            .find(|p| RootShell::exists(p))
            .map(|s| (*s).to_string());
        let adreno_boost_path = if RootShell::exists("/sys/class/kgsl/kgsl-3d0/adrenoboost") {
            Some("/sys/class/kgsl/kgsl-3d0/adrenoboost".into())
        } else {
            None
        };

        // Auto-scan Thermal Zones
        let thermal_zones = discover_thermal_zones();

        // Battery, Block, ZRAM, Display, Sound, Wakelock
        let charge_toggle_path = [
            "/sys/class/power_supply/battery/input_suspend",
            "/sys/class/power_supply/battery/charging_enabled",
            "/sys/class/power_supply/battery/battery_charging_enabled",
            "/sys/class/power_supply/battery/batt_slate_mode",
            "/sys/class/power_supply/battery/mmi_charging_enable",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        let fast_charge_path = [
            "/sys/kernel/fast_charge/force_fast_charge",
            "/sys/class/power_supply/battery/allow_hvdcp3",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        let block_dev = [
            "/sys/block/sda",
            "/sys/block/mmcblk0",
            "/sys/block/nvme0n1",
            "/sys/block/dm-0",
        ]
        .iter()
        .find(|d| RootShell::exists(&format!("{}/queue/scheduler", d)))
        .map(|s| (*s).to_string());

        let zram_supported = RootShell::exists("/sys/block/zram0/comp_algorithm");
        let kcal_supported = RootShell::exists("/sys/devices/platform/kcal_ctrl.0/kcal");

        let dt2w_path = [
            "/sys/touchpanel/double_tap",
            "/sys/android_touch/doubletap2wake",
            "/proc/touchpanel/double_tap_enable",
            "/sys/devices/virtual/touch/touch_dev/double_tap",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        let hbm_path = [
            "/sys/class/drm/card0-DSI-1/hbm",
            "/sys/devices/platform/soc/ae00000.qcom,mdss_mdp/drm/card0/card0-DSI-1/hbm",
            "/sys/class/graphics/fb0/hbm",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        let vib_path = [
            "/sys/class/timed_output/vibrator/vtg_level",
            "/sys/class/leds/vibrator/gain",
            "/sys/devices/virtual/timed_output/vibrator/vtg_level",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        let hp_gain_path = [
            "/sys/kernel/sound_control/headphone_gain",
            "/sys/kernel/sound_control_3/gpl_headphone_gain",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        let wakelock_path = [
            "/sys/class/misc/boeffla_wl_blocker/wakelock_blocker",
            "/sys/module/wakelock/parameters/default_wakelocks",
        ]
        .iter()
        .find(|p| RootShell::exists(p))
        .map(|s| (*s).to_string());

        self.paths = DiscoveredPaths {
            scanned: true,
            device: dev,
            cpu_count,
            policy_dirs: policies,
            gpu_devfreq,
            gpu_busy_path,
            adreno_boost_path,
            thermal_zones,
            charge_toggle_path,
            fast_charge_path,
            block_dev,
            zram_supported,
            kcal_supported,
            dt2w_path,
            hbm_path,
            vib_path,
            hp_gain_path,
            wakelock_path,
        };
    }

    pub fn read_snapshot(&mut self) -> SystemSnapshot {
        if !RootShell::has_root() {
            return SystemSnapshot {
                has_root: false,
                ..Default::default()
            };
        }
        self.discover_once();
        self.tick_count += 1;

        // Kumpulkan semua path yang akan dibaca sekaligus dalam 1 batch!
        let mut batch: Vec<String> = vec![
            "/proc/stat".into(),
            "/proc/uptime".into(),
            "/proc/meminfo".into(),
            "/proc/sys/vm/swappiness".into(),
            "/proc/sys/vm/dirty_ratio".into(),
            "/proc/sys/vm/dirty_background_ratio".into(),
            "/proc/sys/vm/vfs_cache_pressure".into(),
            "/proc/sys/net/ipv4/tcp_congestion_control".into(),
            "/proc/sys/net/ipv4/tcp_available_congestion_control".into(),
            "/sys/class/power_supply/battery/capacity".into(),
            "/sys/class/power_supply/battery/status".into(),
            "/sys/class/power_supply/battery/current_now".into(),
            "/sys/class/power_supply/battery/voltage_now".into(),
            "/sys/class/power_supply/battery/temp".into(),
            "/sys/class/power_supply/battery/health".into(),
            "/sys/class/power_supply/battery/technology".into(),
            "/sys/class/power_supply/battery/cycle_count".into(),
        ];

        for i in 0..self.paths.cpu_count {
            batch.push(format!("/sys/devices/system/cpu/cpu{}/online", i));
            batch.push(format!("/sys/devices/system/cpu/cpu{}/cpufreq/scaling_cur_freq", i));
            batch.push(format!("/sys/devices/system/cpu/cpu{}/cpufreq/cpuinfo_max_freq", i));
        }

        for p in &self.paths.policy_dirs {
            let base = format!("/sys/devices/system/cpu/cpufreq/{}", p);
            batch.push(format!("{}/affected_cpus", base));
            batch.push(format!("{}/scaling_cur_freq", base));
            batch.push(format!("{}/scaling_min_freq", base));
            batch.push(format!("{}/scaling_max_freq", base));
            batch.push(format!("{}/scaling_available_frequencies", base));
            batch.push(format!("{}/scaling_governor", base));
            batch.push(format!("{}/scaling_available_governors", base));
        }

        if let Some((_, ref gpath)) = self.paths.gpu_devfreq {
            batch.push(format!("{}/cur_freq", gpath));
            batch.push(format!("{}/min_freq", gpath));
            batch.push(format!("{}/max_freq", gpath));
            batch.push(format!("{}/available_frequencies", gpath));
            batch.push(format!("{}/governor", gpath));
            batch.push(format!("{}/available_governors", gpath));
        }
        if let Some(ref p) = self.paths.gpu_busy_path {
            batch.push(p.clone());
        }
        if let Some(ref p) = self.paths.adreno_boost_path {
            batch.push(p.clone());
        }

        for (_, tpath) in &self.paths.thermal_zones {
            batch.push(tpath.clone());
        }

        if let Some(ref p) = self.paths.charge_toggle_path {
            batch.push(p.clone());
        }
        if let Some(ref p) = self.paths.fast_charge_path {
            batch.push(p.clone());
        }
        if let Some(ref dev) = self.paths.block_dev {
            batch.push(format!("{}/queue/scheduler", dev));
            batch.push(format!("{}/queue/read_ahead_kb", dev));
            batch.push(format!("{}/queue/iostats", dev));
        }
        if self.paths.zram_supported {
            batch.push("/sys/block/zram0/comp_algorithm".into());
        }
        if self.paths.kcal_supported {
            batch.push("/sys/devices/platform/kcal_ctrl.0/kcal".into());
            batch.push("/sys/devices/platform/kcal_ctrl.0/kcal_sat".into());
            batch.push("/sys/devices/platform/kcal_ctrl.0/kcal_cont".into());
            batch.push("/sys/devices/platform/kcal_ctrl.0/kcal_val".into());
        }
        for opt in [
            &self.paths.dt2w_path,
            &self.paths.hbm_path,
            &self.paths.vib_path,
            &self.paths.hp_gain_path,
            &self.paths.wakelock_path,
        ] {
            if let Some(p) = opt {
                batch.push(p.clone());
            }
        }

        let data = RootShell::read_batch(&batch);

        let cpu_load_pct = self.parse_cpu_load(data.get("/proc/stat"));
        let uptime_text = parse_uptime(data.get("/proc/uptime"));
        let cores = self.parse_cores(&data);
        let clusters = self.parse_clusters(&data);
        let gpu = self.parse_gpu(&data);
        let (thermals, cpu_temp_c) = self.parse_thermals(&data);
        let battery = self.parse_battery(&data);
        let mem_io = self.parse_mem_io(&data);
        let misc = self.parse_misc(&data);

        SystemSnapshot {
            has_root: true,
            device: self.paths.device.clone(),
            cpu_load_pct,
            cpu_temp_c,
            uptime_text,
            cores,
            clusters,
            gpu,
            battery,
            thermals,
            mem_io,
            misc,
        }
    }

    fn parse_cpu_load(&mut self, raw: Option<&String>) -> f32 {
        let content = match raw {
            Some(c) => c,
            None => return 0.0_f32,
        };
        let line = match content.lines().find(|l| l.starts_with("cpu ")) {
            Some(l) => l,
            None => return 0.0_f32,
        };
        let nums: Vec<u64> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|v| v.parse().ok())
            .collect();
        if nums.len() < 4 {
            return 0.0_f32;
        }
        let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
        let total: u64 = nums.iter().sum();
        let diff_t = total.saturating_sub(self.prev_total);
        let diff_i = idle.saturating_sub(self.prev_idle);
        self.prev_total = total;
        self.prev_idle = idle;
        if diff_t == 0 {
            0.0_f32
        } else {
            (((diff_t - diff_i) as f32 / diff_t as f32) * 100.0_f32).clamp(0.0_f32, 100.0_f32)
        }
    }

    fn parse_cores(&self, data: &HashMap<String, String>) -> Vec<CpuCoreInfo> {
        let mut cores = Vec::new();
        for i in 0..self.paths.cpu_count {
            let online = if i == 0 {
                true
            } else {
                data.get(&format!("/sys/devices/system/cpu/cpu{}/online", i))
                    .map(|v| v.trim() != "0")
                    .unwrap_or(true)
            };
            let cur_khz = data
                .get(&format!("/sys/devices/system/cpu/cpu{}/cpufreq/scaling_cur_freq", i))
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let max_khz = data
                .get(&format!("/sys/devices/system/cpu/cpu{}/cpufreq/cpuinfo_max_freq", i))
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(cur_khz.max(1));
            cores.push(CpuCoreInfo {
                index: i,
                online,
                cur_mhz: cur_khz / 1000,
                max_mhz: max_khz / 1000,
            });
        }
        cores
    }

    fn parse_clusters(&self, data: &HashMap<String, String>) -> Vec<CpuCluster> {
        let total_policies = self.paths.policy_dirs.len();
        self.paths
            .policy_dirs
            .iter()
            .enumerate()
            .filter_map(|(idx, p)| {
                let base = format!("/sys/devices/system/cpu/cpufreq/{}", p);
                let cur = data.get(&format!("{}/scaling_cur_freq", base))?.parse().ok()?;
                let min = data
                    .get(&format!("{}/scaling_min_freq", base))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(cur);
                let max = data
                    .get(&format!("{}/scaling_max_freq", base))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(cur);
                let mut freqs: Vec<u64> = data
                    .get(&format!("{}/scaling_available_frequencies", base))
                    .map(|s| s.split_whitespace().filter_map(|v| v.parse().ok()).collect())
                    .unwrap_or_default();
                freqs.sort();
                freqs.dedup();
                if freqs.is_empty() {
                    freqs = vec![min, max];
                }
                let gov = data
                    .get(&format!("{}/scaling_governor", base))
                    .cloned()
                    .unwrap_or_else(|| "-".into());
                let govs: Vec<String> = data
                    .get(&format!("{}/scaling_available_governors", base))
                    .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
                    .unwrap_or_default();
                let affected = data
                    .get(&format!("{}/affected_cpus", base))
                    .cloned()
                    .unwrap_or_else(|| p.clone());

                let friendly = match (idx, total_policies) {
                    (0, 1) => "ALL CORES".into(),
                    (0, _) => "LITTLE Cluster".into(),
                    (1, 2) => "BIG Cluster".into(),
                    (1, _) => "BIG Cluster".into(),
                    _ => "PRIME Cluster".into(),
                };

                // Baca governor tunables (tiap 3 tick atau tick pertama agar tetap ringan)
                let tunables = if self.tick_count == 1 || self.tick_count % 4 == 0 {
                    read_governor_tunables(&base, &gov)
                } else {
                    Vec::new()
                };

                Some(CpuCluster {
                    name: p.to_uppercase(),
                    friendly_name: friendly,
                    path: base,
                    affected_cpus: affected,
                    cur_khz: cur,
                    min_khz: min,
                    max_khz: max,
                    available_freqs: freqs,
                    governor: gov,
                    available_governors: govs,
                    tunables,
                })
            })
            .collect()
    }

    fn parse_gpu(&self, data: &HashMap<String, String>) -> GpuState {
        let (label, path) = match &self.paths.gpu_devfreq {
            Some(v) => v.clone(),
            None => return GpuState::default(),
        };
        let cur = data
            .get(&format!("{}/cur_freq", path))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let min = data
            .get(&format!("{}/min_freq", path))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(cur);
        let max = data
            .get(&format!("{}/max_freq", path))
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(cur);
        let mut freqs: Vec<u64> = data
            .get(&format!("{}/available_frequencies", path))
            .map(|s| s.split_whitespace().filter_map(|v| v.parse().ok()).collect())
            .unwrap_or_default();
        freqs.sort();
        freqs.dedup();
        let gov = data
            .get(&format!("{}/governor", path))
            .cloned()
            .unwrap_or_else(|| "-".into());
        let govs: Vec<String> = data
            .get(&format!("{}/available_governors", path))
            .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
            .unwrap_or_default();
        let busy = self
            .paths
            .gpu_busy_path
            .as_ref()
            .and_then(|p| data.get(p))
            .and_then(|s| s.replace('%', "").trim().parse::<u32>().ok())
            .unwrap_or_else(|| {
                if max > 0 {
                    ((cur as f32 / max as f32) * 100.0_f32) as u32
                } else {
                    0
                }
            });
        let boost = self
            .paths
            .adreno_boost_path
            .as_ref()
            .and_then(|p| data.get(p))
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);

        GpuState {
            supported: true,
            label,
            devfreq_path: path,
            cur_hz: cur,
            min_hz: min,
            max_hz: max,
            available_freqs_hz: freqs,
            governor: gov,
            available_governors: govs,
            busy_pct: busy.min(100),
            adreno_boost_path: self.paths.adreno_boost_path.clone(),
            adreno_boost: boost,
        }
    }

    fn parse_thermals(&self, data: &HashMap<String, String>) -> (Vec<ThermalZone>, f32) {
        let mut zones = Vec::new();
        let mut cpu_max = 0.0_f32;
        for (name, path) in &self.paths.thermal_zones {
            if let Some(raw) = data.get(path).and_then(|s| s.parse::<f32>().ok()) {
                let c = if raw > 1000.0_f32 { raw / 1000.0_f32 } else { raw };
                if (5.0_f32..=125.0_f32).contains(&c) {
                    let low = name.to_lowercase();
                    if (low.contains("cpu") || low.contains("soc") || low.contains("tsens") || low.contains("ap"))
                        && c > cpu_max
                    {
                        cpu_max = c;
                    }
                    zones.push(ThermalZone {
                        name: name.clone(),
                        temp_c: c,
                    });
                }
            }
        }
        if cpu_max == 0.0_f32 {
            cpu_max = zones.iter().map(|z| z.temp_c).fold(0.0_f32, f32::max);
        }
        (zones, cpu_max)
    }

    fn parse_battery(&self, data: &HashMap<String, String>) -> BatteryState {
        let dir = "/sys/class/power_supply/battery";
        let level = data.get(&format!("{}/capacity", dir)).and_then(|s| s.parse().ok()).unwrap_or(0);
        let status = data.get(&format!("{}/status", dir)).cloned().unwrap_or_else(|| "-".into());
        let raw_cur = data.get(&format!("{}/current_now", dir)).and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0_f32);
        let current_ma = if raw_cur.abs() > 10_000.0_f32 { raw_cur / 1000.0_f32 } else { raw_cur };
        let raw_v = data.get(&format!("{}/voltage_now", dir)).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        let voltage_mv = if raw_v > 10_000 { (raw_v / 1000) as i32 } else { raw_v as i32 };
        let power_watts = (voltage_mv as f32 / 1000.0_f32) * (current_ma.abs() / 1000.0_f32);
        let raw_t = data.get(&format!("{}/temp", dir)).and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0_f32);
        let temp_c = if raw_t > 100.0_f32 { raw_t / 10.0_f32 } else { raw_t };
        let health = data.get(&format!("{}/health", dir)).cloned().unwrap_or_else(|| "-".into());
        let technology = data.get(&format!("{}/technology", dir)).cloned().unwrap_or_else(|| "Li-ion".into());
        let cycle_count = data.get(&format!("{}/cycle_count", dir)).and_then(|s| s.parse().ok());

        let charging_enabled = if let Some(ref p) = self.paths.charge_toggle_path {
            let v = data.get(p).and_then(|s| s.parse::<i32>().ok()).unwrap_or(1);
            if p.contains("suspend") || p.contains("slate") { v == 0 } else { v == 1 }
        } else {
            true
        };

        let fast_charge_enabled = self
            .paths
            .fast_charge_path
            .as_ref()
            .and_then(|p| data.get(p))
            .map(|v| v == "1")
            .unwrap_or(false);

        BatteryState {
            level,
            status,
            current_ma,
            voltage_mv,
            power_watts,
            temp_c,
            health,
            technology,
            cycle_count,
            charge_toggle_path: self.paths.charge_toggle_path.clone(),
            charging_enabled,
            fast_charge_path: self.paths.fast_charge_path.clone(),
            fast_charge_enabled,
        }
    }

    fn parse_mem_io(&self, data: &HashMap<String, String>) -> MemoryIoState {
        let (mut ram_t, mut ram_a, mut swap_t, mut swap_f) = (0u64, 0u64, 0u64, 0u64);
        if let Some(info) = data.get("/proc/meminfo") {
            for line in info.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 2 {
                    let kb: u64 = parts[1].parse().unwrap_or(0);
                    match parts[0] {
                        "MemTotal:" => ram_t = kb / 1024,
                        "MemAvailable:" => ram_a = kb / 1024,
                        "SwapTotal:" => swap_t = kb / 1024,
                        "SwapFree:" => swap_f = kb / 1024,
                        _ => {}
                    }
                }
            }
        }

        let (zram_active, zram_algos) = parse_bracket_list(data.get("/sys/block/zram0/comp_algorithm"));

        let mut active_sched = "-".to_string();
        let mut avail_scheds = Vec::new();
        let mut read_ahead = 128;
        let mut iostats = true;

        if let Some(ref dev) = self.paths.block_dev {
            let (a, list) = parse_bracket_list(data.get(&format!("{}/queue/scheduler", dev)));
            active_sched = a;
            avail_scheds = list;
            read_ahead = data
                .get(&format!("{}/queue/read_ahead_kb", dev))
                .and_then(|s| s.parse().ok())
                .unwrap_or(128);
            iostats = data
                .get(&format!("{}/queue/iostats", dev))
                .map(|s| s == "1")
                .unwrap_or(true);
        }

        MemoryIoState {
            ram_used_mb: ram_t.saturating_sub(ram_a),
            ram_total_mb: ram_t,
            swap_used_mb: swap_t.saturating_sub(swap_f),
            swap_total_mb: swap_t,
            zram_supported: self.paths.zram_supported,
            zram_algo_active: zram_active,
            zram_algos,
            swappiness: data.get("/proc/sys/vm/swappiness").and_then(|s| s.parse().ok()).unwrap_or(60),
            dirty_ratio: data.get("/proc/sys/vm/dirty_ratio").and_then(|s| s.parse().ok()).unwrap_or(20),
            dirty_bg_ratio: data.get("/proc/sys/vm/dirty_background_ratio").and_then(|s| s.parse().ok()).unwrap_or(10),
            vfs_cache_pressure: data.get("/proc/sys/vm/vfs_cache_pressure").and_then(|s| s.parse().ok()).unwrap_or(100),
            block_dev: self.paths.block_dev.clone(),
            active_scheduler: active_sched,
            available_schedulers: avail_scheds,
            read_ahead_kb: read_ahead,
            iostats_enabled: iostats,
        }
    }

    fn parse_misc(&self, data: &HashMap<String, String>) -> MiscState {
        let mut kcal = (256, 256, 256);
        if self.paths.kcal_supported {
            if let Some(rgb) = data.get("/sys/devices/platform/kcal_ctrl.0/kcal") {
                let nums: Vec<i32> = rgb.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                if nums.len() >= 3 {
                    kcal = (nums[0], nums[1], nums[2]);
                }
            }
        }
        let tcp_algo = data
            .get("/proc/sys/net/ipv4/tcp_congestion_control")
            .cloned()
            .unwrap_or_else(|| "-".into());
        let available_tcp: Vec<String> = data
            .get("/proc/sys/net/ipv4/tcp_available_congestion_control")
            .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
            .unwrap_or_default();

        MiscState {
            kcal_supported: self.paths.kcal_supported,
            kcal_r: kcal.0,
            kcal_g: kcal.1,
            kcal_b: kcal.2,
            kcal_sat: data.get("/sys/devices/platform/kcal_ctrl.0/kcal_sat").and_then(|s| s.parse().ok()).unwrap_or(255),
            kcal_cont: data.get("/sys/devices/platform/kcal_ctrl.0/kcal_cont").and_then(|s| s.parse().ok()).unwrap_or(255),
            kcal_val: data.get("/sys/devices/platform/kcal_ctrl.0/kcal_val").and_then(|s| s.parse().ok()).unwrap_or(255),
            dt2w_path: self.paths.dt2w_path.clone(),
            dt2w_enabled: self.paths.dt2w_path.as_ref().and_then(|p| data.get(p)).map(|v| v == "1").unwrap_or(false),
            hbm_path: self.paths.hbm_path.clone(),
            hbm_enabled: self.paths.hbm_path.as_ref().and_then(|p| data.get(p)).map(|v| v != "0").unwrap_or(false),
            vib_path: self.paths.vib_path.clone(),
            vib_val: self.paths.vib_path.as_ref().and_then(|p| data.get(p)).and_then(|s| s.parse().ok()).unwrap_or(0),
            hp_gain_path: self.paths.hp_gain_path.clone(),
            hp_gain: self
                .paths
                .hp_gain_path
                .as_ref()
                .and_then(|p| data.get(p))
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            tcp_algo,
            available_tcp,
            wakelock_path: self.paths.wakelock_path.clone(),
            blocked_wakelocks: self.paths.wakelock_path.as_ref().and_then(|p| data.get(p)).cloned().unwrap_or_default(),
        }
    }
}

fn discover_gpu_devfreq() -> Option<(String, String)> {
    let direct = [
        ("Qualcomm Adreno", "/sys/class/kgsl/kgsl-3d0/devfreq"),
        ("ARM Mali", "/sys/class/misc/mali0/device/devfreq"),
    ];
    for (label, path) in direct {
        if RootShell::exists(&format!("{}/available_frequencies", path))
            || RootShell::exists(&format!("{}/cur_freq", path))
        {
            return Some((label.into(), path.into()));
        }
    }
    // Auto-scan /sys/class/devfreq/* untuk MediaTek, Exynos, Tensor, Mali modern
    for entry in RootShell::list_dir("/sys/class/devfreq") {
        let low = entry.to_lowercase();
        if low.contains("gpu") || low.contains("mali") || low.contains("kgsl") || low.contains("pvr") {
            let full = format!("/sys/class/devfreq/{}", entry);
            if RootShell::exists(&format!("{}/cur_freq", full)) {
                return Some((format!("GPU ({})", entry), full));
            }
        }
    }
    None
}

fn discover_thermal_zones() -> Vec<(String, String)> {
    let cmd = r#"
for z in /sys/class/thermal/thermal_zone*; do
  [ -r "$z/type" ] && [ -r "$z/temp" ] && echo "$(cat "$z/type")|$z/temp"
done | head -n 20
"#;
    RootShell::fast_run(cmd)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (t, p) = line.split_once('|')?;
            Some((t.trim().to_string(), p.trim().to_string()))
        })
        .collect()
}

fn read_governor_tunables(policy_path: &str, gov: &str) -> Vec<(String, String, String)> {
    let dir = format!("{}/{}", policy_path, gov);
    if !RootShell::exists(&dir) {
        return Vec::new();
    }
    let files = RootShell::list_dir(&dir);
    let paths: Vec<String> = files.iter().take(8).map(|f| format!("{}/{}", dir, f)).collect();
    let vals = RootShell::read_batch(&paths);
    files
        .into_iter()
        .take(8)
        .filter_map(|f| {
            let full = format!("{}/{}", dir, f);
            let v = vals.get(&full)?.clone();
            Some((f, full, v))
        })
        .collect()
}

fn parse_bracket_list(raw: Option<&String>) -> (String, Vec<String>) {
    let mut active = "-".to_string();
    let mut list = Vec::new();
    if let Some(text) = raw {
        for tok in text.split_whitespace() {
            if tok.starts_with('[') && tok.ends_with(']') {
                let clean = tok.trim_matches(|c| c == '[' || c == ']').to_string();
                active = clean.clone();
                list.push(clean);
            } else {
                list.push(tok.to_string());
            }
        }
    }
    (active, list)
}

fn parse_uptime(raw: Option<&String>) -> String {
    let secs = raw
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    format!("{}j {}m", h, m)
}

// ==========================================
// AKSI TUNING, PROFIL, ZRAM, FLASHER & JSON
// ==========================================
pub fn apply_profile(
    profile: PerfProfile,
    snap: &SystemSnapshot,
    saved: &mut HashMap<String, String>,
) -> String {
    let mut ok = 0usize;
    for c in &snap.clusters {
        if c.available_freqs.is_empty() {
            continue;
        }
        let max_idx = match profile {
            PerfProfile::Battery => (c.available_freqs.len() as f32 * 0.55_f32) as usize,
            PerfProfile::Balanced => (c.available_freqs.len() as f32 * 0.85_f32) as usize,
            PerfProfile::Performance | PerfProfile::Gaming => c.available_freqs.len() - 1,
        }
        .min(c.available_freqs.len() - 1);

        let f_path = format!("{}/scaling_max_freq", c.path);
        let f_val = c.available_freqs[max_idx].to_string();
        if RootShell::write_node(&f_path, &f_val).is_ok() {
            saved.insert(f_path, f_val);
            ok += 1;
        }

        let preferred: &[&str] = match profile {
            PerfProfile::Battery => &["powersave", "schedutil", "conservative"],
            PerfProfile::Balanced => &["schedutil", "walt", "interactive"],
            PerfProfile::Performance | PerfProfile::Gaming => &["performance", "schedutil", "walt"],
        };
        if let Some(gov) = preferred
            .iter()
            .find(|g| c.available_governors.iter().any(|a| a == **g))
        {
            let g_path = format!("{}/scaling_governor", c.path);
            if RootShell::write_node(&g_path, gov).is_ok() {
                saved.insert(g_path, (*gov).to_string());
            }
        }
    }

    if snap.gpu.supported && !snap.gpu.available_freqs_hz.is_empty() {
        let g_idx = match profile {
            PerfProfile::Battery => 0,
            PerfProfile::Balanced => snap.gpu.available_freqs_hz.len() / 2,
            PerfProfile::Performance | PerfProfile::Gaming => snap.gpu.available_freqs_hz.len() - 1,
        };
        let gp = format!("{}/max_freq", snap.gpu.devfreq_path);
        let gv = snap.gpu.available_freqs_hz[g_idx].to_string();
        if RootShell::write_node(&gp, &gv).is_ok() {
            saved.insert(gp, gv);
        }
    }
    format!("Profil diterapkan ke {} cluster CPU & GPU.", ok)
}

pub fn drop_ram_caches() -> Result<String, String> {
    RootShell::fast_run("sync && echo 3 > /proc/sys/vm/drop_caches")?;
    Ok("Cache RAM berhasil dibersihkan (drop_caches=3).".into())
}

pub fn configure_zram(size_mb: u64, algo: &str) -> Result<String, String> {
    let bytes = size_mb.clamp(256, 8192) * 1024 * 1024;
    let safe_algo: String = algo
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let cmd = format!(
        "swapoff /dev/block/zram0 2>/dev/null || true; \
         echo 1 > /sys/block/zram0/reset; \
         echo \"{a}\" > /sys/block/zram0/comp_algorithm; \
         echo \"{b}\" > /sys/block/zram0/disksize; \
         mkswap /dev/block/zram0 >/dev/null && swapon /dev/block/zram0",
        a = safe_algo,
        b = bytes
    );
    RootShell::exec_isolated(&cmd)?;
    Ok(format!("ZRAM berhasil diatur ke {} MB ({}).", size_mb, safe_algo))
}

pub fn sync_boot_script(
    enabled: bool,
    delay_sec: u32,
    tweaks: &HashMap<String, String>,
) -> Result<String, String> {
    let script_path = "/data/adb/service.d/kernelpulse_boot.sh";
    if !enabled {
        let _ = RootShell::fast_run(&format!("rm -f \"{}\"", script_path));
        return Ok("Apply on Boot dimatikan & script boot dihapus.".into());
    }
    let mut body = format!(
        "#!/system/bin/sh\n# KernelPulse Rust v2 Auto-Boot\nsleep {}\n",
        delay_sec.clamp(15, 120)
    );
    for (p, v) in tweaks {
        if is_safe_kernel_path(p) {
            let sv = v.replace('\'', "'\\''");
            body.push_str(&format!(
                "[ -e \"{p}\" ] && chmod 644 \"{p}\" 2>/dev/null && printf '%s' '{v}' > \"{p}\"\n",
                p = p,
                v = sv
            ));
        }
    }
    let cmd = format!(
        "mkdir -p /data/adb/service.d && cat << 'EOF_KP' > \"{p}\"\n{b}EOF_KP\nchmod 755 \"{p}\"",
        p = script_path,
        b = body
    );
    RootShell::fast_run(&cmd)?;
    Ok(format!("Apply on Boot aktif ({} tweak, delay {} dtk).", tweaks.len(), delay_sec))
}

pub fn export_profile_json(path: &str, profile: &SavedProfileJson) -> Result<String, String> {
    let json = serde_json::to_string_pretty(profile).map_err(|e| e.to_string())?;
    let cmd = format!("cat << 'EOF_JSON' > \"{}\"\n{}\nEOF_JSON", path, json);
    RootShell::fast_run(&cmd)?;
    Ok(format!("Profil diekspor ke {}", path))
}

pub fn import_profile_json(path: &str, apply_now: bool) -> Result<(SavedProfileJson, String), String> {
    let raw = RootShell::fast_run(&format!("cat \"{}\"", path))?;
    let parsed: SavedProfileJson =
        serde_json::from_str(&raw).map_err(|e| format!("JSON tidak valid: {}", e))?;
    let mut applied = 0;
    if apply_now {
        for (k, v) in &parsed.tweaks {
            if RootShell::write_node(k, v).is_ok() {
                applied += 1;
            }
        }
    }
    Ok((
        parsed.clone(),
        format!("Import sukses: {} tweak ({} diterapkan).", parsed.tweaks.len(), applied),
    ))
}

pub fn backup_partition(part_name: &str) -> Result<String, String> {
    let slot = RootShell::fast_run("getprop ro.boot.slot_suffix").unwrap_or_default();
    let candidates = [
        format!("/dev/block/by-name/{}{}", part_name, slot.trim()),
        format!("/dev/block/by-name/{}", part_name),
        format!("/dev/block/bootdevice/by-name/{}{}", part_name, slot.trim()),
    ];
    let src = candidates
        .iter()
        .find(|p| RootShell::exists(p))
        .ok_or_else(|| format!("Partisi {} tidak ditemukan.", part_name))?;
    let dest = format!("/sdcard/Download/kp_backup_{}.img", part_name);
    RootShell::exec_isolated(&format!("dd if=\"{}\" of=\"{}\" bs=4096", src, dest))?;
    let sha = RootShell::exec_isolated(&format!("sha256sum \"{}\"", dest)).unwrap_or_default();
    Ok(format!("Backup {} selesai: {}\n{}", part_name, dest, sha))
}

pub fn flash_anykernel_zip(zip_path: &str) -> Result<String, String> {
    let safe = zip_path.replace('"', "\\\"");
    let script = format!(
        r#"
set -e
[ -f "{p}" ] || {{ echo "File ZIP tidak ditemukan: {p}"; exit 1; }}
rm -rf /data/local/tmp/kp_ak3 && mkdir -p /data/local/tmp/kp_ak3
unzip -o "{p}" "META-INF/com/google/android/update-binary" -d /data/local/tmp/kp_ak3 >/dev/null
export BOOTMODE=true
export OUTFD=1
chmod 755 /data/local/tmp/kp_ak3/META-INF/com/google/android/update-binary
sh /data/local/tmp/kp_ak3/META-INF/com/google/android/update-binary 3 1 "{p}"
rm -rf /data/local/tmp/kp_ak3
"#,
        p = safe
    );
    RootShell::exec_isolated(&script)
}
