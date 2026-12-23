//! Aufträge über HTTP, gebaut mit dem echten pdflatex

use std::time::Duration;

use axum::http::StatusCode;
use common::testing::{Browser, Page};

use super::*;

fn browser(seconds: u64) -> Browser {
    Browser::new(app(2, Duration::from_secs(seconds)))
}

/// Dateien (Name, Inhalt), dazu das Feld „main“, wenn es nicht leer ist
async fn send(browser: &Browser, main: &str, files: &[(&str, &str)]) -> Page {
    let fields: Vec<(String, String)> = [("main".to_owned(), main.to_owned())]
        .into_iter()
        .filter(|(_, main)| !main.is_empty())
        .collect();
    let files: Vec<(String, String, Vec<u8>)> = files
        .iter()
        .map(|(name, text)| ("datei".into(), (*name).to_owned(), text.as_bytes().to_vec()))
        .collect();
    browser.post_multipart("/build", &fields, &files).await
}

fn text(page: &Page) -> String {
    String::from_utf8_lossy(&page.body).into_owned()
}

fn document(body: &str) -> String {
    format!("\\documentclass{{scrartcl}}\n\\begin{{document}}\n{body}\n\\end{{document}}\n")
}

/// Arbeitsverzeichnisse, die noch da sind
fn work_dirs() -> usize {
    let prefix = format!("job-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .count()
}

/// Ein Test für alles, was baut: Nur so lässt sich prüfen, dass kein Verzeichnis liegen bleibt
#[tokio::test]
async fn builds_and_cleans_up() {
    let browser = browser(60);
    let page = send(&browser, "", &[("brief.tex", &document("Guten Tag"))]).await;
    assert_eq!(page.status, StatusCode::OK, "{}", text(&page));
    assert_eq!(page.header("content-type"), "application/pdf");
    assert!(page.body.starts_with(b"%PDF"));

    // Mehrere Dateien, die Seitenzahl im Verweis braucht einen zweiten Lauf
    let main = document(r"\input{teil}\newpage Seite \pageref{hier}");
    let files = [
        ("main.tex", main.as_str()),
        ("teil.tex", r"Hier\label{hier}"),
    ];
    let page = send(&browser, "main.tex", &files).await;
    assert_eq!(page.status, StatusCode::OK, "{}", text(&page));

    let page = send(&browser, "", &[("brief.tex", &document(r"\quatsch"))]).await;
    assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY);
    let log = text(&page);
    assert!(
        log.contains("brief.tex:3: Undefined control sequence"),
        "{log}"
    );

    let empty = "\\documentclass{scrartcl}\\begin{document}\\end{document}";
    let page = send(&browser, "", &[("leer.tex", empty)]).await;
    assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(text(&page).contains("kein PDF"));

    // Endlosschleife
    let page = send(&self::browser(1), "", &[("a.tex", r"\def\x{\x}\x")]).await;
    assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(text(&page), "Abgebrochen nach 1 Sekunden.");

    assert_eq!(work_dirs(), 0);
}

#[tokio::test]
async fn documents_cannot_leave_their_directory() {
    let browser = browser(60);
    let secret = std::env::temp_dir().join(format!("geheim-{}.tex", std::process::id()));
    std::fs::write(&secret, "Geheim").unwrap();
    let escaped = std::env::temp_dir().join(format!("ausbruch-{}", std::process::id()));
    let read = format!(r"\input{{{}}}", secret.display());
    let write = format!(
        r"\newwrite\f\immediate\openout\f={}\immediate\write\f{{x}}x",
        escaped.display()
    );
    for body in [read.as_str(), r"\input{../../etc/passwd}", &write] {
        let page = send(&browser, "", &[("a.tex", &document(body))]).await;
        assert_eq!(page.status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    // Programme startet es nicht, das Dokument entsteht trotzdem
    let shell = format!(r"\immediate\write18{{touch {}}}x", escaped.display());
    let page = send(&browser, "", &[("a.tex", &document(&shell))]).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!escaped.exists());
    std::fs::remove_file(secret).unwrap();
}

#[tokio::test]
async fn rejects_unclear_jobs() {
    let browser = browser(60);
    let many: Vec<(String, &str)> = (0..51).map(|n| (format!("{n}.sty"), "")).collect();
    let many: Vec<(&str, &str)> = many
        .iter()
        .map(|(name, text)| (name.as_str(), *text))
        .collect();
    for (main, files, message) in [
        (
            "",
            &[("../a.tex", "")][..],
            "Ungültiger Dateiname „../a.tex“",
        ),
        ("", &[("a.tex", ""), ("a.tex", "")], "kommt doppelt vor"),
        (
            "",
            &[("a.tex", ""), ("b.tex", "")],
            "Hauptdatei im Feld „main“",
        ),
        ("", &[("a.sty", "")], "Hauptdatei im Feld „main“"),
        ("c.tex", &[("a.tex", "")], "Hauptdatei „c.tex“ fehlt"),
        ("a.sty", &[("a.sty", "")], "keine .tex-Datei"),
        ("", &many, "Höchstens 50 Dateien."),
    ] {
        let page = send(&browser, main, files).await;
        assert_eq!(page.status, StatusCode::BAD_REQUEST, "{message}");
        assert!(text(&page).contains(message), "{}", text(&page));
    }
    let fields = [("anderes".to_owned(), "x".to_owned())];
    let page = browser.post_multipart("/build", &fields, &[]).await;
    assert_eq!(text(&page), "Jede Datei braucht einen Dateinamen.");
    let page = send(&browser, "", &[("a.tex", &"x".repeat(BODY_LIMIT + 1))]).await;
    assert!(page.status.is_client_error());
    assert_eq!(text(&browser.get("/health").await), "ok");
}
