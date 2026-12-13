# G01 – Einzelabgleich Spec 21: Track Preparation

Historischer Ausgangsstand: statischer Abgleich auf `c83d173` am 08.11.2026. [Spec 21](21-track-preparation/spec.md) und [Register](SPEC_REQUIREMENTS_MATRIX.md) enthalten den vollständigen Wortlaut. Der Workspace-Test auf `b783a98` bestand mit 504 Tests und sechs ignorierten Tests; danach wurden Dokumente geändert. Laufzeit-, Musik- und Hardwareakzeptanz sind nicht behauptet.

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | Die Offlineanalyse liefert BPM, Tonart und Energie. Aus gespeicherten Beatereignissen zeigt Prepare zusätzlich eine rhythmische Tanzbarkeit (0–100) an: 55 % Timing-Regelmäßigkeit, 25 % beobachtete Pulsabdeckung und 20 % mittlere relative Akzentstärke. Weniger als acht verwertbare Intervalle oder unter 25 % Abdeckung ergeben keinen Wert. Musik- und Nutzerabnahme sowie Neustartprüfung stehen aus. |
| FR-002 | Offen | Manuelle Gridlinien sind keine erkannten Beatmarker mit Stärkewerten; siehe [BPM-Abgleich](G01_SPEC03_BPM_AUDIT.md). |
| FR-003 | Teilweise | Der lokale [Analyzer](../../src/audio_analyzer.rs) meldet den Fortschritt aus dekodierten PCM-Frames. [Prepare](../../ui/library.slint) zeigt bei bekannter Dauer Track- und Stapelprozent, bei unbekannter Dauer den Stapelfortschritt und einen Hinweis. Der [Controller](../../src/controller.rs) setzt einen erfolgreich übernommenen Einzeltrack auf 100 %. Die gemeinsame Laufzeitprüfung für Fortschritt, Fehler und Abbruch steht aus. |
| FR-004 | Teilweise | Das Deck übernimmt Dezimal-BPM aus dem Grid-Editor und verwirft ungültige Eingaben. Im Bedientest wurde 128,5 BPM gespeichert. Der gezielte Nachweis für eine Änderung um 0,01 BPM einschließlich Neustart steht aus. |
| FR-005 | Teilweise | Die Deck-Wellenform bietet −10 ms und +10 ms. Der Bedientest verschiebt den Entwurf genau 10 ms nach hinten. Der Domänentest prüft die Begrenzung auf Anfang und Ende. Die Reaktionszeit gehört zu SC-004. |
| FR-006 | Teilweise | Der Bedientest setzt den Downbeat am Playhead und speichert dessen Position ins aktive Deck-Grid. Der Domänentest bestätigt dort Takt 1. Eine native Bedienabnahme steht aus. |
| FR-007 | Teilweise | Hot-Cue-Pads setzen und löschen Cues. Der Controller-Test prüft Cue-Bearbeitung, Abbruch, Konflikt und Wiederherstellung nach Neustart. Gemessen wurde der Hot-Cue-Pfad. |
| FR-008 | Teilweise | Der Hot-Cue-Editor übernimmt Name und Farbe. Controller- und Neustarttests prüfen die gespeicherten Werte und ihre Marker. Geprüft wurden Unicode-Beschriftung, die RGB-Eingaben #12abef und ABCDEF sowie die Ablehnung von GGGGGG. |
| FR-009 | Teilweise | Beide Decks springen über Hot-Cue-Pads zur gespeicherten Position. Die Tastaturtests prüfen Vorhören und Übergang in laufende Wiedergabe. Die End-to-End-Latenz bleibt SC-005. |
| FR-010 | Teilweise | Prepare zeigt die offline geschätzte Tonart mit optionaler Profilkonfidenz unabhängig von der DJ-Bestätigung. Formel, Datenformat und offene Abnahme siehe [Key-Abgleich](G01_SPEC06_KEY_AUDIT.md). |
| FR-011 | Teilweise | Manuelle Tonartwahl funktional nachgewiesen. Prepare speichert die DJ-bestätigte Camelot-Tonart trackbezogen in SQLite. Nach Neustart zeigt der Editor Bestätigung und Schätzung. Zurücksetzen stellt die Schätzung wieder her und erhält Energie sowie die Bestätigung des zweiten Tracks. |
| FR-012 | Teilweise | Der modale Prepare-Editor bearbeitet Titel, Interpret, Album, Genre, Jahr und Kommentare im Katalog. SQLite prüft Track-ID, Pfad und die alten Werte der bearbeiteten Felder. Auch bewusst geleerte Inhalte werden vor dem Überschreiben beim erneuten Einlesen geschützt. Migration, Neustart, Feldkonflikte und Bedienung stehen zur gemeinsamen Prüfung aus. [Editor](../../src/controller/prepare_tags.rs) · [SQLite-Speicherung](../../src/library_store/prepare_tags.rs) |
| FR-013 | Teilweise | Cue-Marker behalten bei Überlappung getrennte Beschriftungsebenen. Der Grid-Editor zeigt Beatlinien und Takt 1 auf der Wellenform. Automatisch erkannte Einzelbeats mit Stärke sind im Prepare-Pfad offen. |
| FR-014 | Teilweise | SQLite-Neustarttests bestätigen DJ-Tonart und Energie, Hot Cues, Grid und Grid-Lock. Die Analyse wird ebenfalls wiederhergestellt. Eine vollständige Persistenzprüfung aller geforderten Felder bleibt offen, darunter Danceability. |
| FR-015 | Teilweise | Die Prepare-Zeile zeigt Analysestatus, Anzahl belegter Cue-Slots und Grid-Sperre gemeinsam an. Die Angaben sind auch als zugängliche Beschreibung hinterlegt. Die gemeinsame Prüfung von Anzeige, Navigation und Aktualisierung nach Bearbeitung steht aus. |
| FR-016 | Teilweise | Die frühere Messung zu SC-007 bestätigt viermal 21 gespeicherte Ergebnisse der sequenziellen Analyse. Lokal lassen sich jetzt einzelne Titel über Seiten und Filter hinweg markieren und gemeinsam analysieren. Die gemeinsame Bedienprüfung für Mehrfachauswahl, Abbruch und Katalogwechsel steht aus. |
| FR-017 | Teilweise | Im Prepare-Tab analysiert „Track neu analysieren“ den ausgewählten Titel erneut. Die Aktion für alle verfügbaren Titel bleibt separat bedienbar. Auswahlwechsel, Abbruch, Datenpersistenz und Fenstergeometrie sind im Slint-Testbackend geprüft. Die native Bedienabnahme steht aus. |

