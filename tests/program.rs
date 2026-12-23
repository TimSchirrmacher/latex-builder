//! Das fertige Programm: Start, Healthcheck, Stoppsignal, Konfiguration

use common::testing::program::{Program, check_config, free_port};

const EXE: &str = env!("CARGO_BIN_EXE_latex-builder");

#[test]
fn starts_and_stops() {
    // Es sucht pdflatex im PATH
    let env = vec![
        ("PORT".to_owned(), free_port().to_string()),
        ("PATH".to_owned(), std::env::var("PATH").unwrap()),
    ];
    let mut program = Program::start(EXE, &env);
    program.wait_until_healthy(EXE, &env);
    program.stop();
    let wrong = [
        ("PORT", "x"),
        ("MAX_PARALLEL", "viele"),
        ("BUILD_TIMEOUT_SECONDS", "-1"),
    ];
    check_config(EXE, &env, &wrong);
}
