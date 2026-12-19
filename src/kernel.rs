use crate::shell::{shell_escape, RootShell};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const BOOT_SCRIPT_PATH: &str = "/data/adb/service.d/99kernelpulse.sh";

#[derive(Clone, Debug, Default)]
pub struct SystemInfo {
    pub device_model: String,
    pub android_ver: String,
    pub kernel_ver: String,
    pub kernel_short: String,
    pub soc: String,
    pub uptime: String,
    pub selinux: String,
    pub is_rooted: bool,
    pub root_provider: String,
}

#[derive(Clone, Debug, Default)]
pub struct CpuCluster {
    pub id: usize,
    pub label: String,
    pub policy_path: String,
    pub cpus: Vec<usize>,
    pub cur_freq: u64,
    pub min_freq: u64,
    pub max_freq: u64,
    pub avail_freqs: Vec<u64>,
    pub governor: String,
    pub avail_governors: Vec<String>,
    pub tunables: Vec<(String, String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct CoreInfo {
    pub id: usize,
    pub online: bool,
    pub cur_freq: u64,
}

#[derive(Clone, Debug, Default)]
pub struct GpuInfo {
    pub present: bool,
    pub vendor: String,
    pub cur_freq: u64,
    pub min_freq: u64,
    pub max_freq: u64,
    pub avail_freqs: Vec<u64>,
    pub governor: String,
    pub avail_governors: Vec<String>,
    pub busy_pct: Option<f32>,
    pub cur_path: String,
    pub min_path: String,
    pub max_path: String,
    pub gov_path: String,
    pub busy_path: String,
    pub freq_is_hz: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BatteryInfo {
    pub level: i32,
    pub status: String,
    pub temp_c: f32,
    pub voltage_mv: f32,
    pub current_ma: f32,
    pub health: String,
    pub fast_charge_path: Option<String>,
    pub fast_charge_on: bool,
    pub charge_ctrl_path: Option<String>,
    pub charging_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ThermalZone {
    pub name: String,
    pub temp_c: f32,
}

#[derive(Clone, Debug, Default)]
pub struct RamInfo {
    pub total_mb: u64,
    pub used_mb: u64,
    pub available_mb: u64,
    pub cached_mb: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ZramInfo {
    pub present: bool,
    pub is_active: bool,
    pub disksize_mb: u64,
    pub orig_data_mb: f32,
    pub compr_data_mb: f32,
    pub mem_used_mb: f32,
    pub swap_used_mb: f32,
    pub comp_ratio: f32,
    pub algorithm: String,
    pub avail_algorithms: Vec<String>,
    pub swappiness: String,
    pub vfs_cache_pressure: String,
    pub dirty_ratio: String,
    pub dirty_bg_ratio: String,
}

#[derive(Clone, Debug, Default)]
pub struct BlockDevice {
    pub name: String,
    pub scheduler: String,
    pub avail_schedulers: Vec<String>,
    pub read_ahead_kb: String,
    pub sched_path: String,
    pub ra_path: String,
}

#[derive(Clone, Debug, Default)]
pub struct KcalInfo {
    pub present: bool,
    pub base_path: String,
    pub r: u32,
    pub g: u32,
    pub b: u32,
    pub sat: u32,
    pub val: u32,
    pub cont: u32,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WakelockItem {
    pub name: String,
    pub path: String,
    pub blocked: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceSnapshot {
    pub system: SystemInfo,
    pub clusters: Vec<CpuCluster>,
    pub cores: Vec<CoreInfo>,
    pub core_ids: Vec<usize>,
    pub cpu_load_pct: f32,
    pub prev_cpu_total: u64,
    pub prev_cpu_idle: u64,
    pub gpu: GpuInfo,
    pub battery: BatteryInfo,
    pub thermals: Vec<ThermalZone>,
    pub thermal_paths: Vec<(String, String)>,
    pub ram: RamInfo,
    pub zram: ZramInfo,
    pub blocks: Vec<BlockDevice>,
    pub kcal: KcalInfo,
    pub wakelocks: Vec<WakelockItem>,
    pub boot_script_active: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KernelProfile {
    pub name: String,
    pub version: u32,
    pub tweaks: BTreeMap<String, String>,
    pub zram_size_mb: Option<u64>,
    pub zram_algo: Option<String>,
}

pub fn format_freq_khz(khz: u64) -> String {
    if khz == 0 {
        return "--".to_string();
    }
    if khz >= 1_000_000 {
        format!("{:.2} GHz", khz as f64 / 1_000_000.0)
    } else {
        format!("{} MHz", khz / 1000)
    }
}

pub fn format_gpu_freq(raw: u64, is_hz: bool) -> String {
    if raw == 0 {
        return "--".to_string();
    }
    if is_hz || raw > 10_000_000 {
        format!("{} MHz", raw / 1_000_000)
    } else if raw > 10_000 {
        format!("{} MHz", raw / 1000)
    } else {
        format!("{} MHz", raw)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{} B", bytes)
    }
}

fn parse_bracketed_list(raw: &str) -> (String, Vec<String>) {
    let mut active = String::new();
    let mut list = Vec::new();
    for tok in raw.split_whitespace() {
        if tok.starts_with('[') && tok.ends_with(']') && tok.len() >= 2 {
            let clean = tok[1..tok.len() - 1].to_string();
            active = clean.clone();
            list.push(clean);
        } else if !tok.is_empty() {
            list.push(tok.to_string());
        }
    }
    if active.is_empty() {
        if let Some(first) = list.first() {
            active = first.clone();
        }
    }
    (active, list)
}

/// Fast single-roundtrip initial hardware & sysfs discovery (zero-fork builtin `read -r` wherever possible).
pub fn scan_initial(shell: &mut RootShell) -> DeviceSnapshot {
    let mut snap = DeviceSnapshot::default();
    snap.system.is_rooted = shell.is_rooted;
    snap.system.root_provider = shell.provider.clone();

    let mut cmd = String::from(
        "_rf() { _v=\"\"; [ -f \"$1\" ] && IFS= read -r _v < \"$1\" 2>/dev/null; }\n\
         echo \"MODEL=$(getprop ro.product.model 2>/dev/null)\"\n\
         echo \"AND=$(getprop ro.build.version.release 2>/dev/null)\"\n\
         _soc=$(getprop ro.board.platform 2>/dev/null)\n\
         [ -z \"$_soc\" ] && _soc=$(getprop ro.hardware 2>/dev/null)\n\
         echo \"SOC=$_soc\"\n\
         echo \"KVER=$(uname -r 2>/dev/null)\"\n\
         _rf /proc/version; echo \"KFULL=$_v\"\n\
         echo \"SEL=$(getenforce 2>/dev/null || echo Unknown)\"\n\
         [ -f /data/adb/service.d/99kernelpulse.sh ] && echo 'BOOT=1' || echo 'BOOT=0'\n\
         for p in /sys/devices/system/cpu/cpufreq/policy*; do\n\
           [ -d \"$p\" ] || continue\n\
           _rf \"$p/related_cpus\"; _cpus=$_v\n\
           [ -z \"$_cpus\" ] && { _rf \"$p/affected_cpus\"; _cpus=$_v; }\n\
           _rf \"$p/scaling_available_frequencies\"; _fr=$_v\n\
           _rf \"$p/scaling_available_governors\"; _gv=$_v\n\
           echo \"POL|$p|$_cpus|$_fr|$_gv\"\n\
         done\n\
         for c in /sys/devices/system/cpu/cpu[0-9]*; do\n\
           id=${c##*/cpu}\n\
           case \"$id\" in ''|*[!0-9]*) continue;; esac\n\
           echo \"CID=$id\"\n\
         done\n\
         if [ -d /sys/class/kgsl/kgsl-3d0 ]; then\n\
           echo 'GPU_FOUND=adreno'\n\
           _rf /sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies; _gf=$_v\n\
           [ -z \"$_gf\" ] && { _rf /sys/class/kgsl/kgsl-3d0/gpu_available_frequencies; _gf=$_v; }\n\
           _rf /sys/class/kgsl/kgsl-3d0/devfreq/available_governors; _gg=$_v\n\
           echo \"GPU_FREQS=$_gf\"\n\
           echo \"GPU_GOVS=$_gg\"\n\
         else\n\
           for d in /sys/class/devfreq/*gpu* /sys/class/devfreq/*mali* /sys/class/devfreq/*kgsl*; do\n\
             [ -d \"$d\" ] || continue\n\
             echo \"GPU_FOUND=devfreq:$d\"\n\
             _rf \"$d/available_frequencies\"; echo \"GPU_FREQS=$_v\"\n\
             _rf \"$d/available_governors\"; echo \"GPU_GOVS=$_v\"\n\
             break\n\
           done\n\
         fi\n\
         for p in /sys/kernel/fast_charge/force_fast_charge /sys/class/power_supply/battery/fast_charge; do\n\
           [ -f \"$p\" ] && echo \"FC=$p\" && break\n\
         done\n\
         for p in /sys/class/power_supply/battery/charging_enabled /sys/class/power_supply/battery/input_suspend; do\n\
           [ -f \"$p\" ] && echo \"CC=$p\" && break\n\
         done\n\
         for d in /sys/block/sda /sys/block/sdb /sys/block/sde /sys/block/mmcblk0 /sys/block/dm-0; do\n\
           [ -f \"$d/queue/scheduler\" ] || continue\n\
           name=${d##*/}\n\
           _rf \"$d/queue/scheduler\"; _sc=$_v\n\
           _rf \"$d/queue/read_ahead_kb\"; _ra=$_v\n\
           echo \"BLK|$name|$_sc|$_ra\"\n\
         done\n\
         for d in /sys/devices/platform/kcal_ctrl.0 /sys/module/msm_drm/parameters; do\n\
           if [ -f \"$d/kcal\" ]; then\n\
             echo \"KCAL_BASE=$d\"\n\
             _rf \"$d/kcal\"; echo \"KCAL_RGB=$_v\"\n\
             _rf \"$d/kcal_sat\"; echo \"KCAL_SAT=$_v\"\n\
             _rf \"$d/kcal_val\"; echo \"KCAL_VAL=$_v\"\n\
             _rf \"$d/kcal_cont\"; echo \"KCAL_CONT=$_v\"\n\
             _rf \"$d/kcal_enable\"; echo \"KCAL_EN=$_v\"\n\
             break\n\
           fi\n\
         done\n\
         _th_n=0\n\
         for z in /sys/class/thermal/thermal_zone*; do\n\
           [ \"$_th_n\" -ge 10 ] && break\n\
           [ -f \"$z/temp\" ] || continue\n\
           _rf \"$z/temp\"; _t=$_v\n\
           case \"$_t\" in ''|*[!0-9-]*) continue;; esac\n\
           if [ \"$_t\" -gt 10000 ] && [ \"$_t\" -lt 130000 ]; then\n\
             _rf \"$z/type\"; _ty=$_v\n\
             [ -z \"$_ty\" ] && _ty=${z##*/}\n\
             echo \"TZ|$_ty|$z/temp\"\n\
             _th_n=$((_th_n + 1))\n\
           fi\n\
         done\n",
    );

    let wl_candidates = [
        ("IPA_WS (Modem)", "/sys/module/wakeup/parameters/enable_ipa_ws"),
        ("SensorHub (QCOM)", "/sys/module/wakeup/parameters/enable_qcom_rx_wakelock_ws"),
        ("WLAN RX", "/sys/module/wakeup/parameters/enable_wlan_rx_wake_ws"),
        ("WLAN Ctrl", "/sys/module/wakeup/parameters/enable_wlan_ctrl_wake_ws"),
        ("WLAN ExtScan", "/sys/module/wakeup/parameters/enable_wlan_extscan_wl_ws"),
        ("Bluetooth Bluesleep", "/sys/module/wakeup/parameters/enable_bluesleep_ws"),
        ("Netlink", "/sys/module/wakeup/parameters/enable_netlink_ws"),
        ("TimerFD", "/sys/module/wakeup/parameters/enable_timerfd_ws"),
    ];
    for (name, path) in &wl_candidates {
        cmd.push_str(&format!(
            "if [ -f {p} ]; then _rf {p}; echo \"WL|{n}|{p_raw}|$_v\"; fi\n",
            p = shell_escape(path),
            n = name,
            p_raw = path
        ));
    }

    let res = shell.exec(&cmd);

    let mut clusters = Vec::new();
    let mut gpu_found_kind = String::new();

    for line in res.stdout.lines() {
        if let Some(v) = line.strip_prefix("MODEL=") {
            snap.system.device_model = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("AND=") {
            snap.system.android_ver = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("SOC=") {
            snap.system.soc = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("KVER=") {
            snap.system.kernel_short = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("KFULL=") {
            snap.system.kernel_ver = v.trim().chars().take(110).collect();
        } else if let Some(v) = line.strip_prefix("SEL=") {
            snap.system.selinux = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("BOOT=") {
            snap.boot_script_active = v.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("POL|") {
            let parts: Vec<&str> = rest.splitn(4, '|').collect();
            if parts.len() == 4 {
                let policy_path = parts[0].trim().to_string();
                let cpus: Vec<usize> = parts[1]
                    .split_whitespace()
                    .filter_map(|x| x.parse::<usize>().ok())
                    .collect();
                let mut avail_freqs: Vec<u64> = parts[2]
                    .split_whitespace()
                    .filter_map(|x| x.parse::<u64>().ok())
                    .collect();
                avail_freqs.sort_unstable();
                avail_freqs.dedup();
                let avail_governors: Vec<String> = parts[3]
                    .split_whitespace()
                    .map(|s| s.to_string())
                    .collect();
                let idx = clusters.len();
                clusters.push(CpuCluster {
                    id: idx,
                    label: String::new(),
                    policy_path,
                    cpus,
                    avail_freqs,
                    avail_governors,
                    ..Default::default()
                });
            }
        } else if let Some(v) = line.strip_prefix("CID=") {
            if let Ok(id) = v.trim().parse::<usize>() {
                snap.core_ids.push(id);
            }
        } else if let Some(v) = line.strip_prefix("GPU_FOUND=") {
            gpu_found_kind = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("GPU_FREQS=") {
            let mut f: Vec<u64> = v
                .split_whitespace()
                .filter_map(|x| x.parse::<u64>().ok())
                .collect();
            f.sort_unstable();
            f.dedup();
            snap.gpu.avail_freqs = f;
        } else if let Some(v) = line.strip_prefix("GPU_GOVS=") {
            snap.gpu.avail_governors = v.split_whitespace().map(|s| s.to_string()).collect();
        } else if let Some(p) = line.strip_prefix("FC=") {
            snap.battery.fast_charge_path = Some(p.trim().to_string());
        } else if let Some(p) = line.strip_prefix("CC=") {
            snap.battery.charge_ctrl_path = Some(p.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("BLK|") {
            let parts: Vec<&str> = rest.splitn(3, '|').collect();
            if parts.len() == 3 {
                let name = parts[0].trim().to_string();
                let (sched, avail) = parse_bracketed_list(parts[1]);
                snap.blocks.push(BlockDevice {
                    sched_path: format!("/sys/block/{}/queue/scheduler", name),
                    ra_path: format!("/sys/block/{}/queue/read_ahead_kb", name),
                    name,
                    scheduler: sched,
                    avail_schedulers: avail,
                    read_ahead_kb: parts[2].trim().to_string(),
                });
            }
        } else if let Some(v) = line.strip_prefix("KCAL_BASE=") {
            snap.kcal.present = true;
            snap.kcal.base_path = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("KCAL_RGB=") {
            let nums: Vec<u32> = v
                .split_whitespace()
                .filter_map(|x| x.parse::<u32>().ok())
                .collect();
            if nums.len() >= 3 {
                snap.kcal.r = nums[0];
                snap.kcal.g = nums[1];
                snap.kcal.b = nums[2];
            }
        } else if let Some(v) = line.strip_prefix("KCAL_SAT=") {
            snap.kcal.sat = v.trim().parse().unwrap_or(255);
        } else if let Some(v) = line.strip_prefix("KCAL_VAL=") {
            snap.kcal.val = v.trim().parse().unwrap_or(255);
        } else if let Some(v) = line.strip_prefix("KCAL_CONT=") {
            snap.kcal.cont = v.trim().parse().unwrap_or(255);
        } else if let Some(v) = line.strip_prefix("KCAL_EN=") {
            snap.kcal.enabled = v.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("TZ|") {
            let parts: Vec<&str> = rest.splitn(2, '|').collect();
            if parts.len() == 2 {
                snap.thermal_paths
                    .push((parts[0].trim().to_string(), parts[1].trim().to_string()));
            }
        } else if let Some(rest) = line.strip_prefix("WL|") {
            let parts: Vec<&str> = rest.splitn(3, '|').collect();
            if parts.len() == 3 {
                let val = parts[2].trim();
                let blocked = val.eq_ignore_ascii_case("N") || val == "0";
                snap.wakelocks.push(WakelockItem {
                    name: parts[0].to_string(),
                    path: parts[1].to_string(),
                    blocked,
                });
            }
        }
    }

    if snap.system.device_model.is_empty() {
        snap.system.device_model = "Android Device".to_string();
    }
    if snap.system.kernel_short.is_empty() {
        snap.system.kernel_short = "Linux Kernel".to_string();
    }

    // Sort core IDs once
    snap.core_ids.sort_unstable();
    snap.core_ids.dedup();

    // Sort clusters ascending (Little -> Big -> Prime)
    clusters.sort_by_key(|c| c.avail_freqs.last().copied().unwrap_or(0));
    let n_clusters = clusters.len();
    for (i, c) in clusters.iter_mut().enumerate() {
        c.id = i;
        let tier = match (n_clusters, i) {
            (1, _) => "All Cores",
            (2, 0) => "Little",
            (2, 1) => "Big",
            (3, 0) => "Little",
            (3, 1) => "Big",
            (3, 2) => "Prime",
            (_, 0) => "Little",
            (n, x) if x == n - 1 => "Prime",
            _ => "Mid",
        };
        let cpu_range = if c.cpus.is_empty() {
            format!("Policy {}", i)
        } else if c.cpus.len() == 1 {
            format!("CPU {}", c.cpus[0])
        } else {
            format!("CPU {}-{}", c.cpus[0], c.cpus[c.cpus.len() - 1])
        };
        c.label = format!("Cluster {} ({}) · {}", i, tier, cpu_range);
    }
    snap.clusters = clusters;

    if gpu_found_kind == "adreno" {
        snap.gpu.present = true;
        snap.gpu.vendor = "Qualcomm Adreno".to_string();
        snap.gpu.cur_path = "/sys/class/kgsl/kgsl-3d0/devfreq/cur_freq".to_string();
        snap.gpu.min_path = "/sys/class/kgsl/kgsl-3d0/devfreq/min_freq".to_string();
        snap.gpu.max_path = "/sys/class/kgsl/kgsl-3d0/devfreq/max_freq".to_string();
        snap.gpu.gov_path = "/sys/class/kgsl/kgsl-3d0/devfreq/governor".to_string();
        snap.gpu.busy_path = "/sys/class/kgsl/kgsl-3d0/gpubusy".to_string();
        snap.gpu.freq_is_hz = true;
    } else if let Some(path) = gpu_found_kind.strip_prefix("devfreq:") {
        snap.gpu.present = true;
        snap.gpu.vendor = if path.contains("mali") {
            "ARM Mali".to_string()
        } else {
            "Devfreq GPU".to_string()
        };
        snap.gpu.cur_path = format!("{}/cur_freq", path);
        snap.gpu.min_path = format!("{}/min_freq", path);
        snap.gpu.max_path = format!("{}/max_freq", path);
        snap.gpu.gov_path = format!("{}/governor", path);
        snap.gpu.busy_path = format!("{}/load", path);
        snap.gpu.freq_is_hz = snap.gpu.avail_freqs.last().copied().unwrap_or(0) > 10_000_000;
    }

    if snap.kcal.present && snap.kcal.r == 0 && snap.kcal.g == 0 && snap.kcal.b == 0 {
        snap.kcal.r = 256;
        snap.kcal.g = 256;
        snap.kcal.b = 256;
    }

    // Immediate first live readout (zero-fork)
    refresh_live(shell, &mut snap);
    snap
}

/// Batched zero-fork governor tunables reader for all clusters in a single shell roundtrip.
pub fn refresh_cluster_tunables(shell: &mut RootShell, snap: &mut DeviceSnapshot) {
    if snap.clusters.is_empty() {
        return;
    }
    let mut cmd = String::from(
        "_rf() { _v=\"\"; [ -f \"$1\" ] && IFS= read -r _v < \"$1\" 2>/dev/null; }\n",
    );
    for (idx, c) in snap.clusters.iter().enumerate() {
        if c.governor.is_empty() {
            continue;
        }
        let gov_dir = format!("{}/{}", c.policy_path, c.governor);
        cmd.push_str(&format!(
            "if [ -d {d} ]; then\n\
               for f in {d}/*; do\n\
                 [ -f \"$f\" ] && [ -r \"$f\" ] || continue\n\
                 _rf \"$f\"\n\
                 [ ${{#_v}} -le 48 ] && echo \"TUN|{i}|${{f##*/}}|$f|$_v\"\n\
               done\n\
             fi\n",
            d = shell_escape(&gov_dir),
            i = idx
        ));
    }

    let res = shell.exec(&cmd);
    for c in &mut snap.clusters {
        c.tunables.clear();
    }
    for line in res.stdout.lines() {
        if let Some(rest) = line.strip_prefix("TUN|") {
            let parts: Vec<&str> = rest.splitn(4, '|').collect();
            if parts.len() == 4 {
                if let Ok(idx) = parts[0].parse::<usize>() {
                    if let Some(cl) = snap.clusters.get_mut(idx) {
                        cl.tunables.push((
                            parts[1].to_string(),
                            parts[2].to_string(),
                            parts[3].trim().to_string(),
                        ));
                    }
                }
            }
        }
    }
}

/// Ultra-fast zero-fork live telemetry polling (<10ms on Android).
/// Uses ONLY shell builtins (`read -r`, `echo`, `case`) and cached sysfs paths.
pub fn refresh_live(shell: &mut RootShell, snap: &mut DeviceSnapshot) {
    let mut cmd = String::with_capacity(2048);
    cmd.push_str(
        "_rf() { _v=\"\"; [ -f \"$1\" ] && IFS= read -r _v < \"$1\" 2>/dev/null; }\n\
         _rf /proc/stat; echo \"STAT=$_v\"\n\
         _rf /proc/uptime; echo \"UP=$_v\"\n",
    );

    // CPU clusters
    for (idx, c) in snap.clusters.iter().enumerate() {
        cmd.push_str(&format!(
            "_rf {p}/scaling_cur_freq; a=$_v\n\
             _rf {p}/scaling_min_freq; b=$_v\n\
             _rf {p}/scaling_max_freq; c=$_v\n\
             _rf {p}/scaling_governor; d=$_v\n\
             echo \"CL|{i}|$a|$b|$c|$d\"\n",
            i = idx,
            p = c.policy_path
        ));
    }

    // CPU cores (using cached core_ids — no globbing)
    for &id in &snap.core_ids {
        cmd.push_str(&format!(
            "_rf /sys/devices/system/cpu/cpu{id}/online; a=${{_v:-1}}\n\
             _rf /sys/devices/system/cpu/cpu{id}/cpufreq/scaling_cur_freq; b=${{_v:-0}}\n\
             echo \"CORE|{id}|$a|$b\"\n",
            id = id
        ));
    }

    // GPU
    if snap.gpu.present {
        cmd.push_str(&format!(
            "_rf {cur}; a=$_v\n\
             _rf {min}; b=$_v\n\
             _rf {max}; c=$_v\n\
             _rf {gov}; d=$_v\n\
             _rf {busy}; e=$_v\n\
             echo \"GPU|$a|$b|$c|$d|$e\"\n",
            cur = snap.gpu.cur_path,
            min = snap.gpu.min_path,
            max = snap.gpu.max_path,
            gov = snap.gpu.gov_path,
            busy = snap.gpu.busy_path
        ));
    }

    // Battery
    cmd.push_str(
        "_rf /sys/class/power_supply/battery/capacity; b1=$_v\n\
         _rf /sys/class/power_supply/battery/status; b2=$_v\n\
         _rf /sys/class/power_supply/battery/temp; b3=$_v\n\
         _rf /sys/class/power_supply/battery/voltage_now; b4=$_v\n\
         _rf /sys/class/power_supply/battery/current_now; b5=$_v\n\
         _rf /sys/class/power_supply/battery/health; b6=$_v\n\
         echo \"BAT|$b1|$b2|$b3|$b4|$b5|$b6\"\n",
    );
    if let Some(ref fc) = snap.battery.fast_charge_path {
        cmd.push_str(&format!("_rf {}; echo \"FCV=$_v\"\n", fc));
    }
    if let Some(ref cc) = snap.battery.charge_ctrl_path {
        cmd.push_str(&format!("_rf {}; echo \"CCV=$_v\"\n", cc));
    }

    // RAM (zero-fork /proc/meminfo parser, exits loop immediately once all 3 lines seen)
    cmd.push_str(
        "_mc=0\n\
         if [ -r /proc/meminfo ]; then\n\
           while IFS= read -r _ml; do\n\
             case \"$_ml\" in\n\
               MemTotal:*|MemAvailable:*|Cached:*)\n\
                 echo \"MEM|$_ml\"\n\
                 _mc=$((_mc + 1))\n\
                 [ \"$_mc\" -ge 3 ] && break\n\
                 ;;\n\
             esac\n\
           done < /proc/meminfo\n\
         fi\n",
    );

    // ZRAM + /proc/swaps (zero-fork)
    cmd.push_str(
        "if [ -d /sys/block/zram0 ]; then\n\
           echo 'ZRAM_PRESENT=1'\n\
           _rf /sys/block/zram0/disksize; echo \"ZRAM_DS=$_v\"\n\
           _rf /sys/block/zram0/mm_stat; echo \"ZRAM_MM=$_v\"\n\
           _rf /sys/block/zram0/comp_algorithm; echo \"ZRAM_ALG=$_v\"\n\
           _swp=''\n\
           if [ -r /proc/swaps ]; then\n\
             while IFS= read -r _sl; do\n\
               case \"$_sl\" in *zram0*) _swp=$_sl; break;; esac\n\
             done < /proc/swaps\n\
           fi\n\
           echo \"ZRAM_SWP=$_swp\"\n\
         else\n\
           echo 'ZRAM_PRESENT=0'\n\
         fi\n\
         _rf /proc/sys/vm/swappiness; v1=$_v\n\
         _rf /proc/sys/vm/vfs_cache_pressure; v2=$_v\n\
         _rf /proc/sys/vm/dirty_ratio; v3=$_v\n\
         _rf /proc/sys/vm/dirty_background_ratio; v4=$_v\n\
         echo \"VM|$v1|$v2|$v3|$v4\"\n",
    );

    // Cached thermal zones only (<=10 reads, zero globbing, zero forks!)
    for (idx, (_, path)) in snap.thermal_paths.iter().enumerate() {
        cmd.push_str(&format!("_rf {}; echo \"TH|{}|$_v\"\n", path, idx));
    }

    let res = shell.exec(&cmd);
    let mut cores = Vec::with_capacity(snap.core_ids.len());
    let mut thermals = Vec::with_capacity(snap.thermal_paths.len());

    for line in res.stdout.lines() {
        if let Some(v) = line.strip_prefix("STAT=") {
            let nums: Vec<u64> = v
                .split_whitespace()
                .skip(1)
                .filter_map(|x| x.parse::<u64>().ok())
                .collect();
            if nums.len() >= 4 {
                let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
                let total: u64 = nums.iter().sum();
                if snap.prev_cpu_total > 0 && total > snap.prev_cpu_total {
                    let dt = (total - snap.prev_cpu_total) as f32;
                    let di = idle.saturating_sub(snap.prev_cpu_idle) as f32;
                    snap.cpu_load_pct = ((dt - di) / dt * 100.0).clamp(0.0, 100.0);
                }
                snap.prev_cpu_total = total;
                snap.prev_cpu_idle = idle;
            }
        } else if let Some(v) = line.strip_prefix("UP=") {
            if let Some(secs_f) = v.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) {
                let secs = secs_f as u64;
                let h = secs / 3600;
                let m = (secs % 3600) / 60;
                snap.system.uptime = format!("{}j {}m", h, m);
            }
        } else if let Some(rest) = line.strip_prefix("CL|") {
            let p: Vec<&str> = rest.splitn(5, '|').collect();
            if p.len() == 5 {
                if let Ok(idx) = p[0].parse::<usize>() {
                    if let Some(cl) = snap.clusters.get_mut(idx) {
                        cl.cur_freq = p[1].trim().parse().unwrap_or(cl.cur_freq);
                        cl.min_freq = p[2].trim().parse().unwrap_or(cl.min_freq);
                        cl.max_freq = p[3].trim().parse().unwrap_or(cl.max_freq);
                        let g = p[4].trim();
                        if !g.is_empty() {
                            cl.governor = g.to_string();
                        }
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("CORE|") {
            let p: Vec<&str> = rest.splitn(3, '|').collect();
            if p.len() == 3 {
                if let Ok(id) = p[0].parse::<usize>() {
                    cores.push(CoreInfo {
                        id,
                        online: p[1].trim() != "0",
                        cur_freq: p[2].trim().parse().unwrap_or(0),
                    });
                }
            }
        } else if let Some(rest) = line.strip_prefix("GPU|") {
            let p: Vec<&str> = rest.splitn(5, '|').collect();
            if p.len() == 5 {
                snap.gpu.cur_freq = p[0].trim().parse().unwrap_or(snap.gpu.cur_freq);
                snap.gpu.min_freq = p[1].trim().parse().unwrap_or(snap.gpu.min_freq);
                snap.gpu.max_freq = p[2].trim().parse().unwrap_or(snap.gpu.max_freq);
                let g = p[3].trim();
                if !g.is_empty() {
                    snap.gpu.governor = g.to_string();
                }
                let busy_nums: Vec<f32> = p[4]
                    .split_whitespace()
                    .filter_map(|x| x.parse::<f32>().ok())
                    .collect();
                if busy_nums.len() >= 2 && busy_nums[1] > 0.0 {
                    snap.gpu.busy_pct = Some((busy_nums[0] / busy_nums[1] * 100.0).clamp(0.0, 100.0));
                } else if busy_nums.len() == 1 {
                    snap.gpu.busy_pct = Some(busy_nums[0].clamp(0.0, 100.0));
                }
            }
        } else if let Some(rest) = line.strip_prefix("BAT|") {
            let p: Vec<&str> = rest.splitn(6, '|').collect();
            if p.len() == 6 {
                snap.battery.level = p[0].trim().parse().unwrap_or(snap.battery.level);
                let st = p[1].trim();
                if !st.is_empty() {
                    snap.battery.status = st.to_string();
                }
                if let Ok(t) = p[2].trim().parse::<f32>() {
                    snap.battery.temp_c = if t > 100.0 { t / 10.0 } else { t };
                }
                if let Ok(v) = p[3].trim().parse::<f32>() {
                    snap.battery.voltage_mv = if v > 10_000.0 { v / 1000.0 } else { v };
                }
                if let Ok(c) = p[4].trim().parse::<f32>() {
                    snap.battery.current_ma = if c.abs() > 20_000.0 { c / 1000.0 } else { c };
                }
                let h = p[5].trim();
                if !h.is_empty() {
                    snap.battery.health = h.to_string();
                }
            }
        } else if let Some(v) = line.strip_prefix("FCV=") {
            snap.battery.fast_charge_on = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("CCV=") {
            if let Some(ref p) = snap.battery.charge_ctrl_path {
                if p.contains("input_suspend") {
                    snap.battery.charging_enabled = v.trim() == "0";
                } else {
                    snap.battery.charging_enabled = v.trim() != "0";
                }
            }
        } else if let Some(rest) = line.strip_prefix("MEM|") {
            let mut toks = rest.split_whitespace();
            let key = toks.next().unwrap_or("");
            let kb = toks.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            match key {
                "MemTotal:" => snap.ram.total_mb = kb / 1024,
                "MemAvailable:" => snap.ram.available_mb = kb / 1024,
                "Cached:" => snap.ram.cached_mb = kb / 1024,
                _ => {}
            }
        } else if let Some(v) = line.strip_prefix("ZRAM_PRESENT=") {
            snap.zram.present = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("ZRAM_DS=") {
            let bytes = v.trim().parse::<u64>().unwrap_or(0);
            snap.zram.disksize_mb = bytes / (1024 * 1024);
        } else if let Some(v) = line.strip_prefix("ZRAM_MM=") {
            let nums: Vec<f64> = v
                .split_whitespace()
                .filter_map(|x| x.parse::<f64>().ok())
                .collect();
            if nums.len() >= 3 {
                snap.zram.orig_data_mb = (nums[0] / (1024.0 * 1024.0)) as f32;
                snap.zram.compr_data_mb = (nums[1] / (1024.0 * 1024.0)) as f32;
                snap.zram.mem_used_mb = (nums[2] / (1024.0 * 1024.0)) as f32;
                snap.zram.comp_ratio = if snap.zram.compr_data_mb > 0.1 {
                    snap.zram.orig_data_mb / snap.zram.compr_data_mb
                } else {
                    0.0
                };
            }
        } else if let Some(v) = line.strip_prefix("ZRAM_ALG=") {
            let (alg, avail) = parse_bracketed_list(v);
            snap.zram.algorithm = alg;
            snap.zram.avail_algorithms = avail;
        } else if let Some(v) = line.strip_prefix("ZRAM_SWP=") {
            let cols: Vec<&str> = v.split_whitespace().collect();
            if cols.len() >= 4 {
                snap.zram.is_active = true;
                let used_kb = cols[3].parse::<f32>().unwrap_or(0.0);
                snap.zram.swap_used_mb = used_kb / 1024.0;
            } else {
                snap.zram.is_active = false;
                snap.zram.swap_used_mb = 0.0;
            }
        } else if let Some(rest) = line.strip_prefix("VM|") {
            let p: Vec<&str> = rest.splitn(4, '|').collect();
            if p.len() == 4 {
                snap.zram.swappiness = p[0].trim().to_string();
                snap.zram.vfs_cache_pressure = p[1].trim().to_string();
                snap.zram.dirty_ratio = p[2].trim().to_string();
                snap.zram.dirty_bg_ratio = p[3].trim().to_string();
            }
        } else if let Some(rest) = line.strip_prefix("TH|") {
            let p: Vec<&str> = rest.splitn(2, '|').collect();
            if p.len() == 2 {
                if let (Ok(idx), Ok(raw)) = (p[0].parse::<usize>(), p[1].trim().parse::<f32>()) {
                    if let Some((name, _)) = snap.thermal_paths.get(idx) {
                        if raw > 10_000.0 && raw < 130_000.0 {
                            thermals.push(ThermalZone {
                                name: name.clone(),
                                temp_c: raw / 1000.0,
                            });
                        }
                    }
                }
            }
        }
    }

    snap.ram.used_mb = snap.ram.total_mb.saturating_sub(snap.ram.available_mb);
    cores.sort_by_key(|c| c.id);
    if !cores.is_empty() {
        snap.cores = cores;
    }
    if !thermals.is_empty() {
        thermals.sort_by(|a, b| {
            b.temp_c
                .partial_cmp(&a.temp_c)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        snap.thermals = thermals;
    }
}

pub fn apply_zram_config(shell: &mut RootShell, size_mb: u64, algo: &str) -> Result<String, String> {
    if !shell.is_rooted {
        return Err("Butuh akses Root untuk mengubah ZRAM".to_string());
    }
    if size_mb == 0 {
        let cmd = "swapoff /dev/block/zram0 2>/dev/null; echo 1 > /sys/block/zram0/reset 2>/dev/null; echo OK";
        let res = shell.exec_with_stderr(cmd);
        if res.stdout.contains("OK") {
            return Ok("ZRAM dimatikan (0 MB)".to_string());
        }
        return Err(format!("Gagal mematikan ZRAM: {}", res.stdout));
    }

    let bytes = size_mb * 1024 * 1024;
    let alg_esc = shell_escape(algo);
    let cmd = format!(
        "swapoff /dev/block/zram0 2>/dev/null\n\
         echo 1 > /sys/block/zram0/reset\n\
         if [ -n {alg} ]; then echo {alg} > /sys/block/zram0/comp_algorithm 2>/dev/null; fi\n\
         echo {bytes} > /sys/block/zram0/disksize || exit 3\n\
         mkswap /dev/block/zram0 >/dev/null 2>&1 || exit 4\n\
         swapon /dev/block/zram0 || exit 5\n\
         echo ZRAM_DONE",
        alg = alg_esc,
        bytes = bytes
    );
    let res = shell.exec_with_stderr(&cmd);
    if res.stdout.contains("ZRAM_DONE") {
        Ok(format!("ZRAM aktif: {} MB ({})", size_mb, algo))
    } else {
        Err(format!("Gagal set ZRAM (code {}): {}", res.exit_code, res.stdout))
    }
}

pub fn save_boot_script(
    shell: &mut RootShell,
    tweaks: &BTreeMap<String, String>,
    zram_cfg: Option<(u64, String)>,
) -> Result<String, String> {
    if !shell.is_rooted {
        return Err("Butuh akses Root untuk Apply on Boot".to_string());
    }
    let mut script = String::from(
        "#!/system/bin/sh\n\
         # Generated by KernelPulse Rust v3.1\n\
         sleep 20\n",
    );
    if let Some((mb, ref algo)) = zram_cfg {
        if mb == 0 {
            script.push_str("swapoff /dev/block/zram0 2>/dev/null\necho 1 > /sys/block/zram0/reset\n");
        } else {
            let bytes = mb * 1024 * 1024;
            script.push_str(&format!(
                "swapoff /dev/block/zram0 2>/dev/null\n\
                 echo 1 > /sys/block/zram0/reset\n\
                 echo {} > /sys/block/zram0/comp_algorithm 2>/dev/null\n\
                 echo {} > /sys/block/zram0/disksize\n\
                 mkswap /dev/block/zram0 >/dev/null 2>&1\n\
                 swapon /dev/block/zram0\n",
                shell_escape(algo),
                bytes
            ));
        }
    }
    for (path, val) in tweaks {
        script.push_str(&format!(
            "chmod 644 {p} 2>/dev/null; printf '%s' {v} > {p} 2>/dev/null\n",
            p = shell_escape(path),
            v = shell_escape(val)
        ));
    }

    let cmd = format!(
        "mkdir -p /data/adb/service.d && cat << 'KP_EOF' > {bp}\n{body}KP_EOF\nchmod 755 {bp}",
        bp = BOOT_SCRIPT_PATH,
        body = script
    );
    let res = shell.exec_with_stderr(&cmd);
    if res.exit_code == 0 {
        Ok(format!("Tersimpan ke {} ({} tweak)", BOOT_SCRIPT_PATH, tweaks.len()))
    } else {
        Err(format!("Gagal menulis script boot: {}", res.stdout))
    }
}

pub fn remove_boot_script(shell: &mut RootShell) -> Result<String, String> {
    if !shell.is_rooted {
        return Err("Butuh akses Root".to_string());
    }
    let res = shell.exec(&format!("rm -f {}", BOOT_SCRIPT_PATH));
    if res.exit_code == 0 {
        Ok("Apply on Boot dinonaktifkan & script dihapus".to_string())
    } else {
        Err("Gagal menghapus script boot".to_string())
    }
}

pub fn save_profile_json(
    shell: &mut RootShell,
    dir: &str,
    profile: &KernelProfile,
) -> Result<String, String> {
    let safe_name: String = profile
        .name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let fname = if safe_name.is_empty() {
        "kernelpulse_profile".to_string()
    } else {
        safe_name
    };
    let full_path = format!("{}/{}.json", dir.trim_end_matches('/'), fname);
    let json = serde_json::to_string_pretty(profile).map_err(|e| e.to_string())?;
    let cmd = format!(
        "mkdir -p {d} && cat << 'KP_JSON_EOF' > {p}\n{j}\nKP_JSON_EOF",
        d = shell_escape(dir),
        p = shell_escape(&full_path),
        j = json
    );
    let res = shell.exec_with_stderr(&cmd);
    if res.exit_code == 0 {
        Ok(format!("Profil disimpan: {}", full_path))
    } else {
        Err(format!("Gagal simpan profil: {}", res.stdout))
    }
}

pub fn load_profile_json(shell: &mut RootShell, path: &str) -> Result<KernelProfile, String> {
    let raw = shell
        .read_file(path)
        .ok_or_else(|| format!("Gagal membaca file: {}", path))?;
    serde_json::from_str::<KernelProfile>(&raw)
        .map_err(|e| format!("Format JSON profil tidak valid: {}", e))
}

pub fn backup_boot_partition(shell: &mut RootShell, out_dir: &str) -> Result<String, String> {
    if !shell.is_rooted {
        return Err("Butuh akses Root untuk backup boot".to_string());
    }
    let cmd = format!(
        "mkdir -p {d}\n\
         SLOT=$(getprop ro.boot.slot_suffix 2>/dev/null)\n\
         SRC=\"\"\n\
         for c in \"/dev/block/by-name/boot$SLOT\" \"/dev/block/bootdevice/by-name/boot$SLOT\" \"/dev/block/by-name/boot\"; do\n\
           if [ -e \"$c\" ]; then SRC=\"$c\"; break; fi\n\
         done\n\
         [ -z \"$SRC\" ] && echo 'ERR:Partisi boot tidak ditemukan' && exit 2\n\
         TS=$(date +%Y%m%d_%H%M%S 2>/dev/null || echo backup)\n\
         OUT=\"{d_raw}/boot${{SLOT}}_${{TS}}.img\"\n\
         dd if=\"$SRC\" of=\"$OUT\" bs=4096 2>&1 && echo \"OK:$OUT\"",
        d = shell_escape(out_dir),
        d_raw = out_dir.trim_end_matches('/')
    );
    let res = shell.exec_with_stderr(&cmd);
    for line in res.stdout.lines() {
        if let Some(p) = line.strip_prefix("OK:") {
            return Ok(format!("Backup sukses: {}", p.trim()));
        }
        if let Some(e) = line.strip_prefix("ERR:") {
            return Err(e.trim().to_string());
        }
    }
    Err(format!("Backup gagal: {}", res.stdout))
}

pub fn flash_anykernel3(shell: &mut RootShell, zip_path: &str) -> Result<String, String> {
    if !shell.is_rooted {
        return Err("Butuh akses Root untuk flash AnyKernel3".to_string());
    }
    let z_esc = shell_escape(zip_path);
    let cmd = format!(
        "TMP=/data/local/tmp/kp_ak3\n\
         rm -rf \"$TMP\" && mkdir -p \"$TMP\"\n\
         unzip -o {z} META-INF/com/google/android/update-binary -d \"$TMP\" >/dev/null 2>&1\n\
         if [ ! -f \"$TMP/META-INF/com/google/android/update-binary\" ]; then\n\
           rm -rf \"$TMP\"\n\
           echo 'ERR: Bukan paket AnyKernel3 yang valid (update-binary tidak ada)'\n\
           exit 2\n\
         fi\n\
         chmod 755 \"$TMP/META-INF/com/google/android/update-binary\"\n\
         sh \"$TMP/META-INF/com/google/android/update-binary\" 3 1 {z}\n\
         RC=$?\n\
         rm -rf \"$TMP\"\n\
         exit $RC",
        z = z_esc
    );
    let res = shell.exec_with_stderr(&cmd);
    if res.exit_code == 0 {
        Ok(res.stdout)
    } else {
        Err(if res.stdout.is_empty() {
            format!("Flash gagal dengan kode {}", res.exit_code)
        } else {
            res.stdout
        })
    }
}