### Einzeltrack-Reanalyse und Stapelverarbeitung am 11.12.2026

Der Test für FR-017 startet die Einzeltrack-Reanalyse über die zugängliche Schaltfläche. Während der Worker läuft, wechselt die Auswahl auf den zweiten Track. Nach dem SQLite-Neustart trägt nur der ursprünglich ausgewählte Track das aktualisierte Ergebnis. Sein bearbeiteter Titel, seine bestätigte Tonart und Energie, sein Grid sowie ein benannter, farbiger Cue bleiben erhalten. Getrennte Prüfungen decken Abbruch, parallelen Start, leere Auswahl, fehlende Datei und veraltete Bibliotheksgeneration ab. Der Prepare-Test prüft die Aktionszeile und die sichtbare Tabelle bei 850 und 1280 Pixeln Breite. Bei 850 Pixeln passen Einzelaktion, Gesamtaktion und Fortschritt auf Deutsch, Englisch und Spanisch nebeneinander. Drei fokussierte Tests bestanden. Befehle und SHA-256 der Quellen sowie des Testprogramms stehen unter `g01_spec21_analyse` im [G01-Register](G01_AUDIT_STATUS.json).

Für SC-007 verarbeitete der vorhandene sequenzielle Worker in vier Läufen je 21 synthetische, viersekündige Mono-WAVs. Nach genau 1, 7, 13 und 19 Ergebnissen wechselte der Test während der laufenden Analyse den aktiven Tab über dessen zugängliche Schaltfläche. In jedem Lauf ließen sich nach dem Schließen alle 21 Ergebnisse in SQLite den jeweiligen Dateien zuordnen. [Qualifikationstest](../../src/controller/analysis_batch_qualification.rs)

Die drei Direktläufe verwendeten denselben Befehl.

