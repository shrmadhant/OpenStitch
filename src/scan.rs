//! Scanner integration using system scanning programs.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SCAN_TIMEOUT: Duration = Duration::from_secs(180);

const GUI_TOOLS: [(&str, &str); 4] = [
    ("skanpage", "Skanpage"),
    ("simple-scan", "Simple Scan"),
    ("xsane", "XSane"),
    ("skanlite", "Skanlite"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanTool {
    Cli(PathBuf),
    Gui(PathBuf, &'static str),
}

/// Find a scanner program in `PATH`: `scanimage` first, then desktop scanning programs.
pub fn find_tool() -> Option<ScanTool> {
    let path_var = std::env::var_os("PATH")?;
    find_tool_in_path(&path_var)
}

fn find_tool_in_path(path_var: &OsStr) -> Option<ScanTool> {
    if let Some(p) = find_in_path(path_var, "scanimage") {
        return Some(ScanTool::Cli(p));
    }
    for (bin, label) in GUI_TOOLS {
        if let Some(p) = find_in_path(path_var, bin) {
            return Some(ScanTool::Gui(p, label));
        }
    }
    None
}

fn find_in_path(path_var: &OsStr, name: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let cand = dir.join(name);
        if is_executable(&cand) {
            return Some(cand);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Run `scanimage --format=png --resolution <dpi> -o <out>` (blocking, up to 180 s).
pub fn scan_to_png(tool: &Path, out: &Path, dpi: u32) -> Result<(), String> {
    let _ = std::fs::remove_file(out);
    let mut child = Command::new(tool)
        .arg("--format=png")
        .arg("--resolution")
        .arg(dpi.max(1).to_string())
        .arg("-o")
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("O scanner não respondeu: não foi possível iniciar o programa ({e})."))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let t_out = std::thread::spawn(move || stdout.map(drain_stream).unwrap_or_default());
    let t_err = std::thread::spawn(move || stderr.map(drain_stream).unwrap_or_default());

    let start = Instant::now();
    let mut status = None;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                status = Some(st);
                break;
            }
            Ok(None) => {
                if start.elapsed() >= SCAN_TIMEOUT {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = t_out.join();
                let _ = t_err.join();
                return Err(format!("O scanner não respondeu: {e}"));
            }
        }
    }

    let out_bytes = t_out.join().unwrap_or_default();
    let err_bytes = t_err.join().unwrap_or_default();
    let detail = pick_message(&err_bytes, &out_bytes);

    if timed_out {
        return Err(if detail.is_empty() {
            "O scanner não respondeu: tempo limite de 180 segundos esgotado.".into()
        } else {
            format!("O scanner não respondeu (tempo limite esgotado): {detail}")
        });
    }

    let ok_status = status.map(|s| s.success()).unwrap_or(false);
    let has_output = std::fs::metadata(out).map(|m| m.len() > 0).unwrap_or(false);
    if !ok_status || !has_output {
        return Err(if detail.is_empty() {
            "O scanner não respondeu: nenhum scanner encontrado ou a imagem veio vazia.".into()
        } else {
            format!("O scanner não respondeu: {detail}")
        });
    }

    Ok(())
}

/// Launch a desktop scanning program without waiting for it to exit.
pub fn open_gui(tool: &Path) -> Result<(), String> {
    Command::new(tool)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("não foi possível abrir o programa de digitalização: {e}"))
}

fn drain_stream(mut r: impl Read) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        if out.len() < 65_536 {
            let keep = n.min(65_536 - out.len());
            out.extend_from_slice(&buf[..keep]);
        }
    }
    out
}

fn pick_message(stderr: &[u8], stdout: &[u8]) -> String {
    let err = last_lines(stderr, 4);
    if !err.is_empty() {
        err
    } else {
        last_lines(stdout, 4)
    }
}

fn last_lines(bytes: &[u8], max_lines: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openstitch-scan-{tag}-{}-{nanos}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_file(path: &Path, executable: bool) {
        fs::write(path, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        let _ = executable;
    }

    #[test]
    fn find_tool_prefers_scanimage_and_checks_executable_bit() {
        let root = temp_dir("path");
        let dir1 = root.join("bin1");
        let dir2 = root.join("bin2");
        fs::create_dir_all(&dir1).unwrap();
        fs::create_dir_all(&dir2).unwrap();

        let empty_path = std::env::join_paths([&dir1, &dir2]).unwrap();
        assert_eq!(find_tool_in_path(&empty_path), None);

        // non-executable scanimage should be skipped on Unix
        make_file(&dir1.join("scanimage"), false);
        #[cfg(unix)]
        assert_eq!(find_tool_in_path(&empty_path), None);

        // GUI fallback in priority order: simple-scan beats xsane
        make_file(&dir1.join("xsane"), true);
        make_file(&dir2.join("simple-scan"), true);
        let path_var = std::env::join_paths([&dir1, &dir2]).unwrap();
        assert_eq!(
            find_tool_in_path(&path_var),
            Some(ScanTool::Gui(dir2.join("simple-scan"), "Simple Scan"))
        );

        // executable scanimage even in a later PATH directory wins over GUI tools
        make_file(&dir2.join("scanimage"), true);
        assert_eq!(
            find_tool_in_path(&path_var),
            Some(ScanTool::Cli(dir2.join("scanimage")))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn last_lines_keeps_tail_non_empty() {
        let raw = b"\nlinha 1\n\nlinha 2\nlinha 3\nlinha 4\nlinha 5\n  \n";
        assert_eq!(last_lines(raw, 2), "linha 4 | linha 5");
    }
}
