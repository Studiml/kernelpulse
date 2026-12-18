use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

const END_MARKER: &str = "__KP_CMD_END__:";
const ITEM_MARKER: &str = "__KP_ITEM__:";

struct SuSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl SuSession {
    fn spawn() -> Result<Self, String> {
        let mut child = Command::new("su")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Gagal membuka sesi su: {}", e))?;

        let stdin = child.stdin.take().ok_or("Tidak ada stdin su")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("Tidak ada stdout su")?);

        Ok(Self {
            child,
            stdin,
            stdout,
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn run(&mut self, cmd: &str) -> Result<String, String> {
        let wrapped = format!("( {} ) 2>&1\necho \"{}{}\"\n", cmd, END_MARKER, "$?");
        self.stdin
            .write_all(wrapped.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("Pipe su terputus: {}", e))?;

        let mut output = String::new();
        let mut line = String::new();
        let mut exit_code: i32 = 0;

        loop {
            line.clear();
            let n = self
                .stdout
                .read_line(&mut line)
                .map_err(|e| format!("Gagal membaca stdout su: {}", e))?;
            if n == 0 {
                return Err("Sesi su ditutup oleh sistem".into());
            }
            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
            if let Some(code_str) = trimmed.strip_prefix(END_MARKER) {
                exit_code = code_str.trim().parse().unwrap_or(1);
                break;
            }
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(trimmed);
        }

        if exit_code == 0 {
            Ok(output)
        } else {
            Err(if output.is_empty() {
                format!("Exit code {}", exit_code)
            } else {
                output
            })
        }
    }
}

static SESSION: OnceLock<Mutex<Option<SuSession>>> = OnceLock::new();

pub struct RootShell;

impl RootShell {
    /// Menjalankan perintah cepat melalui 1 sesi root persisten (tanpa spawn `su` berulang)
    pub fn fast_run(cmd: &str) -> Result<String, String> {
        let mutex = SESSION.get_or_init(|| Mutex::new(None));
        let mut guard = mutex.lock().map_err(|_| "Lock root shell rusak".to_string())?;

        let needs_spawn = match guard.as_mut() {
            Some(s) => !s.is_alive(),
            None => true,
        };
        if needs_spawn {
            *guard = Some(SuSession::spawn()?);
        }

        let res = guard.as_mut().unwrap().run(cmd);
        if res.is_err() {
            let dead = guard.as_mut().map(|s| !s.is_alive()).unwrap_or(false);
            if dead {
                *guard = None;
            }
        }
        res
    }

    /// Menjalankan perintah berat atau script bebas secara terisolasi agar tidak memblokir sensor
    pub fn exec_isolated(cmd: &str) -> Result<String, String> {
        let out = Command::new("su")
            .arg("-c")
            .arg(cmd)
            .output()
            .map_err(|e| format!("Gagal memanggil su: {}", e))?;

        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if out.status.success() {
            if stderr.is_empty() {
                Ok(stdout)
            } else if stdout.is_empty() {
                Ok(stderr)
            } else {
                Ok(format!("{}\n{}", stdout, stderr))
            }
        } else {
            Err(if stderr.is_empty() { stdout } else { stderr })
        }
    }

    pub fn has_root() -> bool {
        Self::fast_run("id")
            .map(|s| s.contains("uid=0"))
            .unwrap_or(false)
    }

    pub fn exists(path: &str) -> bool {
        let safe = path.replace('"', "\\\"");
        Self::fast_run(&format!("[ -e \"{}\" ] && echo 1 || echo 0", safe))
            .map(|s| s.trim() == "1")
            .unwrap_or(false)
    }

    pub fn read_node(path: &str) -> Option<String> {
        let safe = path.replace('"', "\\\"");
        Self::fast_run(&format!("cat \"{}\" 2>/dev/null", safe))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Membaca banyak file sysfs/procfs dalam 1 kali perintah shell (sangat cepat)
    pub fn read_batch(paths: &[String]) -> HashMap<String, String> {
        let mut map = HashMap::new();
        if paths.is_empty() {
            return map;
        }
        let mut script = String::new();
        for p in paths {
            let safe = p.replace('"', "\\\"");
            script.push_str(&format!(
                "echo \"{m}{p}\"; [ -r \"{p}\" ] && cat \"{p}\" 2>/dev/null\n",
                m = ITEM_MARKER,
                p = safe
            ));
        }
        let raw = match Self::fast_run(&script) {
            Ok(r) => r,
            Err(_) => return map,
        };

        let mut current_key: Option<String> = None;
        let mut current_val = String::new();

        for line in raw.lines() {
            if let Some(key) = line.strip_prefix(ITEM_MARKER) {
                if let Some(prev) = current_key.take() {
                    let v = current_val.trim().to_string();
                    if !v.is_empty() {
                        map.insert(prev, v);
                    }
                }
                current_key = Some(key.to_string());
                current_val.clear();
            } else if current_key.is_some() {
                if !current_val.is_empty() {
                    current_val.push('\n');
                }
                current_val.push_str(line);
            }
        }
        if let Some(prev) = current_key {
            let v = current_val.trim().to_string();
            if !v.is_empty() {
                map.insert(prev, v);
            }
        }
        map
    }

    pub fn write_node(path: &str, value: &str) -> Result<(), String> {
        if !is_safe_kernel_path(path) {
            return Err("Path ditolak: harus berada di dalam /sys/ atau /proc/.".into());
        }
        let safe_p = path.replace('"', "\\\"");
        let safe_v = value.replace('\'', "'\\''");
        let cmd = format!(
            "if [ -e \"{p}\" ]; then chmod 644 \"{p}\" 2>/dev/null; printf '%s' '{v}' > \"{p}\"; else exit 1; fi",
            p = safe_p,
            v = safe_v
        );
        Self::fast_run(&cmd).map(|_| ())
    }

    pub fn list_dir(path: &str) -> Vec<String> {
        let safe = path.replace('"', "\\\"");
        Self::fast_run(&format!("ls -1 \"{}\" 2>/dev/null", safe))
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
        && !path.contains('`')
}
