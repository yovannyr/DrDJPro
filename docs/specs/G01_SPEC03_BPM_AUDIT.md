# G01 – Einzelabgleich Spec 3: BPM Detection

Quellstand `9bd35f45452934297194f5bd00c77f4c9937bb9e`, statische Nachprüfung am 08.11.2026. Referenz: [Spec 3](3-bpm-detection/spec.md), vollständiger Wortlaut und Slice-Zuordnung im [Register](SPEC_REQUIREMENTS_MATRIX.md). `Teilweise` bezeichnet einen nachweisbaren Baustein ohne vollständigen End-to-End-Nachweis; `offen` umfasst Fehlendes oder nicht Belegtes. Bestehende Tests im Quellcode wurden im letzten Workspace-Lauf auf `b783a98` ausgeführt; seitdem wurden laut Git nur Dokumente geändert. Das ist kein neuer Lauf auf diesem HEAD und keine Musik- oder Hardwareabnahme.

## Funktionale Anforderungen

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | `AudioAnalyzer::analyze_file` und `estimate_bpm_cancellable` in [audio_analyzer.rs](../../src/audio_analyzer.rs); Realmusik-Qualität und alle Eingangsfälle offen. |
| FR-002 | Offen | Das Ergebnis `TrackAnalysisResult` enthält keine Liste detektierter Beats; [beatgrid.rs](../../src/beatgrid.rs) erzeugt ein benutzerdefiniertes Raster. Einzelbeat-Erkennung und Musiktest fehlen als Nachweis. |
| FR-003 | Offen | `TrackAnalysisResult` enthält kein BPM-Confidence-Feld; Bewertung und Kalibrierung fehlen als nachgewiesener Benutzervertrag. |
| FR-004 | Offen | Keine Tempoklassifikation im Ergebnisvertrag nachgewiesen; Grenzen und Darstellung umsetzen und testen. |
| FR-005 | Offen | Die manuell konfigurierbare Taktart im Grid ist keine automatische Taktarterkennung. Testcorpus für 4/4, 3/4 und 6/8 erforderlich. |
| FR-006 | Teilweise | Hauptanalyse `MIN_BPM=70`, `MAX_BPM=180`; separater Schätzer in [tempo.rs](../../src/tempo.rs) deckt rechnerisch 40–240 ab. Einheitlichen Analyse-/UI-Vertrag und Ausgabe über 200 BPM nachweisen. |
| FR-007 | Teilweise | Die Hauptanalyse bewertet Autokorrelation und Harmonische mit Tempoprior; das garantiert keine korrekte Oktavwahl. Spezifizierte Korrektur an annotierten Half-/Double-Time-Fällen messen. |
| FR-008 | Teilweise | `set_bpm` im [Grid](../../src/beatgrid.rs) erlaubt manuelle BPM; prüfen, ob ein Track-Metadaten-Override unabhängig vom Grid gefordert und verfügbar ist. |
| FR-009 | Offen | Der gefundene Tap in [controller.rs](../../src/controller.rs) steuert FX-Timing; ein Track-Tap mit mindestens vier Taps ist nicht belegt. |
| FR-010 | Teilweise | `start_analysis`/`start_next_analysis` in [controller.rs](../../src/controller.rs) analysieren Bibliotheksziele; Test `whole_library_analysis_publishes_each_result_and_continues_after_failure`. Auswahlumfang und Bedienvertrag prüfen. |
| FR-011 | Teilweise | `update_analysis_progress` zeigt verarbeitete Tracks, Gesamtzahl und Fehler; der genannte Batch-Test prüft u. a. `1/3 processed`. Prozentanzeige oder Fortschritt innerhalb eines Tracks ist hier nicht belegt. |
| FR-012 | Teilweise | Ergebnis enthält BPM; `write_analysis` und `track_analysis_upgrade_delta_restart_clear_and_rollback` in [library_store.rs](../../src/library_store.rs) belegen den vorgesehenen Persistenzpfad als Quell- und Testbefund. Alle Dateiformate und Migrationsfälle nicht pauschal abgenommen. |
| FR-013 | Teilweise | Manuelles Grid-BPM vorhanden; `estimated_bpm_is_a_track_suggestion_and_never_automatically_applies_a_grid` in [controller.rs](../../src/controller.rs) testet bewusste Übernahme. Dauerhafter Override des gespeicherten Analysewerts ist gesondert nachzuweisen. |
| FR-014 | Offen | Keine Beatintervall-Varianz im Analyseergebnis nachgewiesen; Berechnung und Behandlung unregelmäßiger Tracks erforderlich. |
| FR-015 | Teilweise | `estimate_bpm_cancellable` bildet positive Differenzen der komprimierten Energiehüllkurve als Onset-Stärke; ein daraus abgeleiteter einzelner Beatfinder gemäß FR-002 ist damit nicht nachgewiesen. |
| FR-016 | Offen | Die geforderte 0–200-Hz-Tiefpassfilterung ist im untersuchten BPM-Pfad nicht nachgewiesen; ein 200-Hz-Abtastraster der Hüllkurve ist kein 200-Hz-Audiofilter. |
| FR-017 | Offen | Die Hauptanalyse verwendet normalisierte Autokorrelation und Tempoprior; das spezifizierte Histogramm-Clustering ist im untersuchten Pfad nicht nachgewiesen. |

