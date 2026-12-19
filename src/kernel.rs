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
    pub cpu_load_pct: f32,
    pub prev_cpu_total: u64,
    pub prev_cpu_idle: u64,
    pub gpu: GpuInfo,
    pub battery: BatteryInfo,
    pub thermals: Vec<ThermalZone>,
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
    if is_hz {
        format!("{} MHz", raw / 1_000_000)
    } else if raw > 10_000_000 {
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

pub fn scan_initial(shell: &mut RootShell) -> DeviceSnapshot {
    let mut snap = DeviceSnapshot::default();
    snap.system.is_rooted = shell.is_rooted;
    snap.system.root_provider = shell.provider.clone();

    // 1. System info (single shell call)
    let sys_cmd = "\
        printf 'MODEL=%s\\n' \"$(getprop ro.product.model 2>/dev/null)\"\n\
        printf 'AND=%s\\n' \"$(getprop ro.build.version.release 2>/dev/null)\"\n\
        printf 'SOC=%s\\n' \"$(getprop ro.board.platform 2>/dev/null || getprop ro.hardware 2>/dev/null)\"\n\
        printf 'KVER=%s\\n' \"$(uname -r 2>/dev/null)\"\n\
        printf 'KFULL=%s\\n' \"$(cat /proc/version 2>/dev/null | cut -c1-110)\"\n\
        printf 'SEL=%s\\n' \"$(getenforce 2>/dev/null || echo Unknown)\"\n\
        [ -f /data/adb/service.d/99kernelpulse.sh ] && echo 'BOOT=1' || echo 'BOOT=0'\n\
    ";
    let res = shell.exec(sys_cmd);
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
            snap.system.kernel_ver = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("SEL=") {
            snap.system.selinux = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("BOOT=") {
            snap.boot_script_active = v.trim() == "1";
        }
    }
    if snap.system.device_model.is_empty() {
        snap.system.device_model = "Android Device".to_string();
    }
    if snap.system.kernel_short.is_empty() {
        snap.system.kernel_short = "Linux Kernel".to_string();
    }

    // 2. Discover CPU policies / clusters
    let pol_cmd = "\
        for p in /sys/devices/system/cpu/cpufreq/policy*; do\n\
          [ -d \"$p\" ] || continue\n\
          printf 'POL|%s|%s|%s|%s\\n' \
            \"$p\" \
            \"$(cat \"$p/related_cpus\" 2>/dev/null || cat \"$p/affected_cpus\" 2>/dev/null)\" \
            \"$(cat \"$p/scaling_available_frequencies\" 2>/dev/null)\" \
            \"$(cat \"$p/scaling_available_governors\" 2>/dev/null)\"\n\
        done";
    let pol_res = shell.exec(pol_cmd);
    let mut clusters = Vec::new();
    for line in pol_res.stdout.lines() {
        if let Some(rest) = line.strip_prefix("POL|") {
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
        }
    }
    // Sort clusters by max available frequency ascending (Little -> Big -> Prime)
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

    // 3. Discover GPU (Adreno / Mali / Devfreq)
    snap.gpu = discover_gpu(shell);

    // 4. Discover Battery extra controls
    let bat_ctrl_cmd = "\
        for p in /sys/kernel/fast_charge/force_fast_charge /sys/class/power_supply/battery/fast_charge; do\n\
          [ -f \"$p\" ] && echo \"FC=$p\" && break\n\
        done\n\
        for p in /sys/class/power_supply/battery/charging_enabled /sys/class/power_supply/battery/input_suspend; do\n\
          [ -f \"$p\" ] && echo \"CC=$p\" && break\n\
        done";
    let bc = shell.exec(bat_ctrl_cmd);
    for line in bc.stdout.lines() {
        if let Some(p) = line.strip_prefix("FC=") {
            snap.battery.fast_charge_path = Some(p.trim().to_string());
        } else if let Some(p) = line.strip_prefix("CC=") {
            snap.battery.charge_ctrl_path = Some(p.trim().to_string());
        }
    }

    // 5. Discover Block Devices (I/O)
    let io_cmd = "\
        for d in /sys/block/sda /sys/block/sdb /sys/block/sde /sys/block/mmcblk0 /sys/block/dm-0; do\n\
          [ -f \"$d/queue/scheduler\" ] || continue\n\
          name=$(basename \"$d\")\n\
          printf 'BLK|%s|%s|%s\\n' \"$name\" \"$(cat \"$d/queue/scheduler\" 2>/dev/null)\" \"$(cat \"$d/queue/read_ahead_kb\" 2>/dev/null)\"\n\
        done";
    let io_res = shell.exec(io_cmd);
    for line in io_res.stdout.lines() {
        if let Some(rest) = line.strip_prefix("BLK|") {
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
        }
    }

    // 6. Discover KCAL
    snap.kcal = discover_kcal(shell);

    // 7. Discover Wakelocks
    snap.wakelocks = discover_wakelocks(shell);

    // Initial live refresh (strictly read-only!)
    refresh_live(shell, &mut snap);
    refresh_cluster_tunables(shell, &mut snap);
    snap
}

fn discover_gpu(shell: &mut RootShell) -> GpuInfo {
    let mut gpu = GpuInfo::default();
    // Try Adreno kgsl-3d0 first
    let adreno = shell.exec(
        "if [ -d /sys/class/kgsl/kgsl-3d0 ]; then\n\
           echo 'FOUND=adreno'\n\
           printf 'FREQS=%s\\n' \"$(cat /sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies 2>/dev/null || cat /sys/class/kgsl/kgsl-3d0/gpu_available_frequencies 2>/dev/null)\"\n\
           printf 'GOVS=%s\\n' \"$(cat /sys/class/kgsl/kgsl-3d0/devfreq/available_governors 2>/dev/null)\"\n\
         else\n\
           for d in /sys/class/devfreq/*gpu* /sys/class/devfreq/*mali* /sys/class/devfreq/*kgsl*; do\n\
             [ -d \"$d\" ] || continue\n\
             echo \"FOUND=devfreq:$d\"\n\
             printf 'FREQS=%s\\n' \"$(cat \"$d/available_frequencies\" 2>/dev/null)\"\n\
             printf 'GOVS=%s\\n' \"$(cat \"$d/available_governors\" 2>/dev/null)\"\n\
             break\n\
           done\n\
         fi",
    );

    let mut found_kind = String::new();
    for line in adreno.stdout.lines() {
        if let Some(v) = line.strip_prefix("FOUND=") {
            found_kind = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("FREQS=") {
            let mut f: Vec<u64> = v
                .split_whitespace()
                .filter_map(|x| x.parse::<u64>().ok())
                .collect();
            f.sort_unstable();
            f.dedup();
            gpu.avail_freqs = f;
        } else if let Some(v) = line.strip_prefix("GOVS=") {
            gpu.avail_governors = v.split_whitespace().map(|s| s.to_string()).collect();
        }
    }

    if found_kind == "adreno" {
        gpu.present = true;
        gpu.vendor = "Qualcomm Adreno".to_string();
        gpu.cur_path = "/sys/class/kgsl/kgsl-3d0/devfreq/cur_freq".to_string();
        gpu.min_path = "/sys/class/kgsl/kgsl-3d0/devfreq/min_freq".to_string();
        gpu.max_path = "/sys/class/kgsl/kgsl-3d0/devfreq/max_freq".to_string();
        gpu.gov_path = "/sys/class/kgsl/kgsl-3d0/devfreq/governor".to_string();
        gpu.busy_path = "/sys/class/kgsl/kgsl-3d0/gpubusy".to_string();
        gpu.freq_is_hz = true;
    } else if let Some(path) = found_kind.strip_prefix("devfreq:") {
        gpu.present = true;
        gpu.vendor = if path.contains("mali") {
            "ARM Mali".to_string()
        } else {
            "Devfreq GPU".to_string()
        };
        gpu.cur_path = format!("{}/cur_freq", path);
        gpu.min_path = format!("{}/min_freq", path);
        gpu.max_path = format!("{}/max_freq", path);
        gpu.gov_path = format!("{}/governor", path);
        gpu.busy_path = format!("{}/load", path);
        gpu.freq_is_hz = gpu.avail_freqs.last().copied().unwrap_or(0) > 10_000_000;
    }
    gpu
}

fn discover_kcal(shell: &mut RootShell) -> KcalInfo {
    let mut k = KcalInfo::default();
    let res = shell.exec(
        "for d in /sys/devices/platform/kcal_ctrl.0 /sys/module/msm_drm/parameters; do\n\
           if [ -f \"$d/kcal\" ]; then\n\
             echo \"BASE=$d\"\n\
             printf 'RGB=%s\\n' \"$(cat \"$d/kcal\" 2>/dev/null)\"\n\
             printf 'SAT=%s\\n' \"$(cat \"$d/kcal_sat\" 2>/dev/null)\"\n\
             printf 'VAL=%s\\n' \"$(cat \"$d/kcal_val\" 2>/dev/null)\"\n\
             printf 'CONT=%s\\n' \"$(cat \"$d/kcal_cont\" 2>/dev/null)\"\n\
             printf 'EN=%s\\n' \"$(cat \"$d/kcal_enable\" 2>/dev/null)\"\n\
             break\n\
           fi\n\
         done",
    );
    for line in res.stdout.lines() {
        if let Some(v) = line.strip_prefix("BASE=") {
            k.present = true;
            k.base_path = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("RGB=") {
            let nums: Vec<u32> = v
                .split_whitespace()
                .filter_map(|x| x.parse::<u32>().ok())
                .collect();
            if nums.len() >= 3 {
                k.r = nums[0];
                k.g = nums[1];
                k.b = nums[2];
            }
        } else if let Some(v) = line.strip_prefix("SAT=") {
            k.sat = v.trim().parse().unwrap_or(255);
        } else if let Some(v) = line.strip_prefix("VAL=") {
            k.val = v.trim().parse().unwrap_or(255);
        } else if let Some(v) = line.strip_prefix("CONT=") {
            k.cont = v.trim().parse().unwrap_or(255);
        } else if let Some(v) = line.strip_prefix("EN=") {
            k.enabled = v.trim() == "1";
        }
    }
    if k.present && k.r == 0 && k.g == 0 && k.b == 0 {
        k.r = 256;
        k.g = 256;
        k.b = 256;
    }
    k
}

fn discover_wakelocks(shell: &mut RootShell) -> Vec<WakelockItem> {
    let candidates = [
        ("IPA_WS (Modem)", "/sys/module/wakeup/parameters/enable_ipa_ws"),
        ("SensorHub (QCOM)", "/sys/module/wakeup/parameters/enable_qcom_rx_wakelock_ws"),
        ("WLAN RX", "/sys/module/wakeup/parameters/enable_wlan_rx_wake_ws"),
        ("WLAN Ctrl", "/sys/module/wakeup/parameters/enable_wlan_ctrl_wake_ws"),
        ("WLAN ExtScan", "/sys/module/wakeup/parameters/enable_wlan_extscan_wl_ws"),
        ("Bluetooth Bluesleep", "/sys/module/wakeup/parameters/enable_bluesleep_ws"),
        ("Netlink", "/sys/module/wakeup/parameters/enable_netlink_ws"),
        ("TimerFD", "/sys/module/wakeup/parameters/enable_timerfd_ws"),
    ];
    let mut cmd = String::new();
    for (name, path) in &candidates {
        cmd.push_str(&format!(
            "[ -f {p} ] && printf 'WL|{n}|{p}|%s\\n' \"$(cat {p} 2>/dev/null)\"\n",
            p = shell_escape(path),
            n = name
        ));
    }
    let res = shell.exec(&cmd);
    let mut out = Vec::new();
    for line in res.stdout.lines() {
        if let Some(rest) = line.strip_prefix("WL|") {
            let parts: Vec<&str> = rest.splitn(3, '|').collect();
            if parts.len() == 3 {
                let val = parts[2].trim();
                // On kernel wakeup parameters: 'N' or '0' means blocked
                let blocked = val.eq_ignore_ascii_case("N") || val == "0";
                out.push(WakelockItem {
                    name: parts[0].to_string(),
                    path: parts[1].to_string(),
                    blocked,
                });
            }
        }
    }
    out
}

pub fn refresh_cluster_tunables(shell: &mut RootShell, snap: &mut DeviceSnapshot) {
    for c in &mut snap.clusters {
        let gov_dir = format!("{}/{}", c.policy_path, c.governor);
        let cmd = format!(
            "if [ -d {d} ]; then\n\
               for f in {d}/*; do\n\
                 [ -f \"$f\" ] && [ -r \"$f\" ] || continue\n\
                 val=$(head -n 1 \"$f\" 2>/dev/null)\n\
                 [ ${{#val}} -le 48 ] && printf 'TUN|%s|%s|%s\\n' \"$(basename \"$f\")\" \"$f\" \"$val\"\n\
               done\n\
             fi",
            d = shell_escape(&gov_dir)
        );
        let res = shell.exec(&cmd);
        let mut tuns = Vec::new();
        for line in res.stdout.lines() {
            if let Some(rest) = line.strip_prefix("TUN|") {
                let parts: Vec<&str> = rest.splitn(3, '|').collect();
                if parts.len() == 3 {
                    tuns.push((
                        parts[0].to_string(),
                        parts[1].to_string(),
                        parts[2].trim().to_string(),
                    ));
                }
            }
        }
        c.tunables = tuns;
    }
}

pub fn refresh_live(shell: &mut RootShell, snap: &mut DeviceSnapshot) {
    // 1. Live CPU clusters + cores + /proc/stat + uptime
    let mut cmd = String::from(
        "printf 'STAT=%s\\n' \"$(head -n 1 /proc/stat 2>/dev/null)\"\n\
         printf 'UP=%s\\n' \"$(cat /proc/uptime 2>/dev/null)\"\n",
    );
    for (idx, c) in snap.clusters.iter().enumerate() {
        cmd.push_str(&format!(
            "printf 'CL|{i}|%s|%s|%s|%s\\n' \
             \"$(cat {p}/scaling_cur_freq 2>/dev/null)\" \
             \"$(cat {p}/scaling_min_freq 2>/dev/null)\" \
             \"$(cat {p}/scaling_max_freq 2>/dev/null)\" \
             \"$(cat {p}/scaling_governor 2>/dev/null)\"\n",
            i = idx,
            p = c.policy_path
        ));
    }
    cmd.push_str(
        "for c in /sys/devices/system/cpu/cpu[0-9]*; do\n\
           id=${c##*/cpu}\n\
           case \"$id\" in ''|*[!0-9]*) continue;; esac\n\
           on=$(cat \"$c/online\" 2>/dev/null || echo 1)\n\
           fr=$(cat \"$c/cpufreq/scaling_cur_freq\" 2>/dev/null || echo 0)\n\
           printf 'CORE|%s|%s|%s\\n' \"$id\" \"$on\" \"$fr\"\n\
         done\n",
    );

    if snap.gpu.present {
        cmd.push_str(&format!(
            "printf 'GPU|%s|%s|%s|%s|%s\\n' \
             \"$(cat {cur} 2>/dev/null)\" \
             \"$(cat {min} 2>/dev/null)\" \
             \"$(cat {max} 2>/dev/null)\" \
             \"$(cat {gov} 2>/dev/null)\" \
             \"$(cat {busy} 2>/dev/null)\"\n",
            cur = snap.gpu.cur_path,
            min = snap.gpu.min_path,
            max = snap.gpu.max_path,
            gov = snap.gpu.gov_path,
            busy = snap.gpu.busy_path
        ));
    }

    // Battery
    cmd.push_str(
        "B=/sys/class/power_supply/battery\n\
         printf 'BAT|%s|%s|%s|%s|%s|%s\\n' \
           \"$(cat $B/capacity 2>/dev/null)\" \
           \"$(cat $B/status 2>/dev/null)\" \
           \"$(cat $B/temp 2>/dev/null)\" \
           \"$(cat $B/voltage_now 2>/dev/null)\" \
           \"$(cat $B/current_now 2>/dev/null)\" \
           \"$(cat $B/health 2>/dev/null)\"\n",
    );
    if let Some(ref fc) = snap.battery.fast_charge_path {
        cmd.push_str(&format!("printf 'FCV=%s\\n' \"$(cat {} 2>/dev/null)\"\n", fc));
    }
    if let Some(ref cc) = snap.battery.charge_ctrl_path {
        cmd.push_str(&format!("printf 'CCV=%s\\n' \"$(cat {} 2>/dev/null)\"\n", cc));
    }

    // RAM + ZRAM (live real-time readout!) + VM
    cmd.push_str(
        "awk '/^(MemTotal|MemAvailable|Cached):/ {printf \"MEM|%s|%s\\n\", $1, $2}' /proc/meminfo 2>/dev/null\n\
         if [ -d /sys/block/zram0 ]; then\n\
           echo 'ZRAM_PRESENT=1'\n\
           printf 'ZRAM_DS=%s\\n' \"$(cat /sys/block/zram0/disksize 2>/dev/null)\"\n\
           printf 'ZRAM_MM=%s\\n' \"$(cat /sys/block/zram0/mm_stat 2>/dev/null)\"\n\
           printf 'ZRAM_ALG=%s\\n' \"$(cat /sys/block/zram0/comp_algorithm 2>/dev/null)\"\n\
           printf 'ZRAM_SWP=%s\\n' \"$(grep zram0 /proc/swaps 2>/dev/null | head -n 1)\"\n\
         else\n\
           echo 'ZRAM_PRESENT=0'\n\
         fi\n\
         printf 'VM|%s|%s|%s|%s\\n' \
           \"$(cat /proc/sys/vm/swappiness 2>/dev/null)\" \
           \"$(cat /proc/sys/vm/vfs_cache_pressure 2>/dev/null)\" \
           \"$(cat /proc/sys/vm/dirty_ratio 2>/dev/null)\" \
           \"$(cat /proc/sys/vm/dirty_background_ratio 2>/dev/null)\"\n",
    );

    // Top thermal zones (limit 10 meaningful zones)
    cmd.push_str(
        "for z in /sys/class/thermal/thermal_zone*; do\n\
           [ -f \"$z/temp\" ] || continue\n\
           t=$(cat \"$z/temp\" 2>/dev/null)\n\
           ty=$(cat \"$z/type\" 2>/dev/null)\n\
           case \"$t\" in ''|*[!0-9-]*) continue;; esac\n\
           [ \"$t\" -gt 10000 ] && [ \"$t\" -lt 130000 ] && printf 'TH|%s|%s\\n' \"$ty\" \"$t\"\n\
         done | head -n 12\n",
    );

    let res = shell.exec(&cmd);
    let mut cores = Vec::new();
    let mut thermals = Vec::new();

    for line in res.stdout.lines() {
        if let Some(v) = line.strip_prefix("STAT=") {
            // cpu user nice system idle iowait irq softirq steal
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
                    // Normalize uA -> mA cleanly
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
            let p: Vec<&str> = rest.splitn(2, '|').collect();
            if p.len() == 2 {
                let kb = p[1].trim().parse::<u64>().unwrap_or(0);
                match p[0].trim() {
                    "MemTotal:" => snap.ram.total_mb = kb / 1024,
                    "MemAvailable:" => snap.ram.available_mb = kb / 1024,
                    "Cached:" => snap.ram.cached_mb = kb / 1024,
                    _ => {}
                }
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
                if let Ok(raw) = p[1].trim().parse::<f32>() {
                    thermals.push(ThermalZone {
                        name: p[0].trim().to_string(),
                        temp_c: raw / 1000.0,
                    });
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
         # Generated by KernelPulse Rust v3\n\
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
