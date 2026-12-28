//! Recovery copies saved periodically, separate from the person's own files.

use crate::doc::Project;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Auto-save interval limits and default, in minutes.
pub const EVERY_RANGE: (u32, u32) = (1, 60);
pub const EVERY_DEFAULT: u32 = 5;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Copy {
    pub nome: String,
    pub caminho: Option<PathBuf>,
    /// unix seconds
    pub salvo_em: u64,
    pub projeto: Project,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub copy: Copy,
}

/// `$XDG_STATE_HOME/openstitch/recuperacao`, or `~/.local/state/openstitch/recuperacao`.
pub fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))?;
    Some(base.join("openstitch").join("recuperacao"))
}

/// Write `<pid>.json` atomically inside `dir` (folder 0700, file 0600).
pub fn write(dir: &Path, pid: u32, c: &Copy) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("não foi possível criar {}: {e}", dir.display()))?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("não foi possível ajustar permissões de {}: {e}", dir.display()))?;
    }
    let data = serde_json::to_vec(c).map_err(|e| format!("não foi possível serializar cópia: {e}"))?;
    let tmp = dir.join(format!(".{pid}.tmp"));
    let dst = dir.join(format!("{pid}.json"));
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("não foi possível gravar {}: {e}", tmp.display()))?;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        if let Err(e) = f.write_all(&data) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("não foi possível gravar {}: {e}", tmp.display()));
        }
        let _ = f.sync_all();
    }
    std::fs::rename(&tmp, &dst).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("não foi possível concluir {}: {e}", dst.display())
    })?;
    Ok(dst)
}

/// Remove only this process's `<pid>.json`, ignoring errors.
pub fn remove(dir: &Path, pid: u32) {
    let _ = std::fs::remove_file(dir.join(format!("{pid}.json")));
}

fn is_digits_json(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".json"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn pid_from_name(path: &Path) -> Option<u32> {
    if !is_digits_json(path) {
        return None;
    }
    let stem = path.file_name()?.to_str()?.strip_suffix(".json")?;
    stem.parse::<u32>().ok()
}

/// Valid recovery copies left by processes no longer alive (or by `me` from an
/// earlier run), newest first. Unreadable files are skipped and never removed.
pub fn left_behind(dir: &Path, me: u32, alive: impl Fn(u32) -> bool) -> Vec<Found> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(pid) = pid_from_name(&path) else { continue };
        if pid != me && alive(pid) {
            continue;
        }
        let Ok(data) = std::fs::read(&path) else { continue };
        let Ok(copy) = serde_json::from_slice::<Copy>(&data) else { continue };
        out.push(Found { path, copy });
    }
    out.sort_by(|a, b| b.copy.salvo_em.cmp(&a.copy.salvo_em).then_with(|| a.path.cmp(&b.path)));
    out
}

/// Whether `pid` is a running OpenStitch process.
pub fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|s| s.trim().starts_with("openstitch"))
        .unwrap_or(false)
}

/// Remove a recovery file, only when its name is digits + ".json".
pub fn discard(f: &Found) {
    if is_digits_json(&f.path) {
        let _ = std::fs::remove_file(&f.path);
    }
}

/// Human-readable elapsed time in Brazilian Portuguese.
pub fn ago(now: u64, then: u64) -> String {
    let diff = now.saturating_sub(then);
    if diff < 60 {
        return "agora há pouco".into();
    }
    if diff < 3600 {
        let m = diff / 60;
        return if m == 1 { "há 1 minuto".into() } else { format!("há {m} minutos") };
    }
    if diff < 86400 {
        let h = diff / 3600;
        return if h == 1 { "há 1 hora".into() } else { format!("há {h} horas") };
    }
    let d = diff / 86400;
    if d == 1 { "há 1 dia".into() } else { format!("há {d} dias") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Hoop, RulerGuides, Trims};
    use std::os::unix::fs::PermissionsExt;

    fn sample_copy(name: &str, ts: u64) -> Copy {
        Copy {
            nome: name.into(),
            caminho: Some(PathBuf::from(format!("/tmp/{name}.bordado"))),
            salvo_em: ts,
            projeto: Project {
                format: "bordado-1".into(),
                hoop: Hoop { w: 130.0, h: 180.0 },
                items: Vec::new(),
                guias: RulerGuides::default(),
                cortes: Trims::default(),
                linhas: std::collections::BTreeMap::new(),
                tecido: crate::doc::Tecido::default(),
            },
        }
    }

    fn test_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("openstitch-autosave-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn write_left_behind_discard_and_remove() {
        let d = test_dir("main");
        let p1 = write(&d, 1001, &sample_copy("antigo", 1000)).unwrap();
        let p2 = write(&d, 1002, &sample_copy("novo", 2000)).unwrap();
        let p3 = write(&d, 1003, &sample_copy("vivo", 3000)).unwrap();
        let p4 = write(&d, 1004, &sample_copy("eu", 1500)).unwrap();

        // permissions: dir 0700, files 0600
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(&p1).unwrap().permissions().mode() & 0o777, 0o600);

        // unreadable/invalid files are skipped and never removed
        let broken = d.join("1005.json");
        std::fs::write(&broken, b"{not valid json").unwrap();
        let other = d.join("notas.json");
        std::fs::write(&other, b"{}").unwrap();

        // 1003 is alive; 1004 is `me` (included even if alive returns true for it)
        let found = left_behind(&d, 1004, |pid| pid == 1003 || pid == 1004);
        let names: Vec<&str> = found.iter().map(|f| f.copy.nome.as_str()).collect();
        assert_eq!(names, vec!["novo", "eu", "antigo"]);
        assert!(broken.exists(), "corrupt file must never be removed");
        assert!(p3.exists());

        // discard deletes digits.json, refuses anything else
        discard(&found[0]);
        assert!(!p2.exists());
        let fake = Found { path: other.clone(), copy: sample_copy("x", 1) };
        discard(&fake);
        assert!(other.exists(), "non-digit file must not be removed by discard");

        // remove deletes only <pid>.json
        remove(&d, 1001);
        assert!(!p1.exists());
        assert!(p4.exists());
        remove(&d, 9999); // missing file does not panic

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ago_formats_portuguese_units() {
        assert_eq!(ago(100, 100), "agora há pouco");
        assert_eq!(ago(100, 150), "agora há pouco");
        assert_eq!(ago(159, 100), "agora há pouco");
        assert_eq!(ago(160, 100), "há 1 minuto");
        assert_eq!(ago(400, 100), "há 5 minutos");
        assert_eq!(ago(3700, 100), "há 1 hora");
        assert_eq!(ago(7300, 100), "há 2 horas");
        assert_eq!(ago(86500, 100), "há 1 dia");
        assert_eq!(ago(259300, 100), "há 3 dias");
    }

    #[test]
    fn alive_nonexistent_pid_is_false() {
        assert!(!alive(u32::MAX));
    }
}