## Erfolgskriterien

Das [G01-Register](G01_AUDIT_STATUS.json) enthält Teilmessungen für SC-001, SC-004 und SC-007. Alle acht Kriterien benötigen weitere Nachweise für die vollständige Abnahme. Das [Messkonzept](G01_DECISIONS_AND_MEASUREMENT.md) hält Messstrecken und noch fehlende Voraussetzungen fest.

Der [BPM-Messplan](G01_SPEC03_MEASUREMENT_PLAN.md) konkretisiert alle acht Messungen und ihre Voraussetzungen.

### SC-004 · Messung am 10.12.2026

Für die vollständige Aufnahme `zavala.muniz.2014_46` von Martín Rocamora und Luis Jure liegen 249 menschlich annotierte Beats vor, davon 63 Taktanfänge. Die Auswertung ordnet jeder Detektion höchstens eine Referenz und jeder Referenz höchstens eine Detektion zu. Genau ±50 ms gelten als Treffer. SC-004 fordert Treffer bei mindestens 95 % der Detektionen (Precision). Die Aufnahme umfasst 5.143.272 Samples bei 44.100 Hz. [Candombe v1.0, Audio 250 und Annotation 224, CC BY 4.0](https://doi.org/10.60895/redata/AY9CGZ)

| Methode | Ereignis | Treffer / Detektionen (Precision) | Treffer / Referenz (Recall) | F1 |
|---|---|---:|---:|---:|
| Beat This! small0 | Beat | 246/251 (98,01 %) | 246/249 (98,80 %) | 0,984 |
| Beat This! small0 | Taktanfang | 63/63 (100 %) | 63/63 (100 %) | 1,000 |
| Klassisches BPM, projiziert | Beat | 35/257 (13,62 %) | 35/249 (14,06 %) | 0,138 |
| Klassisches BPM, projiziert | Taktanfang | 5/65 (7,69 %) | 5/63 (7,94 %) | 0,078 |

Der optionale neuronale Pfad überschreitet auf dieser Aufnahme die 95-%-Schwelle. Das Offline-Beispiel und der App-Import verwenden denselben Rust-Typ `drdj_ml::beat_tracking::Tracker`. Der klassische Import-Analyzer liefert 132,1 BPM. Seine Vergleichswerte beruhen auf einem konstanten 4/4-Raster mit erstem Taktanfang bei Dateizeit null. Die Wahl der Phase beeinflusst die Treffer dieser Projektion. Die genreübergreifende Abnahme und ein vollständiger App-Durchlauf bleiben offen. Die Kontrollrechnung mit ±70 ms reproduziert die früheren F1-Werte für Beats und Taktanfänge beider Methoden. [Referenzmessung und Modellherkunft](../adr/BEAT-TRACKING.md)

**Wiederholung unter PowerShell.** Aus dem Repository-Stamm mit den in `g01_spec03_bpm_teilmessung.sc004.eingaben` identifizierten Programmen und Modelldateien ausführen. Die Prüfsummen für FLAC und Annotation stehen unter `sc001.dateien` desselben [Registers](G01_AUDIT_STATUS.json).

```powershell
$lauf = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
$env:DRDJ_ORT_LIBRARY = (Resolve-Path target/ml-a0/ort-runtime/onnxruntime.dll).Path
python -B -c "import json,sys; from pathlib import Path; sys.path.insert(0,'tools'); from beat_full_load import run_track; Path(sys.argv[1]).write_text(json.dumps(run_track('target/ml-b/46.flac','target/debug/examples/beat_track.exe','target/ml-b')))" "$lauf/pred.json"
ffmpeg -nostdin -v error -xerror -i target/ml-b/46.flac -ac 1 -ar 22050 -c:a pcm_f32le "$lauf/46.wav"
$env:DRDJ_BEAT_EVAL_FILES = (Resolve-Path "$lauf/46.wav").Path
& ./target/debug/deps/drdjpro_ui_spike-839a231b7aea1ff9.exe --ignored --exact audio_analyzer::tests::report_classical_bpm_for_beat_evaluation --nocapture
# Den ausgegebenen BPM-Wert und die Originaldauer verwenden.
ffprobe -v error -show_entries stream=duration_ts,time_base -of json target/ml-b/46.flac
python -B tools/beat_score_candombe.py target/ml-b/46.beats "$lauf/pred.json" --bpm 132.1 --duration-ms (5143272*1000.0/44100) --tolerance-ms 50
```
