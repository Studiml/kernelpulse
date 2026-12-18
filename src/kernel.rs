use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Command;

// ==========================================
// 1. MESIN ROOT SHELL (su -c)
// ==========================================
pub struct RootShell;

impl RootShell {
    pub fn run(cmd: &str) -> Result<String, String> {
        let out = Command::new("su")
            .arg("-c")
            .arg(cmd)
            .output()
            .map_err(|e| format!("Gagal memanggil su: {}", e))?;

        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();

        if out.status.success() {
            Ok(stdout)
        } else {
            Err(if stderr.is_empty() { stdout } else { stderr })
        }
    }

    pub fn has_root() -> bool {
        Self::run("id")
            .map(|s| s.contains("uid=0"))
            .unwrap_or(false)
    }

    pub fn exists(path: &str) -> bool {
        Self::run(&format!("[ -e \"{}\" ] && echo 1 || echo 0", path))
            .map(|s| s == "1")
            .unwrap_or(false)
    }

    pub fn read_node(path: &str) -> Option<String> {
        Self::run(&format!("cat \"{}\"", path))
            .ok()
            .filter(|s| !s.is_empty())
    }

    pub fn write_node(path: &str, value: &str) -> Result<(), String> {
        if !is_safe_kernel_path(path) {
            return Err("Path ditolak demi keamanan (harus di dalam /sys/ atau /proc/).".into());
        }
        let safe_val = value.replace('\'', "'\\''");
        let cmd = format!(
            "chmod 644 \"{p}\" 2>/dev/null; printf '%s' '{v}' > \"{p}\"",
            p = path,
            v = safe_val
        );
        Self::run(&cmd).map(|_| ())
    }

