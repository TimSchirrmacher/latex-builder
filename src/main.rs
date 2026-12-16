//! Baut PDF-Dateien aus LaTeX. Nur im internen Netz des Stacks erreichbar, ohne Anmeldung:
//! `POST /build` mit den Dateien als multipart/form-data, Antwort ist das PDF.

mod job;

use std::{
    env,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{DefaultBodyLimit, Multipart, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::Semaphore,
};

const USAGE: &str = "\
Verwendung: latex-builder <Befehl>
  run      Dienst starten (Standard)
  health   Fehlercode 1, wenn der Dienst nicht antwortet";

/// Größe einer Anfrage mit allen Dateien
const BODY_LIMIT: usize = 20 * 1024 * 1024;

struct AppState {
    /// Begrenzt, wie viele Dokumente gleichzeitig gebaut werden
    slots: Semaphore,
    timeout: Duration,
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] | ["run"] => run(),
        ["health"] => health_check(),
        _ => Err(anyhow::anyhow!("unbekannter Befehl\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Fehler: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let port = port()?;
    let parallel: usize = parse("MAX_PARALLEL", "2")?;
    let timeout: u64 = parse("BUILD_TIMEOUT_SECONDS", "60")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        eprintln!("{}", job::engine_version().await?);
        let state = Arc::new(AppState {
            slots: Semaphore::new(parallel.max(1)),
            timeout: Duration::from_secs(timeout),
        });
        let app = Router::new()
            .route("/build", post(build))
            .route("/health", get(|| async { "ok" }))
            .layer(DefaultBodyLimit::max(BODY_LIMIT))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
        eprintln!("LaTeX-Builder läuft auf Port {port}");
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await?;
        Ok(())
    })
}

/// Teile der Anfrage: je Datei ein Teil mit Dateinamen, dazu optional das Feld `main` mit dem
/// Namen der Hauptdatei. Bei nur einer .tex-Datei ist sie die Hauptdatei.
async fn build(State(state): State<Arc<AppState>>, multipart: Multipart) -> Response {
    let job = match job::Job::read(multipart).await {
        Ok(job) => job,
        Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
    };
    let Ok(_slot) = state.slots.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match job.run(state.timeout).await {
        Ok(pdf) => ([(header::CONTENT_TYPE, "application/pdf")], pdf).into_response(),
        Err(job::Failure::Latex(log)) => (StatusCode::UNPROCESSABLE_ENTITY, log).into_response(),
        Err(job::Failure::Internal(error)) => {
            eprintln!("Fehler: {error:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Interner Fehler, siehe Log",
            )
                .into_response()
        }
    }
}

async fn shutdown_signal() {
    let Ok(mut terminate) = signal(SignalKind::terminate()) else {
        return std::future::pending().await;
    };
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

/// Für den Healthcheck im Container
fn health_check() -> Result<()> {
    let mut stream =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port()?)).context("Dienst nicht erreichbar")?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(stream, "GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
    let mut response = [0u8; 12];
    stream.read_exact(&mut response)?;
    if !response.ends_with(b" 200") {
        bail!(
            "Healthcheck fehlgeschlagen: {}",
            String::from_utf8_lossy(&response)
        );
    }
    Ok(())
}

fn port() -> Result<u16> {
    parse("PORT", "8080")
}

fn parse<T>(name: &str, default: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    env::var(name)
        .unwrap_or_else(|_| default.to_owned())
        .parse()
        .with_context(|| format!("{name} ist ungültig"))
}
