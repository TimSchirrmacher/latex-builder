FROM docker.io/library/rust:1.100-alpine3.25 AS tools
RUN rustup component add rustfmt clippy
# cargo-audit prüft die Abhängigkeiten gegen die RustSec-Datenbank bekannter Sicherheitslücken.
# cargo-auditable schreibt die Liste der Abhängigkeiten ins Binary. Nur so erkennt der
# Schwachstellen-Scan der Registry (Trivy), welche Rust-Pakete im Image stecken.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo install cargo-audit cargo-auditable --locked

FROM tools AS source
WORKDIR /src
ENV CARGO_TARGET_DIR=/target
COPY Cargo.toml Cargo.lock ./
COPY src ./src

# Format, Lints, Tests und Sicherheitslücken. build.sh baut diese Stage vor dem eigentlichen Image.
FROM source AS check
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/target \
    touch src/main.rs \
    && cargo fmt --check \
    && cargo clippy --locked --all-targets -- -D warnings \
    && cargo test --locked \
    && cargo audit

FROM source AS build
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/target \
    touch src/main.rs \
    && cargo auditable build --release --locked \
    && cp /target/release/latex-builder /latex-builder

# pdflatex braucht eine TeX-Installation, deshalb Alpine statt scratch. Nur die Pakete für
# Briefe: KOMA-Script (scrlttr2), Latin Modern, deutsche Silbentrennung (rund 340 MB).
FROM docker.io/library/alpine:3.25 AS runtime
RUN apk add --no-cache texlive texmf-dist-latexrecommended texmf-dist-fontsrecommended \
        texmf-dist-langgerman
# Beschreibung für die Registry. Version, Commit und Zeitpunkt ergänzt build.sh.
LABEL org.opencontainers.image.title="latex-builder" \
      org.opencontainers.image.description="Interner Dienst: baut PDF-Dateien aus LaTeX (pdflatex, KOMA-Script, deutsch). POST /build mit den Dateien, Antwort das PDF. Kein Shell-Escape, Dateizugriff nur im Arbeitsverzeichnis, Zeitlimit. Teil von immobilien-stack." \
      org.opencontainers.image.source="https://github.com/TimSchirrmacher/latex-builder" \
      org.opencontainers.image.url="https://github.com/TimSchirrmacher/latex-builder#readme" \
      org.opencontainers.image.documentation="https://github.com/TimSchirrmacher/latex-builder#readme" \
      org.opencontainers.image.vendor="Tim Schirrmacher"
COPY --from=build /latex-builder /usr/local/bin/latex-builder
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/latex-builder"]
CMD ["run"]