    pub fn list_dir(path: &str) -> Vec<String> {
        Self::run(&format!("ls -1 \"{}\" 2>/dev/null", path))
            .unwrap_or_default()
            .lines()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

pub fn is_safe_kernel_path(path: &str) -> bool {
    (path.starts_with("/sys/") || path.starts_with("/proc/"))
        && !path.contains("..")
        && !path.contains(';')
        && !path.contains('\n')
}

// ==========================================
// 2. STRUKTUR DATA SISTEM & PROFIL
// ==========================================
#[derive(Clone, Debug, Default)]
pub struct CpuCluster {
    pub name: String,
    pub path: String,
    pub cur_khz: u64,
    pub min_khz: u64,
    pub max_khz: u64,
    pub available_freqs: Vec<u64>,
    pub governor: String,
    pub available_governors: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct GpuState {
    pub supported: bool,
    pub path: String,
    pub cur_mhz: u64,
    pub max_mhz: u64,
    pub available_freqs_hz: Vec<u64>,
    pub governor: String,
    pub busy_pct: u32,
}

#[derive(Clone, Debug, Default)]
pub struct BatteryState {
    pub level: i32,
    pub status: String,
    pub current_ma: f32,
    pub voltage_mv: i32,
    pub temp_c: f32,
    pub health: String,
    pub charge_toggle_path: Option<String>,
    pub charging_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryIoState {
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub swappiness: i32,
    pub block_dev: Option<String>,
    pub active_scheduler: String,
    pub available_schedulers: Vec<String>,
    pub read_ahead_kb: i32,
}

#[derive(Clone, Debug, Default)]
pub struct MiscState {
    pub kcal_supported: bool,
    pub kcal_sat: i32,
    pub dt2w_path: Option<String>,
    pub dt2w_enabled: bool,
    pub tcp_algo: String,
    pub available_tcp: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub has_root: bool,
    pub kernel_version: String,
    pub cpu_load_pct: f32,
    pub cpu_temp_c: f32,
    pub clusters: Vec<CpuCluster>,
    pub gpu: GpuState,
    pub battery: BatteryState,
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
    pub apply_on_boot: bool,
    pub boot_delay_sec: u32,
    pub tweaks: HashMap<String, String>,
}

// ==========================================
// 3. PEMBACA SENSOR REAL-TIME
// ==========================================
pub struct KernelReader {
    prev_total: u64,
    prev_idle: u64,
}

impl KernelReader {
    pub fn new() -> Self {
        Self { prev_total: 0, prev_idle: 0 }
    }

    pub fn read_snapshot(&mut self) -> SystemSnapshot {
        if !RootShell::has_root() {
            return SystemSnapshot { has_root: false, ..Default::default() };
        }

        let kernel_version = RootShell::read_node("/proc/version")
            .unwrap_or_else(|| "-".into())
            .split('(')
            .next()
            .unwrap_or("-")
            .trim()
            .to_string();

        SystemSnapshot {
            has_root: true,
            kernel_version,
            cpu_load_pct: self.read_cpu_load(),
            cpu_temp_c: read_cpu_temp(),
            clusters: read_clusters(),
            gpu: read_gpu(),
            battery: read_battery(),
            mem_io: read_mem_io(),
            misc: read_misc(),
        }
    }

    fn read_cpu_load(&mut self) -> f32 {
        let content = match RootShell::read_node("/proc/stat") {
            Some(c) => c,
            None => return 0.0,
        };
        let line = match content.lines().find(|l| l.starts_with("cpu ")) {
            Some(l) => l,
            None => return 0.0,
        };
        let nums: Vec<u64> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|v| v.parse().ok())
            .collect();
        if nums.len() < 4 {
            return 0.0;
        }
        let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
        let total: u64 = nums.iter().sum();

        let diff_total = total.saturating_sub(self.prev_total);
        let diff_idle = idle.saturating_sub(self.prev_idle);
        self.prev_total = total;
        self.prev_idle = idle;

        if diff_total == 0 {
            0.0
        } else {
            (((diff_total - diff_idle) as f32 / diff_total as f32) * 100.0).clamp(0.0, 100.0)
        }
    }
}

fn read_cpu_temp() -> f32 {
    let zones = RootShell::list_dir("/sys/class/thermal");
    let mut max_t = 0.0f32;
    for z in zones.into_iter().filter(|z| z.starts_with("thermal_zone")).take(12) {
        let typ = RootShell::read_node(&format!("/sys/class/thermal/{}/type", z))
            .unwrap_or_default()
            .to_lowercase();
        if typ.contains("cpu") || typ.contains("soc") || typ.contains("tsens") || typ.contains("ap") {
            if let Some(raw) = RootShell::read_node(&format!("/sys/class/thermal/{}/temp", z))
                .and_then(|s| s.parse::<f32>().ok())
            {
                let c = if raw > 1000.0 { raw / 1000.0 } else { raw };
                if (10.0..=120.0).contains(&c) && c > max_t {
                    max_t = c;
                }
            }
        }
    }
    max_t
}

fn read_clusters() -> Vec<CpuCluster> {
    let mut policies: Vec<String> = RootShell::list_dir("/sys/devices/system/cpu/cpufreq")
        .into_iter()
        .filter(|p| p.starts_with("policy"))
        .collect();
    policies.sort();

    policies
        .into_iter()
        .filter_map(|p| {
            let path = format!("/sys/devices/system/cpu/cpufreq/{}", p);
            let cur = RootShell::read_node(&format!("{}/scaling_cur_freq", path))?.parse().ok()?;
            let min = RootShell::read_node(&format!("{}/scaling_min_freq", path))
                .and_then(|s| s.parse().ok())
                .unwrap_or(cur);
            let max = RootShell::read_node(&format!("{}/scaling_max_freq", path))
                .and_then(|s| s.parse().ok())
                .unwrap_or(cur);
            let mut freqs: Vec<u64> = RootShell::read_node(&format!("{}/scaling_available_frequencies", path))
                .unwrap_or_default()
                .split_whitespace()
                .filter_map(|v| v.parse().ok())
                .collect();
            freqs.sort();
            if freqs.is_empty() {
                freqs = vec![min, max];
            }
            let gov = RootShell::read_node(&format!("{}/scaling_governor", path))
                .unwrap_or_else(|| "-".into());
            let govs: Vec<String> = RootShell::read_node(&format!("{}/scaling_available_governors", path))
                .unwrap_or_default()
                .split_whitespace()
                .map(|s| s.to_string())
                .collect();

            Some(CpuCluster {
                name: p.to_uppercase(),
                path,
                cur_khz: cur,
                min_khz: min,
                max_khz: max,
                available_freqs: freqs,
                governor: gov,
                available_governors: govs,
            })
        })
        .collect()
}

fn read_gpu() -> GpuState {
    let candidates = [
        "/sys/class/kgsl/kgsl-3d0/devfreq",
        "/sys/class/misc/mali0/device/devfreq",
    ];
    let path = match candidates.iter().find(|p| RootShell::exists(p)) {
        Some(p) => (*p).to_string(),
        None => return GpuState::default(),
    };
    let cur = RootShell::read_node(&format!("{}/cur_freq", path))
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let max = RootShell::read_node(&format!("{}/max_freq", path))
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(cur);
    let mut freqs: Vec<u64> = RootShell::read_node(&format!("{}/available_frequencies", path))
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    freqs.sort();
    let gov = RootShell::read_node(&format!("{}/governor", path)).unwrap_or_else(|| "-".into());
    let busy = RootShell::read_node("/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage")
        .and_then(|s| s.replace('%', "").trim().parse::<u32>().ok())
        .unwrap_or(0);

    GpuState {
        supported: true,
        path,
        cur_mhz: cur / 1_000_000,
        max_mhz: max / 1_000_000,
        available_freqs_hz: freqs,
        governor: gov,
        busy_pct: busy,
    }
}

fn read_battery() -> BatteryState {
    let dir = "/sys/class/power_supply/battery";
    let level = RootShell::read_node(&format!("{}/capacity", dir))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let status = RootShell::read_node(&format!("{}/status", dir)).unwrap_or_else(|| "-".into());
    let raw_cur = RootShell::read_node(&format!("{}/current_now", dir))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.0);
    let current_ma = if raw_cur.abs() > 10_000.0 { raw_cur / 1000.0 } else { raw_cur };
    let raw_v = RootShell::read_node(&format!("{}/voltage_now", dir))
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let voltage_mv = if raw_v > 10_000 { (raw_v / 1000) as i32 } else { raw_v as i32 };
    let raw_t = RootShell::read_node(&format!("{}/temp", dir))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.0);
    let temp_c = if raw_t > 100.0 { raw_t / 10.0 } else { raw_t };
    let health = RootShell::read_node(&format!("{}/health", dir)).unwrap_or_else(|| "-".into());

    let toggles = [
        "/sys/class/power_supply/battery/input_suspend",
        "/sys/class/power_supply/battery/battery_charging_enabled",
        "/sys/class/power_supply/battery/charging_enabled",
    ];
    let charge_toggle_path = toggles.iter().find(|p| RootShell::exists(p)).map(|s| (*s).to_string());
    let charging_enabled = if let Some(ref p) = charge_toggle_path {
        let v = RootShell::read_node(p).and_then(|s| s.parse::<i32>().ok()).unwrap_or(1);
        if p.contains("suspend") { v == 0 } else { v == 1 }
    } else {
        true
    };

    BatteryState {
        level,
        status,
        current_ma,
        voltage_mv,
        temp_c,
        health,
        charge_toggle_path,
        charging_enabled,
    }
}

fn read_mem_io() -> MemoryIoState {
    let mut mem_total = 0u64;
    let mut mem_avail = 0u64;
    if let Some(info) = RootShell::read_node("/proc/meminfo") {
        for line in info.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                if parts[0] == "MemTotal:" {
                    mem_total = parts[1].parse().unwrap_or(0) / 1024;
                } else if parts[0] == "MemAvailable:" {
                    mem_avail = parts[1].parse().unwrap_or(0) / 1024;
                }
            }
        }
    }
    let swappiness = RootShell::read_node("/proc/sys/vm/swappiness")
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);

    let block_candidates = ["/sys/block/sda", "/sys/block/mmcblk0"];
    let block_dev = block_candidates
        .iter()
        .find(|d| RootShell::exists(&format!("{}/queue/scheduler", d)))
        .map(|s| (*s).to_string());

    let mut active_sched = "-".to_string();
    let mut avail_scheds = Vec::new();
    let mut read_ahead = 128;

    if let Some(ref dev) = block_dev {
        if let Some(raw) = RootShell::read_node(&format!("{}/queue/scheduler", dev)) {
            for tok in raw.split_whitespace() {
                if tok.starts_with('[') && tok.ends_with(']') {
                    let clean = tok.trim_matches(|c| c == '[' || c == ']').to_string();
                    active_sched = clean.clone();
                    avail_scheds.push(clean);
                } else {
                    avail_scheds.push(tok.to_string());
                }
            }
        }
        read_ahead = RootShell::read_node(&format!("{}/queue/read_ahead_kb", dev))
            .and_then(|s| s.parse().ok())
            .unwrap_or(128);
    }

    MemoryIoState {
        ram_used_mb: mem_total.saturating_sub(mem_avail),
        ram_total_mb: mem_total,
        swappiness,
        block_dev,
        active_scheduler: active_sched,
        available_schedulers: avail_scheds,
        read_ahead_kb: read_ahead,
    }
}

