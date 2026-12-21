use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[derive(Clone, Debug)]
pub struct ShellResult {
    pub stdout: String,
    pub exit_code: i32,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

pub struct RootShell {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    pub is_rooted: bool,
    pub provider: String,
    seq: u64,
}

impl RootShell {
    pub fn new() -> Self {
        let mut s = Self {
            child: None,
            stdin: None,
            stdout: None,
            is_rooted: false,
            provider: "No Root".to_string(),
            seq: 0,
        };
        s.init();
        s
    }

    pub fn reinit(&mut self) {
        self.init();
    }

    pub fn init(&mut self) {
        self.close();
        if self.spawn_shell("su") {
            let check = self.exec_inner("id -u; su -v 2>/dev/null || echo su");
            let mut lines = check.stdout.lines();
            let uid = lines.next().unwrap_or("").trim();
            let ver = lines.next().unwrap_or("su").trim();
            if uid == "0" {
                self.is_rooted = true;
                self.provider = if ver.is_empty() {
                    "Root (su)".to_string()
                } else {
                    ver.chars().take(24).collect()
                };
                return;
            }
            self.close();
        }
        // Fallback to non-root shell (read-only mode)
        self.is_rooted = false;
        self.provider = "Read-Only (No Root)".to_string();
        let _ = self.spawn_shell("sh");
    }

    fn spawn_shell(&mut self, bin: &str) -> bool {
        let spawned = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => {
                let stdin = child.stdin.take();
                let stdout = child.stdout.take().map(BufReader::new);
                if stdin.is_some() && stdout.is_some() {
                    self.child = Some(child);
                    self.stdin = stdin;
                    self.stdout = stdout;
                    true
                } else {
                    let _ = child.kill();
                    false
                }
            }
            Err(_) => false,
        }
    }

    fn close(&mut self) {
        self.stdin = None;
        self.stdout = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn exec_inner(&mut self, cmd: &str) -> ShellResult {
        self.seq = self.seq.wrapping_add(1);
        let marker = format!("__KP_END_{}__:", self.seq);

        let write_ok = if let Some(ref mut stdin) = self.stdin {
            // Use builtin `echo` instead of external `printf` to avoid fork+exec overhead on Android mksh
            let full = format!("{}\n_kp_rc=$?\necho ''\necho \"{}$_kp_rc\"\n", cmd, marker);
            stdin.write_all(full.as_bytes()).is_ok() && stdin.flush().is_ok()
        } else {
            false
        };

        if !write_ok {
            return ShellResult {
                stdout: String::new(),
                exit_code: -1,
            };
        }

        let mut out = String::new();
        let mut exit_code: i32 = -1;

        if let Some(ref mut reader) = self.stdout {
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Some(pos) = line.find(&marker) {
                            if pos > 0 {
                                out.push_str(&line[..pos]);
                            }
                            let code_part = &line[pos + marker.len()..];
                            exit_code = code_part.trim().parse::<i32>().unwrap_or(1);
                            break;
                        } else {
                            out.push_str(&line);
                        }
                    }
                    Err(_) => break,
                }
            }
        }

        ShellResult {
            stdout: out.trim_end_matches(&['\n', '\r'][..]).to_string(),
            exit_code,
        }
    }

    pub fn exec(&mut self, cmd: &str) -> ShellResult {
        if self.stdin.is_none() {
            self.init();
        }
        let res = self.exec_inner(cmd);
        if res.exit_code == -1 && res.stdout.is_empty() {
            // Attempt one clean respawn if shell pipe broke
            self.init();
            return self.exec_inner(cmd);
        }
        res
    }

    pub fn exec_with_stderr(&mut self, cmd: &str) -> ShellResult {
        let wrapped = format!("({}) 2>&1", cmd);
        self.exec(&wrapped)
    }

    pub fn read_file(&mut self, path: &str) -> Option<String> {
        let esc = shell_escape(path);
        let res = self.exec(&format!("cat {} 2>/dev/null", esc));
        if res.exit_code == 0 {
            Some(res.stdout.trim().to_string())
        } else {
            None
        }
    }

    pub fn write_file(&mut self, path: &str, value: &str) -> bool {
        if !self.is_rooted {
            return false;
        }
        let p_esc = shell_escape(path);
        let v_esc = shell_escape(value);
        // Zero-fork fast path; only forks chmod if initial sysfs write fails
        let cmd = format!(
            "echo {v} > {p} 2>/dev/null || (chmod 644 {p} 2>/dev/null && echo {v} > {p} 2>/dev/null)",
            p = p_esc,
            v = v_esc
        );
        self.exec(&cmd).exit_code == 0
    }

    pub fn list_dir(&mut self, dir: &str) -> Result<Vec<FileEntry>, String> {
        let clean_dir = if dir.is_empty() { "/" } else { dir };
        let esc = shell_escape(clean_dir);
        // Zero-fork directory listing + single batched `stat` for all regular files
        let cmd = format!(
            "cd {d} 2>/dev/null || exit 2\n\
             set --\n\
             for f in *; do\n\
               [ \"$f\" = '*' ] && [ ! -e \"$f\" ] && continue\n\
               if [ -d \"$f\" ]; then\n\
                 echo \"D|0|$f\"\n\
               elif [ -f \"$f\" ]; then\n\
                 set -- \"$@\" \"$f\"\n\
               fi\n\
             done\n\
             if [ \"$#\" -gt 0 ]; then\n\
               stat -c 'F|%s|%n' \"$@\" 2>/dev/null || for f in \"$@\"; do echo \"F|0|$f\"; done\n\
             fi",
            d = esc
        );
        let res = self.exec(&cmd);
        if res.exit_code == 2 {
            return Err(format!("Tidak bisa membuka folder: {}", clean_dir));
        }

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let base = clean_dir.trim_end_matches('/');

        for line in res.stdout.lines() {
            let mut parts = line.splitn(3, '|');
            let kind = match parts.next() {
                Some(k) => k,
                None => continue,
            };
            let size_bytes = parts
                .next()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);
            let name = match parts.next() {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => continue,
            };
            let full_path = if base.is_empty() {
                format!("/{}", name)
            } else {
                format!("{}/{}", base, name)
            };

            let entry = FileEntry {
                name,
                path: full_path,
                is_dir: kind == "D",
                size_bytes,
            };
            if entry.is_dir {
                dirs.push(entry);
            } else {
                files.push(entry);
            }
        }

        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        dirs.extend(files);
        Ok(dirs)
    }
}

impl Drop for RootShell {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn shell_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}
