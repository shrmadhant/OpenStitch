//! Batch conversion of embroidery files in a folder.

use crate::formats::{self, DstOpts, Format};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct BatchItem {
    pub source: PathBuf,
    pub output: Option<PathBuf>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BatchReport {
    pub folder: PathBuf,
    pub items: Vec<BatchItem>,
}

impl BatchReport {
    pub fn done(&self) -> usize {
        self.items.iter().filter(|it| it.output.is_some()).count()
    }

    pub fn failed(&self) -> usize {
        self.items.iter().filter(|it| it.error.is_some()).count()
    }

    pub fn summary(&self) -> String {
        let done = self.done();
        let failed = self.failed();
        let label = self.target_label();
        let head = match (done == 1, label.is_empty()) {
            (true, false) => format!("1 arquivo convertido para {label} em {}", self.folder.display()),
            (true, true) => format!("1 arquivo convertido em {}", self.folder.display()),
            (false, false) => {
                format!("{done} arquivos convertidos para {label} em {}", self.folder.display())
            }
            (false, true) => format!("{done} arquivos convertidos em {}", self.folder.display()),
        };
        match failed {
            0 => format!("{head}."),
            1 => format!("{head}; 1 não convertido."),
            n => format!("{head}; {n} não convertidos."),
        }
    }

    fn target_label(&self) -> String {
        if let Some(ext) = self
            .items
            .iter()
            .filter_map(|it| it.output.as_ref()?.extension()?.to_str())
            .next()
        {
            if let Some(fmt) = Format::from_ext(ext) {
                return fmt.label().to_string();
            }
            return ext.to_ascii_uppercase();
        }
        if let Some(name) = self.folder.file_name().and_then(|s| s.to_str()) {
            if let Some(rest) = name.strip_prefix("convertidos-") {
                if let Some(fmt) = Format::from_ext(rest) {
                    return fmt.label().to_string();
                }
                if !rest.is_empty() {
                    return rest.to_ascii_uppercase();
                }
            }
        }
        String::new()
    }
}

/// Files directly in `dir` (not subfolders) whose extension `Format::from_ext` knows,
/// sorted by file name.
pub fn embroidery_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let known = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Format::from_ext)
            .is_some();
        if known {
            files.push(path);
        }
    }
    files.sort_by(|a, b| {
        let na = a
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let nb = b
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        na.cmp(&nb).then_with(|| a.file_name().cmp(&b.file_name()))
    });
    files
}

/// Convert all embroidery files directly inside `dir` to `to`, saving results
/// into `dir/convertidos-<ext>` without overwriting existing files.
pub fn convert_folder(dir: &Path, to: Format, dst: &DstOpts) -> Result<BatchReport, String> {
    if !dir.is_dir() {
        return Err(format!("pasta não encontrada: {}", dir.display()));
    }
    if !to.can_write() {
        return Err(format!("o formato {} é somente leitura", to.label()));
    }
    let files = embroidery_files(dir);
    if files.is_empty() {
        return Err("nenhum arquivo de bordado encontrado na pasta".into());
    }

    let out_dir = dir.join(format!("convertidos-{}", to.ext()));
    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("não foi possível criar a pasta de saída: {e}"))?;

    let mut items = Vec::with_capacity(files.len());
    for source in files {
        let item = convert_one(&source, &out_dir, to, dst);
        items.push(item);
    }

    Ok(BatchReport { folder: out_dir, items })
}

fn convert_one(source: &Path, out_dir: &Path, to: Format, dst: &DstOpts) -> BatchItem {
    let Some(in_fmt) = source
        .extension()
        .and_then(|e| e.to_str())
        .and_then(Format::from_ext)
    else {
        return BatchItem {
            source: source.to_path_buf(),
            output: None,
            error: Some("formato de arquivo não reconhecido".into()),
        };
    };

    let data = match fs::read(source) {
        Ok(d) => d,
        Err(e) => {
            return BatchItem {
                source: source.to_path_buf(),
                output: None,
                error: Some(format!("não foi possível ler o arquivo: {e}")),
            };
        }
    };

    let loaded = match formats::read(in_fmt, &data, dst.saltos_corte) {
        Ok(l) => l,
        Err(e) => {
            return BatchItem {
                source: source.to_path_buf(),
                output: None,
                error: Some(e),
            };
        }
    };

    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "bordado".into());

    let encoded = match formats::write(to, &loaded.runs, &stem, dst) {
        Ok(b) => b,
        Err(e) => {
            return BatchItem {
                source: source.to_path_buf(),
                output: None,
                error: Some(e),
            };
        }
    };

    match write_unique(out_dir, &stem, to.ext(), &encoded) {
        Ok(output) => BatchItem {
            source: source.to_path_buf(),
            output: Some(output),
            error: None,
        },
        Err(e) => BatchItem {
            source: source.to_path_buf(),
            output: None,
            error: Some(e),
        },
    }
}

