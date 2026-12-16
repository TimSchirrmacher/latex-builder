# latex-builder

Baut PDF-Dateien aus LaTeX. Ein interner Dienst ohne Oberfläche und ohne Anmeldung, nur im Netz `latex` von [immobilien-stack](https://github.com/TimSchirrmacher/immobilien-stack) erreichbar. Derzeit nutzt ihn [rent-letters](https://github.com/TimSchirrmacher/rent-letters) für die Mietanpassungsschreiben.

Im Image steckt TeX Live aus Alpine mit den Paketsammlungen `latexrecommended`, `fontsrecommended` und `langgerman`: KOMA-Script (`scrlttr2`, `scrartcl`), babel ngerman, T1-Schriften, lmodern, microtype, booktabs, eurosym, tabularx, xcolor, hyperref, ragged2e. Nicht dabei ist alles aus `latexextra`, z. B. `enumitem` und `lastpage`. Kompiliert wird mit `pdflatex`.

## API

`POST /build` mit `multipart/form-data`:

| Teil | Bedeutung |
|---|---|
| Dateien | jede mit Dateinamen, z. B. `brief.tex`, `logo.pdf`; Name nur aus Buchstaben, Ziffern, `.`, `-` und `_`, keine Unterordner, höchstens 50 Dateien |
| `main` | optional: Name der Hauptdatei; ohne Angabe die einzige `.tex`-Datei |

```sh
curl -F brief.tex=@brief.tex -o brief.pdf http://latex-builder:8080/build
```

| Antwort | Bedeutung |
|---|---|
| `200` | das PDF (`application/pdf`) |
| `422` | LaTeX-Fehler; der Text enthält die Fehlerzeilen aus dem Log |
| `400` | Anfrage ungültig, z. B. Dateiname oder fehlende Hauptdatei |
| `500` | interner Fehler, z. B. Zeitüberschreitung |

`GET /health` antwortet `ok`.

`pdflatex` läuft bis zu dreimal, solange das Log „Rerun to get“ meldet, damit Verweise wie „Seite 1 von 2“ stimmen.

## Sicherheit

- Jeder Auftrag bekommt ein eigenes Verzeichnis unter `/tmp`, das danach gelöscht wird.
- `-no-shell-escape` und `shell_escape=f`: kein `\write18`.
- `openin_any=p` und `openout_any=p`: TeX liest und schreibt keine Dateien außerhalb des Auftragsverzeichnisses und keine versteckten Dateien.
- Zeitlimit für den ganzen Auftrag, danach wird `pdflatex` beendet. Höchstens `MAX_PARALLEL` Aufträge gleichzeitig, weitere warten.
- Im Stack: Dateisystem schreibgeschützt bis auf `/tmp` (tmpfs), keine Capabilities, User 65532, Speicherlimit, kein Port nach außen.

## Konfiguration

| Variable | Standard | Bedeutung |
|---|---|---|
| `PORT` | `8080` | Port im Container |
| `MAX_PARALLEL` | `2` | Aufträge gleichzeitig |
| `BUILD_TIMEOUT_SECONDS` | `60` | Zeitlimit je Auftrag, alle Läufe zusammen |

## Neue Version bauen

```sh
./build.sh "Was sich geändert hat"         # 0.1.0 -> 0.1.1
./build.sh minor "Neue Funktion"           # 0.1.1 -> 0.2.0
./build.sh major "Inkompatible Änderung"   # 0.2.0 -> 1.0.0
```

Das Skript prüft Format, Lints, Tests und bekannte Sicherheitslücken der Abhängigkeiten (`cargo audit`), baut und pusht nach `registry.vmtim.uk/latex-builder`, signiert das Image mit cosign ([Schlüssel einrichten](https://github.com/TimSchirrmacher/immobilien-stack#images-signieren)) und trägt die Version unten im Changelog ein.

Danach in Portainer den Stack mit „Re-pull image“ aktualisieren. Für eine ältere Version im Stack `LATEX_BUILDER_TAG=0.1.0` setzen.

## Changelog

### 0.1.0 (2026-12-16)

- Erste Version: PDF aus LaTeX per POST /build mit pdflatex, ohne Shell-Escape, Dateizugriff nur im Auftragsverzeichnis, Zeitlimit und begrenzte Parallelität
