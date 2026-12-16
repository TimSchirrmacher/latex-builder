//! Ein Auftrag: Dateien in ein eigenes Verzeichnis schreiben, pdflatex laufen lassen, PDF lesen,
//! Verzeichnis löschen.
//!
//! Schutz: kein Shell-Escape (`\write18`), Lesen und Schreiben nur im Arbeitsverzeichnis
//! (`openin_any`/`openout_any` = paranoid), Zeitlimit für alle Läufe zusammen. Der Container
//! läuft schreibgeschützt und ohne Internet.

use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use anyhow::Context;
use axum::extract::Multipart;
use tokio::{process::Command, time::Instant};

const ENGINE: &str = "pdflatex";
const MAX_FILES: usize = 50;
/// Höchstens so viele Läufe, solange LaTeX einen weiteren verlangt (Querverweise, Seitenzahlen)
const MAX_RUNS: usize = 3;

pub struct Job {
    main: String,
    files: Vec<(String, Vec<u8>)>,
}

pub enum Failure {
    /// LaTeX-Fehler mit Auszug aus dem Log, für den Aufrufer bestimmt
    Latex(String),
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Internal(error.into())
    }
}

impl Job {
    pub async fn read(mut multipart: Multipart) -> Result<Self, String> {
        let mut main = None;
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        while let Some(field) = multipart.next_field().await.map_err(|e| e.to_string())? {
            if field.name() == Some("main") && field.file_name().is_none() {
                main = Some(field.text().await.map_err(|e| e.to_string())?);
                continue;
            }
            let Some(name) = field.file_name().map(str::to_owned) else {
                return Err("Jede Datei braucht einen Dateinamen.".into());
            };
            if !valid_name(&name) {
                return Err(format!(
                    "Ungültiger Dateiname „{name}“: nur Buchstaben, Ziffern, Punkt, - und _."
                ));
            }
            if files.iter().any(|(existing, _)| *existing == name) {
                return Err(format!("Datei „{name}“ kommt doppelt vor."));
            }
            if files.len() == MAX_FILES {
                return Err(format!("Höchstens {MAX_FILES} Dateien."));
            }
            let bytes = field.bytes().await.map_err(|e| e.to_string())?;
            files.push((name, bytes.to_vec()));
        }
        let main = match main {
            Some(main) => main,
            None => {
                let mut tex = files.iter().filter(|(name, _)| name.ends_with(".tex"));
                match (tex.next(), tex.next()) {
                    (Some((name, _)), None) => name.clone(),
                    _ => return Err("Bitte die Hauptdatei im Feld „main“ angeben.".into()),
                }
            }
        };
        if !main.ends_with(".tex") || !files.iter().any(|(name, _)| *name == main) {
            return Err(format!(
                "Hauptdatei „{main}“ fehlt oder ist keine .tex-Datei."
            ));
        }
        Ok(Self { main, files })
    }

    pub async fn run(&self, timeout: Duration) -> Result<Vec<u8>, Failure> {
        let dir = WorkDir::create().await?;
        for (name, bytes) in &self.files {
            tokio::fs::write(dir.path.join(name), bytes).await?;
        }
        let stem = self.main.trim_end_matches(".tex");
        let log_path = dir.path.join(format!("{stem}.log"));
        let deadline = Instant::now() + timeout;
        for _ in 0..MAX_RUNS {
            let mut command = Command::new(ENGINE);
            command
                .args([
                    "-interaction=nonstopmode",
                    "-halt-on-error",
                    "-no-shell-escape",
                    "-file-line-error",
                    &self.main,
                ])
                .current_dir(&dir.path)
                .env("openin_any", "p")
                .env("openout_any", "p")
                .env("shell_escape", "f")
                .env("HOME", &dir.path)
                .env("TEXMFVAR", dir.path.join(".texmf-var"))
                .env("TEXMFCONFIG", dir.path.join(".texmf-config"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let status = match tokio::time::timeout_at(deadline, command.status()).await {
                Ok(status) => status.context("pdflatex lässt sich nicht starten")?,
                Err(_) => {
                    return Err(Failure::Latex(format!(
                        "Abgebrochen nach {} Sekunden.",
                        timeout.as_secs()
                    )));
                }
            };
            let log = tokio::fs::read(&log_path).await.unwrap_or_default();
            let log = String::from_utf8_lossy(&log);
            if !status.success() {
                return Err(Failure::Latex(excerpt(&log)));
            }
            if !log.contains("Rerun to get") {
                break;
            }
        }
        let pdf = tokio::fs::read(dir.path.join(format!("{stem}.pdf")))
            .await
            .map_err(|_| Failure::Latex("pdflatex hat kein PDF erzeugt.".into()))?;
        Ok(pdf)
    }
}

/// Version der TeX-Installation, beim Start im Log
pub async fn engine_version() -> anyhow::Result<String> {
    let output = Command::new(ENGINE)
        .arg("--version")
        .output()
        .await
        .context("pdflatex nicht gefunden")?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().next().unwrap_or(ENGINE).to_owned())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Die Fehlermeldungen aus dem Log (Zeilen mit „!“ oder „datei:zeile:“ und die zwei folgenden),
/// sonst das Ende des Logs.
fn excerpt(log: &str) -> String {
    let lines: Vec<&str> = log.lines().collect();
    let mut picked = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let is_error = line.starts_with('!') || is_file_line_error(line);
        if is_error {
            picked.extend(lines.iter().skip(index).take(3).copied());
        }
    }
    if picked.is_empty() {
        picked = lines.iter().rev().take(30).rev().copied().collect();
    }
    let mut text = picked.join("\n");
    if text.len() > 4000 {
        let mut end = 4000;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// "./brief.tex:12: Undefined control sequence."
fn is_file_line_error(line: &str) -> bool {
    let mut parts = line.splitn(3, ':');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(file), Some(number), Some(_))
            if file.ends_with(".tex") && !number.is_empty()
                && number.chars().all(|c| c.is_ascii_digit())
    )
}

/// Arbeitsverzeichnis eines Auftrags, wird beim Verlassen gelöscht
struct WorkDir {
    path: PathBuf,
}

impl WorkDir {
    async fn create() -> anyhow::Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let number = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("job-{}-{number}", std::process::id()));
        tokio::fs::create_dir(&path)
            .await
            .with_context(|| format!("{} lässt sich nicht anlegen", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        remove(&self.path);
    }
}

fn remove(path: &Path) {
    if let Err(error) = std::fs::remove_dir_all(path) {
        eprintln!("{} lässt sich nicht löschen: {error}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_names() {
        assert!(valid_name("brief.tex"));
        assert!(valid_name("logo_1-a.png"));
        assert!(!valid_name("../etc/passwd"));
        assert!(!valid_name("a/b.tex"));
        assert!(!valid_name(".latexmkrc"));
        assert!(!valid_name(""));
        assert!(!valid_name("ä.tex"));
    }

    #[test]
    fn picks_errors_from_log() {
        let log =
            "This is pdfTeX\n./brief.tex:12: Undefined control sequence.\nl.12 \\foo\n\nmore\n";
        assert_eq!(
            excerpt(log),
            "./brief.tex:12: Undefined control sequence.\nl.12 \\foo\n"
        );
        let log = "a\nb\n! Emergency stop.\n<*> brief.tex\n";
        assert_eq!(excerpt(log), "! Emergency stop.\n<*> brief.tex");
        assert_eq!(excerpt("nur\nText"), "nur\nText");
    }
}