fn read_misc() -> MiscState {
    let kcal_supported = RootShell::exists("/sys/devices/platform/kcal_ctrl.0/kcal_sat");
    let kcal_sat = if kcal_supported {
        RootShell::read_node("/sys/devices/platform/kcal_ctrl.0/kcal_sat")
            .and_then(|s| s.parse().ok())
            .unwrap_or(255)
    } else {
        255
    };
    let dt2w_candidates = [
        "/sys/touchpanel/double_tap",
        "/sys/android_touch/doubletap2wake",
        "/proc/touchpanel/double_tap_enable",
    ];
    let dt2w_path = dt2w_candidates.iter().find(|p| RootShell::exists(p)).map(|s| (*s).to_string());
    let dt2w_enabled = dt2w_path
        .as_ref()
        .and_then(|p| RootShell::read_node(p))
        .map(|v| v == "1")
        .unwrap_or(false);

    let tcp_algo = RootShell::read_node("/proc/sys/net/ipv4/tcp_congestion_control")
        .unwrap_or_else(|| "-".into());
    let available_tcp: Vec<String> = RootShell::read_node("/proc/sys/net/ipv4/tcp_available_congestion_control")
        .unwrap_or_default()
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    MiscState {
        kcal_supported,
        kcal_sat,
        dt2w_path,
        dt2w_enabled,
        tcp_algo,
        available_tcp,
    }
}

