//! Baut PDF-Dateien aus LaTeX. Nur im internen Netz des Stacks erreichbar, ohne Anmeldung:
//! `POST /build` mit den Dateien als multipart/form-data, Antwort ist das PDF.

mod job;
#[cfg(test)]
mod tests;

use std::{net::Ipv4Addr, process::ExitCode, sync::Arc, time::Duration};

use anyhow::Result;
use axum::{
    Router,
    extract::{DefaultBodyLimit, Multipart, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use common::{
    cli,
    config::{parse, port},
    http::shutdown_signal,
};
use tokio::sync::Semaphore;

/// Größe einer Anfrage mit allen Dateien
const BODY_LIMIT: usize = 20 * 1024 * 1024;

struct AppState {
    /// Begrenzt, wie viele Dokumente gleichzeitig gebaut werden
    slots: Semaphore,
    timeout: Duration,
}

fn main() -> ExitCode {
    cli::server("latex-builder", "/health", run)
}

async fn run() -> Result<()> {
    let port = port()?;
    let parallel: usize = parse("MAX_PARALLEL", "2")?;
    let timeout: u64 = parse("BUILD_TIMEOUT_SECONDS", "60")?;
    eprintln!("{}", job::engine_version().await?);
    let app = app(parallel, Duration::from_secs(timeout));
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    eprintln!("LaTeX-Builder läuft auf Port {port}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

fn app(parallel: usize, timeout: Duration) -> Router {
    let state = Arc::new(AppState {
        slots: Semaphore::new(parallel.max(1)),
        timeout,
    });
    Router::new()
        .route("/build", post(build))
        .route("/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(state)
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