```powershell
& ./target/debug/deps/drdjpro_ui_spike-839a231b7aea1ff9.exe --exact controller::tests::measure_library_batch_21_tracks_keeps_ui_responsive --ignored --nocapture
```

| Windows-Debug-Lauf | Stapeldauer (s) | Größte Ticklücke bei 33 ms Pause (ms) |
|---|---:|---:|
| 1 | 2,958 | 34,680 |
| 2 | 2,998 | 34,842 |
| 3 | 2,859 | 34,643 |
| Unabhängige Wiederholung | 2,96345 | 35,0762 |

Die längste Tabaktion dauerte in den ersten drei Läufen 149,5 µs, bei der unabhängigen Wiederholung 151,6 µs. Die Zeiten erfassen den Zustandswechsel im Slint-Testbackend. Für die vollständige Abnahme fehlen native Eingabe- und Anzeigezeiten unter repräsentativer Musik- und Hardwarelast.

Historische native Windows-Release-Messung auf 9acdd7f: eine vierminütige synthetische C-Dur-WAV wurde einschließlich Speichern in 3,347 / 3,065 / 2,809 s analysiert. Unter 10 s für diese Datei. Die typische Musikstichprobe auf aktuellem Release steht aus. Siehe G01, Spec 6 SC-002.

Die vorhandene Spec-6-Referenzmessung des eingefrorenen globalen Kandidaten ergab 0/3 exakte Diagnosetitel und 1/3 im separaten Holdout. Diese Messung stammt aus der Zeit vor dem optionalen Konfidenzfeld. Die 85-%-Anforderung bleibt offen. Siehe G01, Spec 6 SC-001 und SC-003.

Für SC-002, SC-004–006 und SC-008 fehlen im Prepare-Audit die kriterienspezifischen Messungen. Das gemeinsame Zeitziel mit Spec 3 wurde nach Nutzerentscheidung auf innerhalb von 10 Sekunden festgelegt; siehe [Messkonzept](G01_DECISIONS_AND_MEASUREMENT.md).

Der [Messplan](G01_SPEC19_20_21_MEASUREMENT_PLAN.md) konkretisiert die acht Vorbereitungskriterien.

## Nachprüfung am 11.12.2026

Der vorhandene Slint-Testbuild verwendet einen Audiomixer im Testprozess und temporäre SQLite-Kataloge. Am Prüftag stand der Hauptcheckout auf `0438b6f` mit lokalen Änderungen. Die verwendete EXE hatte SHA-256 `2ae929b0ffc55e27a7e9c92a2b037633ba43b7933886cb1f45776d0123b0adaf`. Der Direktlauf ergab 19 bestandene Tests, 0 Fehler und 0 übersprungene Tests. Native Sicht- und Hardwareabnahme sowie Latenzmessungen bleiben separat.

```powershell
$bin = './target/debug/deps/drdjpro_ui_spike-839a231b7aea1ff9.exe'
& $bin --test-threads=1 track_energy:: grid_editor_drafts_invalid draft_decimal_edits downbeat_anchor_is cue_editor_cancel hot_cue_pads_set hot_cue_number_keys overlapping_hot_cues library_analysis_prepare_cancel prepare_rows_expose prepare_actions_seed whole_library_analysis cover_labels_save reference_piano_confirmation metadata_diagnosis_preserves prepare_tempo_upgrade_commit prepare_tempo_controls_compare music_labels_migrate
```

Der Offline-Analyzer und sein Ergebnisvertrag liefern die geschätzte Energie. Der Prepare-Tab stellt den Editor für bestätigte Tonarten bereit. Die Tests für den Editor und das Referenzklavier belegen Speichern und Zurücksetzen. [Audioanalyse](../../src/audio_analyzer.rs) · [Prepare-Oberfläche](../../ui/library.slint) · [Editor-Test](../../src/controller/cover_label_tests.rs) · [Referenzklavier-Test](../../src/controller/reference_piano_tests.rs)

Die Schritte von 10 ms und die Downbeat-Aktion sind am Deck verfügbar. Der Controller-Test bedient die Slint-Steuerelemente und prüft das aktive Grid. [Wellenform](../../ui/waveform.slint) · [Controller-Tests](../../src/controller.rs) · [Grid-Domäne](../../src/beatgrid.rs)