// ==========================================
// 4. AKSI TWEAK, PROFIL, BOOT, FLASHER & JSON
// ==========================================
pub fn apply_profile(profile: PerfProfile, snap: &SystemSnapshot, saved: &mut HashMap<String, String>) -> String {
    let mut ok_count = 0;
    for c in &snap.clusters {
        if c.available_freqs.is_empty() { continue; }
        let idx = match profile {
            PerfProfile::Battery => (c.available_freqs.len() as f32 * 0.55) as usize,
            PerfProfile::Balanced => (c.available_freqs.len() as f32 * 0.85) as usize,
            PerfProfile::Performance | PerfProfile::Gaming => c.available_freqs.len() - 1,
        }.min(c.available_freqs.len() - 1);

        let freq_path = format!("{}/scaling_max_freq", c.path);
        let freq_val = c.available_freqs[idx].to_string();
        if RootShell::write_node(&freq_path, &freq_val).is_ok() {
            saved.insert(freq_path, freq_val);
            ok_count += 1;
        }

        let preferred_govs: &[&str] = match profile {
            PerfProfile::Battery => &["powersave", "schedutil", "conservative"],
            PerfProfile::Balanced => &["schedutil", "interactive"],
            PerfProfile::Performance | PerfProfile::Gaming => &["performance", "schedutil"],
        };
        if let Some(gov) = preferred_govs.iter().find(|g| c.available_governors.iter().any(|a| a == **g)) {
            let gov_path = format!("{}/scaling_governor", c.path);
            if RootShell::write_node(&gov_path, gov).is_ok() {
                saved.insert(gov_path, (*gov).to_string());
            }
        }
    }
    if snap.gpu.supported && !snap.gpu.available_freqs_hz.is_empty() {
        let g_idx = match profile {
            PerfProfile::Battery => 0,
            PerfProfile::Balanced => snap.gpu.available_freqs_hz.len() / 2,
            PerfProfile::Performance | PerfProfile::Gaming => snap.gpu.available_freqs_hz.len() - 1,
        };
        let gpu_path = format!("{}/max_freq", snap.gpu.path);
        let gpu_val = snap.gpu.available_freqs_hz[g_idx].to_string();
        if RootShell::write_node(&gpu_path, &gpu_val).is_ok() {
            saved.insert(gpu_path, gpu_val);
        }
    }
    format!("Profil diterapkan ({} cluster diperbarui).", ok_count)
}

