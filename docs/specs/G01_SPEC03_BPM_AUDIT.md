# G01 – Einzelabgleich Spec 3: BPM Detection

Quellstand `9bd35f45452934297194f5bd00c77f4c9937bb9e`, statische Nachprüfung am 08.11.2026. Referenz: [Spec 3](3-bpm-detection/spec.md), vollständiger Wortlaut und Slice-Zuordnung im [Register](SPEC_REQUIREMENTS_MATRIX.md). `Teilweise` bezeichnet einen nachweisbaren Baustein ohne vollständigen End-to-End-Nachweis; `offen` umfasst Fehlendes oder nicht Belegtes. Bestehende Tests im Quellcode wurden im letzten Workspace-Lauf auf `b783a98` ausgeführt; seitdem wurden laut Git nur Dokumente geändert. Das ist kein neuer Lauf auf diesem HEAD und keine Musik- oder Hardwareabnahme.

## Funktionale Anforderungen

Die lokale Konfidenz der nativen BPM-Schätzung nutzt die im Offline-Analyzer bereits berechnete Onset-Autokorrelation. Für eine Periodendauer werden Wiederholungen nach einem und zwei Pulsen gewichtet (75 % und 25 %). Ein starkes Signal auf halbem Abstand verringert die Pulsstärke um bis zu die Hälfte. Der Vergleich umfasst die anderen Tempokandidaten sowie exakt halbes und doppeltes Tempo. Kandidaten desselben Peaks (bis 3 % Abstand oder ein Hüllkurvensample) zählen einmal. Die Konfidenz entspricht dem Abstand zum stärksten Konkurrenten relativ zu dessen verbleibendem Abstand zur maximalen Pulsstärke. Erreicht der Konkurrent die Stärke des gewählten Tempos, ergibt das 0 %. Mindestens vier beobachtbare Perioden sind pro bewerteter Hypothese erforderlich. Für Stille, unzureichende Abdeckung, beschädigte Aufnahmen, separat übernommene neuronale BPM-Werte und Altkataloge ohne Wert bleibt die Konfidenz unbekannt. Die Skala ist unkalibriert.

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | `AudioAnalyzer::analyze_file` und `estimate_bpm_cancellable` in [audio_analyzer.rs](../../src/audio_analyzer.rs); Realmusik-Qualität und alle Eingangsfälle offen. |
| FR-002 | Teilweise | Der lokale [Beatdetektor](../../src/audio_analyzer/beat_events.rs) speichert gemessene Peaks an einer wiederkehrenden Pulsphase mit Quellzeit und relativer Stärke. Die gemeinsame Prüfung von Treffern, Auslassungen und Offbeats an annotierten Aufnahmen steht aus. |
| FR-003 | Teilweise | Der lokale [Analyzer](../../src/audio_analyzer.rs) liefert eine optionale BPM-Konfidenz. [Prepare](../../ui/library.slint) zeigt sie für den ausgewählten Track in Prozent und empfiehlt unter 50 % Tap-Tempo oder Grid-Bearbeitung. Gemeinsame Laufzeitprüfung und Kalibrierung am annotierten Corpus stehen aus. |
| FR-004 | Teilweise | Prepare leitet die Tempoklasse aus dem gespeicherten Analyse-BPM ab: langsam ab 60, mittel ab 90, schnell ab 120 und sehr schnell ab 160 BPM. Bei weniger als 60 BPM, fehlendem Wert oder beschädigter Analyse bleibt die Klasse leer. Grenzwerte und Anzeige sind gemeinsam zu prüfen. |
| FR-005 | Teilweise | Der lokale [Taktartdetektor](../../src/audio_analyzer/meter.rs) wertet Akzente an gemessenen Beatpositionen aus. Er vergleicht einfache Dreier-, Vierer- und Fünfergruppierungen mit zwei dreifach unterteilten Pulsen pro Takt. Prepare zeigt die geschätzte Taktart (3/4, 4/4, 5/4 oder 6/8) oder „Taktart unbestimmt“. Die gemeinsame Prüfung mit annotierten Aufnahmen steht aus. |
| FR-006 | Teilweise | Im lokalen Offline-Pfad ist der Suchbereich für Cluster gemessener Onset-Abstände 40–240 BPM. Fehlt ein tragfähiger Cluster, verwendet der Fallback die bisherige Autokorrelation mit Tempoprior im Bereich 70–180 BPM. Trefferquote und Ausgabe an den Rändern sind offen. |
| FR-007 | Teilweise | Der [Vergleich der Tempo-Hypothesen](../../src/audio_analyzer/tempo_histogram.rs) prüft Halb- und Doppeltempo gegen gemessene Transientenabstände und Breitband-Autokorrelation. Bei widersprüchlichen Pulsen begrenzt er die ausgewiesene Konfidenz. Die Oktavfehlerrate am Referenzkorpus bleibt offen. |
| FR-008 | Teilweise | `set_bpm` im [Grid](../../src/beatgrid.rs) erlaubt manuelle BPM; prüfen, ob ein Track-Metadaten-Override unabhängig vom Grid gefordert und verfügbar ist. |
| FR-009 | Offen | Der gefundene Tap in [controller.rs](../../src/controller.rs) steuert FX-Timing; ein Track-Tap mit mindestens vier Taps ist nicht belegt. |
| FR-010 | Teilweise | `start_analysis`/`start_next_analysis` in [controller.rs](../../src/controller.rs) analysieren Bibliotheksziele; Test `whole_library_analysis_publishes_each_result_and_continues_after_failure`. Auswahlumfang und Bedienvertrag prüfen. |
| FR-011 | Teilweise | Der frühere Batch-Test prüft die Zahl verarbeiteter Titel. Lokal zeigt Prepare zusätzlich den aktuellen Titelnamen, Track- und Stapelfortschritt und eine geschätzte Restzeit in Minuten:Sekunden. Die Schätzung verwendet die verstrichene Zeit und gleich gewichtete Titel. Sie erscheint frühestens nach zwei Sekunden und 5 % eines Titels. Fehler zählen nicht als erfolgreich dekodierte Arbeit. Die gemeinsame Laufzeitprüfung steht aus. |
| FR-012 | Teilweise | Ergebnis enthält BPM; `write_analysis` und `track_analysis_upgrade_delta_restart_clear_and_rollback` in [library_store.rs](../../src/library_store.rs) belegen den vorgesehenen Persistenzpfad als Quell- und Testbefund. Alle Dateiformate und Migrationsfälle nicht pauschal abgenommen. |
| FR-013 | Teilweise | Manuelles Grid-BPM vorhanden; `estimated_bpm_is_a_track_suggestion_and_never_automatically_applies_a_grid` in [controller.rs](../../src/controller.rs) testet bewusste Übernahme. Dauerhafter Override des gespeicherten Analysewerts ist gesondert nachzuweisen. |
| FR-014 | Teilweise | Die [Intervallstatistik](../../src/audio_analyzer/beat_events.rs) berechnet Mittelwert und Populationsvarianz aus mindestens drei aufeinanderfolgenden gemessenen Intervallen im Bereich von 72 bis 128 % der geschätzten Pulsperiode. Prüfung mit Timingvariationen und ausgelassenen Beats steht aus. |
| FR-015 | Teilweise | Positive Änderungen der logarithmisch komprimierten RMS-Hüllkurve speisen Tempokorrelation, lokale Beatpositionen und Taktartschätzung. Genauigkeit und Rauschverhalten bleiben zu prüfen. |
| FR-016 | Teilweise | Ein [zweipoliger Butterworth-Tiefpass](../../src/audio_analyzer/tempo_histogram.rs) filtert die Mono-PCM-Samples vor der Bass-RMS-Bildung mit 200 Hz Grenzfrequenz. Bei Abtastraten unter 445 Hz liegt die Grenzfrequenz bei 45 % der Abtastrate. Frequenzgang und Kick-Erkennung sind messtechnisch offen. |
| FR-017 | Teilweise | Separate Bass- und Breitbandhistogramme gruppieren beobachtete Abstände zwischen lokalen Transienten. Die Kandidatenfrequenz wird aus dem gewichteten Mittel der Abstände im Cluster bestimmt. Referenzmessungen für dominante Pulse, Subdivisionen und gemischte Tempi stehen aus. |

Die lokale Erweiterung benötigt zwei begrenzte Histogramme und zwei Filterzustände im Offline-Decoder. Für jeden Hüllkurvenabschnitt werden Breitband- und Bass-RMS aus derselben Zeitspanne ausgewertet. Das Histogramm sammelt nur beobachtete Nachbarabstände und setzt mindestens sechs Stimmen voraus. Gleichmäßige Hi-Hats können doppelt so schnell wie der wahrgenommene Puls sein, ein Kick kann jeden zweiten Beat auslassen. Deshalb muss eine Änderung der bisherigen Tempohypothese zusätzlich periodische Evidenz im Breitbandsignal haben. Bei widersprüchlichen Tempo-Oktaven ist die Konfidenz auf 45 % begrenzt. Ohne tragfähige Entscheidung bleibt die Konfidenz null oder unbekannt. Die Schwellen sind heuristisch. Für die gemeinsame Abnahme fehlen insbesondere annotierte Aufnahmen bei 40 BPM und oberhalb 200 BPM, Bass ohne klare Anschläge, Hi-Hat-Unterteilungen, Musik ohne Kick und Messungen von Laufzeit und Erkennungsqualität.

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