fn write_unique(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    for n in 1u32..=100_000 {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(bytes)
                    .map_err(|e| format!("não foi possível gravar {}: {e}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("não foi possível criar {}: {e}", path.display())),
        }
    }
    Err("não foi possível escolher um nome livre para o arquivo de saída".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Run;
    use crate::geom::p;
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
            "openstitch-batch-{tag}-{}-{nanos}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn convert_folder_handles_valid_broken_non_embroidery_and_duplicates() {
        let dir = temp_dir("conv");
        let dst = DstOpts::default();

        let runs_a = vec![Run::new(
            5,
            vec![vec![p(0.0, 0.0), p(5.0, 0.0), p(5.0, 5.0)]],
        )];
        let runs_b = vec![
            Run::new(5, vec![vec![p(0.0, 0.0), p(6.0, 0.0), p(6.0, 4.0)]]),
            Run::new(2, vec![vec![p(10.0, 0.0), p(15.0, 0.0), p(15.0, 5.0)]]),
        ];

        let pes_a = formats::write(Format::Pes, &runs_a, "alpha", &dst).unwrap();
        let pes_b = formats::write(Format::Pes, &runs_b, "beta", &dst).unwrap();

        fs::write(dir.join("alpha.pes"), &pes_a).unwrap();
        fs::write(dir.join("beta.pes"), &pes_b).unwrap();
        fs::write(dir.join("notas.txt"), b"texto qualquer").unwrap();
        fs::write(dir.join("quebrado.dst"), b"nao e um dst").unwrap();

        // subfolder must be ignored
        let sub = dir.join("subpasta");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("ignorado.pes"), &pes_a).unwrap();

        let listed = embroidery_files(&dir);
        let listed_names: Vec<String> = listed
            .iter()
            .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(listed_names, vec!["alpha.pes", "beta.pes", "quebrado.dst"]);

        let report = convert_folder(&dir, Format::Dst, &dst).unwrap();
        assert_eq!(report.folder, dir.join("convertidos-dst"));
        assert_eq!(report.done(), 2);
        assert_eq!(report.failed(), 1);
        assert_eq!(report.items.len(), 3);
        let summary = report.summary();
        assert!(summary.contains("2 arquivos convertidos para DST"), "summary: {summary}");
        assert!(summary.contains("1 não convertido."), "summary: {summary}");

        let out_a = report.folder.join("alpha.dst");
        let out_b = report.folder.join("beta.dst");
        assert!(out_a.is_file());
        assert!(out_b.is_file());

        let loaded_a =
            formats::read(Format::Dst, &fs::read(&out_a).unwrap(), dst.saltos_corte).unwrap();
        let loaded_b =
            formats::read(Format::Dst, &fs::read(&out_b).unwrap(), dst.saltos_corte).unwrap();
        assert_eq!(loaded_a.runs.len(), runs_a.len());
        assert_eq!(loaded_b.runs.len(), runs_b.len());

        // running again must never overwrite: new names get " (2)"
        let report2 = convert_folder(&dir, Format::Dst, &dst).unwrap();
        assert_eq!(report2.done(), 2);
        assert_eq!(report2.failed(), 1);
        let out_a2 = report.folder.join("alpha (2).dst");
        let out_b2 = report.folder.join("beta (2).dst");
        assert!(out_a2.is_file());
        assert!(out_b2.is_file());
        assert!(out_a.is_file());
        assert!(out_b.is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn convert_folder_errors_on_missing_or_empty_folder() {
        let dir = temp_dir("empty");
        let dst = DstOpts::default();

        let missing = dir.join("nao-existe");
        assert!(convert_folder(&missing, Format::Dst, &dst).is_err());

        fs::write(dir.join("aviso.txt"), b"sem bordados").unwrap();
        assert!(convert_folder(&dir, Format::Dst, &dst).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