/// Apply on Boot langsung lewat Magisk / KernelSU / APatch (/data/adb/service.d/)
pub fn sync_boot_script(enabled: bool, delay_sec: u32, tweaks: &HashMap<String, String>) -> Result<String, String> {
    let script_path = "/data/adb/service.d/kernelpulse_boot.sh";
    if !enabled {
        let _ = RootShell::run(&format!("rm -f \"{}\"", script_path));
        return Ok("Apply on Boot dimatikan & script boot dihapus.".into());
    }

    let mut body = format!(
        "#!/system/bin/sh\n# KernelPulse Rust Auto-Boot (Delay anti-bootloop)\nsleep {}\n",
        delay_sec.clamp(15, 120)
    );
    for (path, val) in tweaks {
        if is_safe_kernel_path(path) {
            let safe_v = val.replace('\'', "'\\''");
            body.push_str(&format!(
                "[ -e \"{p}\" ] && chmod 644 \"{p}\" 2>/dev/null && printf '%s' '{v}' > \"{p}\"\n",
                p = path,
                v = safe_v
            ));
        }
    }

    let cmd = format!(
        "mkdir -p /data/adb/service.d && cat << 'EOF_KP' > \"{p}\"\n{b}EOF_KP\nchmod 755 \"{p}\"",
        p = script_path,
        b = body
    );
    RootShell::run(&cmd)?;
    Ok(format!("Apply on Boot aktif ({} tweak, delay {} dtk).", tweaks.len(), delay_sec))
}

pub fn export_profile_json(path: &str, profile: &SavedProfileJson) -> Result<String, String> {
    let json = serde_json::to_string_pretty(profile).map_err(|e| e.to_string())?;
    let cmd = format!("cat << 'EOF_JSON' > \"{}\"\n{}\nEOF_JSON", path, json);
    RootShell::run(&cmd)?;
    Ok(format!("Profil diekspor ke {}", path))
}

pub fn import_profile_json(path: &str, apply_now: bool) -> Result<(SavedProfileJson, String), String> {
    let raw = RootShell::run(&format!("cat \"{}\"", path))?;
    let parsed: SavedProfileJson = serde_json::from_str(&raw).map_err(|e| format!("JSON tidak valid: {}", e))?;
    let mut applied = 0;
    if apply_now {
        for (k, v) in &parsed.tweaks {
            if RootShell::write_node(k, v).is_ok() {
                applied += 1;
            }
        }
    }
    let msg = format!("Import sukses: {} tweak dimuat ({} diterapkan).", parsed.tweaks.len(), applied);
    Ok((parsed, msg))
}

pub fn backup_boot_partition() -> Result<String, String> {
    let candidates = [
        "/dev/block/by-name/boot",
        "/dev/block/by-name/boot_a",
        "/dev/block/bootdevice/by-name/boot",
    ];
    let src = candidates
        .iter()
        .find(|p| RootShell::exists(p))
        .ok_or("Partisi boot tidak ditemukan.")?;
    let dest = "/sdcard/Download/kernelpulse_boot_backup.img";
    RootShell::run(&format!("dd if=\"{}\" of=\"{}\" bs=4096", src, dest))?;
    let sha = RootShell::run(&format!("sha256sum \"{}\"", dest)).unwrap_or_default();
    Ok(format!("Backup selesai: {}\n{}", dest, sha))
}

pub fn flash_anykernel_zip(zip_path: &str) -> Result<String, String> {
    let safe = zip_path.replace('"', "\\\"");
    let script = format!(
        r#"
        set -e
        [ -f "{p}" ] || {{ echo "File ZIP tidak ditemukan"; exit 1; }}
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
    RootShell::run(&script)
}
