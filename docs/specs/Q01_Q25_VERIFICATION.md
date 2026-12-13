# Q01–Q25 Verifikationsspezifikation — Abnahmeslices für Specs 1–25

Stand: 09.11.2026

Jeder Q-Slice prüft alle 8 Success Criteria (SC) der zugeordneten Spec.
Protokoll für jeden SC: Datensatz, Plattform, Methodik, Stichprobe, Grenzwert, Ergebnis, offene Abweichungen.

**Gesamtstatus:** Bis auf nachweisbare Unit-Tests sind alle SC offen. Unit-Tests in den Implementierungsmodulen bilden keine vollständige SC-Abdeckung, insbesondere bei SC mit Benutzerquoten, Echtzeit-Messungen und Nutzerstudien.

---

## Q01 — Spec 01: Auto Updates

Lokaler Produktionspfad vor gemeinsamer Abnahme: Drei Sekunden nach dem Start prüft ein Hintergrundworker die GitHub Releases. Die Versionsschaltfläche öffnet den zentrierten Info-Dialog für manuelle Prüfung, Stable/Beta, Versionshinweise, Downloadfortschritt und Abbruch. SemVer unterscheidet Vorabversionen einschließlich der im Projekt tatsächlich verwendeten `desktop-preview-0.1.0-rc.1`-Tags. Ein Paketdownload erfordert eine ausdrückliche Aktion. Das Programm lädt das zum System passende Paket und die Prüfsumme aus demselben Release, prüft SHA-256 im Datenstrom und übernimmt die vollständig geprüfte Datei ohne Überschreiben in den Benutzer-Cache. Der Download ist auf 384 MiB begrenzt. Workerfehler werden angezeigt, Updateereignisse lokal protokolliert. [Desktopanbindung](../../src/desktop_updates.rs) · [Releaseabfrage](../../src/update/github.rs) · [Paketablage](../../src/update/download.rs)

**FR-004 bleibt offen.** Der vorhandene [Releaseworkflow](../../.github/workflows/desktop-installers.yml) liefert Vorschaupakete mit SHA256SUMS, Windows ohne Herausgebersignatur und macOS mit Ad-hoc-Signatur. Eine vertrauenswürdige Produktionssignatur und ein qualifizierter nativer Installations-/Rollbackpfad fehlen. Der Desktop führt die heruntergeladene Datei beim Beenden nicht aus. Installation, Datenerhalt über einen echten Upgradevorgang (FR-011) und SC-001–008 benötigen den separaten Abnahmelauf. Es wurden weder Releases publiziert noch Schlüssel erzeugt oder Installer heruntergeladen.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Notifications ≤ 5s nach Startup | `src/update.rs` — Check-Schedule, Timer, UI-Toast | ❌ Offen — Timer existiert, Zeitmessung nicht belegt |
| 2 | SC-002 | Download ohne UI-Intervention | `src/cloud_sync.rs` — Download-Worker, Hintergrundthread | ❌ Offen — Worker existiert, kein UI-Block-Vertrag |
| 3 | SC-003 | 95% Installation erstem Versuch | Nutzerstudie erforderlich | ❌ Offen — Nur theoretischer Vertragsentwurf |
| 4 | SC-004 | Installation ≤ 30s nach Quit | Messung gegen reale Updates erforderlich | ❌ Offen |
| 5 | SC-005 | Zero Data Loss | Backup-Mechanismus prüfen | ❌ Offen |
| 6 | SC-006 | Progress ≥ 1/sec | Progress-Callback gemessen | ❌ Offen |
| 7 | SC-007 | Manual Check ≤ 2s | Network-Latenz gemessen | ❌ Offen |
| 8 | SC-008 | Network Failure → Error Message | Error-Handling `src/cloud_sync.rs` existiert | ⚠️ Teilweise — Fehlerbehandlung vorhanden, UX nicht validiert |

---

## Q02 — Spec 02: Cloud Sync

**P02b · Lokaler Stand vom 12.12.2026** Die zusätzliche Auswahl „Bibliotheksansicht“ ist standardmäßig ausgeschaltet. Sie umfasst Spaltenfolge, Sichtbarkeit, Sortierung, Listen- oder Rasteransicht und die Cover-Einblendung. Auf- und zugeklappte Playlists und ihre Symbole bleiben gerätebezogen. Für vorhandene Supabase-Projekte enthält das [Katalogskript](2-cloud-sync/supabase-catalog.sql) die Erweiterung um die Kategorie `layout`. Die Änderung ist lokal implementiert. Build, Installation auf dem Server und gemeinsame Abnahme stehen aus.

Für die Abnahme auf zwei Geräten die Ansicht zuerst bei ausgeschalteter Option ändern, dann gezielt freigeben. Auf dem zweiten Gerät die Vorschau prüfen, die Änderung übernehmen und die Ansicht nach einem Neustart kontrollieren. Dabei auch lokale Änderungen zwischen Vorschau und Übernahme sowie den Erhalt gerätespezifischer Playlist-Symbole prüfen.

Der Desktop enthält einen lokalen Implementierungsstand für ein Mixer-/Mastering-Dokument pro Supabase-Konto. Die Ansicht unter Info → Cloud sync ermöglicht Anmeldung eines bestehenden Kontos per E-Mail-Code, manuelle Synchronisation und Intervalle von 5, 15 oder 60 Minuten. Eine SQLite-Datei neben der Bibliothek hält ausstehende Änderungen über Neustarts. Die Synchronisation prüft die Kontoidentität, vergleicht Zeitstempel und verwendet bei Gleichstand die Gerätekennung. Eingehende Änderungen werden zur ausdrücklichen Übernahme bei pausierten Decks und Samples angeboten. [Desktopanbindung](../../src/controller/cloud_sync.rs) · [Lokaler Speicher](../../src/controller/cloud_sync/local.rs)

Der Betreiber benötigt ein Supabase-Projekt mit E-Mail-Code-Versand, die installierten RPCs und die Desktop-Konfiguration `DRDJ_SUPABASE_URL` und `DRDJ_SUPABASE_PUBLISHABLE_KEY`. Die Cloud-Ansicht publiziert benannte Sets oder gewählte gewöhnliche Crates und zeigt die Sets des eigenen Kontos in Seiten zu 32 Namen. Crates werden in ihrer gespeicherten Reihenfolge als Manifest publiziert. Der Desktop prüft vor dem Hashen das 16-KB-Manifestlimit und legt für die Veröffentlichung keine Paketkopie an. Der Import ordnet Tracks anhand ihrer SHA-256-Identität den lokalen Dateien zu und schützt bestehende Sets mit demselben Namen. Das Manifest enthält Reihenfolge, Cues und vorhandene Beatgrids. Ein importiertes Beatgrid lässt sich im Setdialog für einen zugeordneten Bibliothekstrack ausdrücklich übernehmen. Ein vorhandenes abweichendes Grid bleibt erhalten. Die gemeinsame Abnahme umfasst zwei Konten und Geräte, Offline-Neustart, Tokenrotation, Konflikte, Uhrabweichungen, Bedienung und die folgenden Messungen. [Mixer-RPC](2-cloud-sync/supabase-mixer.sql) · [Set-RPCs](2-cloud-sync/supabase-playlists.sql)

Der [Katalogabgleich](../../src/controller/cloud_sync/local/catalog.rs) benötigt zusätzlich die [Katalog-RPC](2-cloud-sync/supabase-catalog.sql). Unter Info → Cloud sync können pro Konto Mixer, Bibliothek einschließlich Dateipfaden, Hot Cues, Beatgrids, Playlists und Quantize einzeln gewählt werden. Nur der Mixer ist vorgewählt. Der Worker liest gespeicherte Änderungen, bündelt lokale Bearbeitungen und überträgt Dokumente in Gruppen von bis zu 16. Jede Kategorie hat einen eigenen Empfangsstand. Die erste Beobachtung eines Titels auf einem weiteren Gerät darf eine vorhandene Serverfassung nicht ersetzen. Folgende Änderungen werden anhand von Zeit und Gerätekennung abgeglichen. Der Cloud-Abgleich überträgt keine Audiodateien.

Der Desktop ordnet Aufnahmen über SHA-256 zu. Die Bibliothek kann bis zu 128 neue Titel je Übernahme als fehlende Aufnahmen eintragen. Normale und intelligente Playlists werden als Playlists übernommen. Große Listen verwenden Teilstücke mit höchstens 2.048 Titeln. Eine unvollständige Liste bleibt ausstehend. Die Anwendung verarbeitet auch Löschungen und Umbenennungen. Die Bestätigung einer Entfernung löscht keine Audiodatei. Der separate Einstellungsabgleich umfasst Audiogerät, Ausgangsprofile, Effekte, Phrase Guide, Sprache und Sampler-Regler. Er wird beim nächsten Start wirksam. Die folgenden Werte bleiben Abnahmeziele.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Library ≤ 2min Sync | `src/cloud_sync.rs` — Full sync | ❌ Offen — Kein Messprotokoll |
| 2 | SC-002 | Sync ≤ 30s für < 10k Tracks | Batch-Sync Rate messen | ❌ Offen |
| 3 | SC-003 | 99% Sync erfolgreich | Fehlerquote messen | ❌ Offen |
| 4 | SC-004 | Conflict ≥ 95% User Changes | Conflict-Resolution-Log prüfen | ❌ Offen |
| 5 | SC-005 | Status ≤ 1s sichtbar | UI-Update-Latenz messen | ❌ Offen |
| 6 | SC-006 | Offline → Online Sync | Offline-Modus testen | ❌ Offen |
| 7 | SC-007 | 100k+ Tracks keine Degradation | Large-Collection-Test erforderlich | ❌ Offen |
| 8 | SC-008 | Auto-Sync ohne UI-Störung | Hintergrund-Sync prüfen | ❌ Offen |

---

## Q03 — Spec 03: BPM Detection

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | BPM ±2 BPM für 95% klarer Tracks | `src/bpm_detection.rs` — bpm_analyze | ❌ Offen — Keine Referenz-Messung |
| 2 | SC-002 | Analyse ≤ 10s für 4-min Track | Benchmark-Test erforderlich | ❌ Offen |
| 3 | SC-003 | Confidence > 80% für 90% Electronic/Pop | Score-Distribution prüfen | ❌ Offen |
| 4 | SC-004 | Beat ±50ms für 95% | Beat-Positionen gegen Manual-Annotation | ❌ Offen |
| 5 | SC-005 | Half/Double-Time Korrektur ≥ 85% | Edge-Case-Tests prüfen | ❌ Offen |
| 6 | SC-006 | Batch 100 Tracks < 20min | `track_analysis.rs` batch_bpm | ❌ Offen |
| 7 | SC-007 | Tap Tempo ±1 BPM | `tap_tempo.rs` — tap_tempo() | ❌ Offen — Keine Latenzmessung |
| 8 | SC-008 | Kein Crash pro Genre | Genre-Stress-Test erforderlich | ❌ Offen |

---

## Q04 — Spec 04: MIDI Controller

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Device ≤ 2s Detection | `midi_controller.rs` — detect_devices | ❌ Offen — Keine Hardware-Schnittstelle in Tests |
| 2 | SC-002 | Control ≤ 10ms Latenz | Echtzeit-Latenz messen | ❌ Offen |
| 3 | SC-003 | MIDI Learn → Save | `midi_preset_manager.rs` — Preset-Speicherung | ❌ Offen — Preset-IO nicht gemessen |
| 4 | SC-004 | 50+ Controller Support | Vendor-Liste prüfen | ❌ Offen |
| 5 | SC-005 | Generic Mapping Fallback | Fallback-Logik existiert | ⚠️ Teilweise |
| 6 | SC-006 | Real-Time ≥ 60fps | MIDI-Event-Throughput prüfen | ❌ Offen |
| 7 | SC-007 | Multi-Device ≥ 4 | Multi-Port-Test erforderlich | ❌ Offen |
| 8 | SC-008 | Power-Save ≤ 30s Sleep | Power-Management prüfen | ❌ Offen |

---

## Q05 — Spec 05: Streaming Integration

Im Bibliotheksimport öffnet „Musiklinks“ die [Sitzungsliste](../../src/controller/stream_catalog.rs). Sie liest M3U/M3U8 und Spotify YourLibrary.json mit höchstens 8 MiB je Datei und insgesamt 12.000 Einträgen. Die Suche kombiniert Dienst, Titel, Interpret, Album, Playlist, Genre, BPM-Bereich und Tonart, soweit diese Felder im Export vorhanden sind. Ein Klick öffnet den überprüften Titellink im Systembrowser oder sucht den Titel in der lokalen Bibliothek. Der Desktop meldet dadurch keine Dienstanmeldung und lädt keine entfernte Audiodatei auf ein Deck. Die externen Voraussetzungen sind im [Entscheidungsprotokoll](G01_DECISIONS_AND_MEASUREMENT.md#d4) festgehalten.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Auth → Session ≤ 5s | `streaming_integration.rs` — authenticate | ⏳ Blockiert durch G02 — Keine Provider-SDKs |
| 2 | SC-002 | Search ≤ 1s für 1k Terms | `streaming_provider.rs` — search_tracks | ⏳ Blockiert durch G02 |
| 3 | SC-003 | Token Refresh Auto | Refresh-Flow existiert | ⏳ Blockiert durch G02 |
| 4 | SC-004 | Offline Fallback | Cache-Strategie prüfen | ❌ Offen |
| 5 | SC-005 | Quality ≥ 128kbps | Bitrate-Konfiguration prüfen | ❌ Offen |
| 6 | SC-006 | Buffer ≤ 200ms | Audio-Buffer-Latenz messen | ❌ Offen |
| 7 | SC-007 | Metadata Sync | Track-Metadata-Sync prüfen | ❌ Offen |
| 8 | SC-008 | Multi-Service ≥ 3 parallel | Service-Matrix prüfen | ⏳ Blockiert durch G02 |

---

## Q06 — Spec 06: Key Detection & Harmonic Mixing

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Key Accuracy ≥ 90% | `harmony.rs` — chroma_detect | ❌ Offen — Keine Referenz-Korpus-Validierung |
| 2 | SC-002 | Analysis ≤ 10s für 4-min | `harmony.rs` — detect_key timing | ❌ Offen |
| 3 | SC-003 | Confidence > 75% für klare Tracks | Confidence-Score verteilung | ❌ Offen |
| 4 | SC-004 | Camelot Wheel ≤ 100ms Load | `harmonie_wheel.rs` — wheel_render | ⚠️ Teilweise — UI-Render existiert |
| 5 | SC-005 | Compatibility ≥ 95% | `harmonie_wheel.rs` — compatibility_score | ⚠️ Teilweise — Score existiert, Validierung fehlt |
| 6 | SC-006 | Auto-Suggestion ≤ 3 Options | Suggestion-Logic existiert | ⚠️ Teilweise |
| 7 | SC-007 | Multi-Deck Sync | `harmony_wheel_ui.rs` — Multi-Deck | ❌ Offen |
| 8 | SC-008 | Key Override Persist | Key-Override existiert | ⚠️ Teilweise |

---

## Q07 — Spec 07: Advanced Waveform

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Waveform ≥ 60 FPS | `waveform.rs` — render_waveform | ❌ Offen — Kein FPS-Messgerät |
| 2 | SC-002 | Zoom ≤ 100ms | Zoom-Callback Timing | ❌ Offen |
| 3 | SC-003 | Pan ≤ 50ms | Scroll-Latenz | ❌ Offen |
| 4 | SC-004 | Color Map ≤ 50ms | `waveform_color.rs` — color_for_sample | ❌ Offen — Lookup existiert, Timing fehlt |
| 5 | SC-005 | Cue Points ≤ 10ms Access | Cue-Map-Lookup | ❌ Offen |
| 6 | SC-006 | Overlay ≤ 16ms | Overlay-Composite Timing | ❌ Offen |
| 7 | SC-007 | Multi-Waveform ≥ 4 Deck | Multi-Deck-Waveform | ❌ Offen |
| 8 | SC-008 | Memory ≤ 50MB für 1h Track | Memory-Profile erforderlich | ❌ Offen |

---

## Q08 — Spec 08: Video Mixing

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Video ≥ 30 FPS | `video_engine.rs` — encode_frame | ❌ Offen — Encoding gemessen |
| 2 | SC-002 | A/V Sync ≤ 40ms | A/V-Offset messen | ❌ Offen |
| 3 | SC-003 | Overlay ≤ 30ms | `video_engine.rs` — overlay_render | ❌ Offen |
| 4 | SC-004 | Multi-Format ≥ 5 | `video_engine.rs` — video_formats | ⚠️ Teilweise |
| 5 | SC-005 | Resize ≤ 200ms | Resize-Timing | ❌ Offen |
| 6 | SC-006 | GPU-Accel prüfen | GPU-Backend prüfen | ❌ Offen |
| 7 | SC-007 | Export ≤ 2x Realtime | Export-Speed messen | ❌ Offen |
| 8 | SC-008 | Overlay-Blend ≤ 16ms | Composite-Timing | ❌ Offen |

---

## Q09 — Spec 09: AI Automix

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Crossfade ≤ 50ms Transition | `automix.rs` — crossfade_score | ⚠️ Teilweise |
| 2 | SC-002 | Energy Match ≥ 80% | `energy.rs` — ebu_r128 | ⚠️ Teilweise — Loudness existiert |
| 3 | SC-003 | Genre Score ≥ 85% | Genre-Scoring existiert | ⚠️ Teilweise |
| 4 | SC-004 | Recommendations ≤ 3s | `automix.rs` — generate_recommendations | ❌ Offen |
| 5 | SC-005 | Transition Smoothness ≥ 90% | Smoothness-Index prüfen | ❌ Offen |
| 6 | SC-006 | Mood Match ≥ 75% | Mood-Score-Distribution | ❌ Offen |
| 7 | SC-007 | Batch Mix ≤ 60s für 20 Tracks | Batch-Mix Timing | ❌ Offen |
| 8 | SC-008 | Auto-Pick ≤ 5s | Auto-Schedule-Test | ❌ Offen |

---

## Q10 — Spec 10: Audio Mastering

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Kompressor Attack ≤ 1ms | `mastering.rs` — compressor_process | ❌ Offen — DSP-Timing |
| 2 | SC-002 | Limiter Ceiling ≤ -1dBFS | `mastering.rs` — limiter_process | ❌ Offen |
| 3 | SC-003 | EQ ±0.5dB Accuracy | EQ-Koeffizienten prüfen | ❌ Offen |
| 4 | SC-004 | Exciter ≤ 20ms Latenz | Exciter-Block-Timing | ❌ Offen |
| 5 | SC-005 | Chain ≤ 8 Blocks | Chain-Architektur existiert | ⚠️ Teilweise |
| 6 | SC-006 | Preset Load ≤ 50ms | Preset-IO Timing | ❌ Offen |
| 7 | SC-007 | Master Out ≤ -0.3dBTP | True-Peak-Meter prüfen | ❌ Offen |
| 8 | SC-008 | Export ≥ 320kbps | `opus_audio.rs` — encode_opus | ⚠️ Teilweise |

---

## Q11 — Spec 11: DVS Control

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Timecode Decoding ≤ 10ms | `dvs.rs` — decode_timecode | ❌ Offen |
| 2 | SC-002 | Pitch Fader ≤ 16ms | Pitch-Control-Timing | ❌ Offen |
| 3 | SC-003 | Jog Wheel ≤ 8ms | Jog-Event-Latenz | ❌ Offen |
| 4 | SC-004 | Vinyl Sync ≤ 50ms | Sync-Latenz | ❌ Offen |
| 5 | SC-005 | Multi-Vinyl ≥ 2 | Multi-Channel-Test | ❌ Offen |
| 6 | SC-006 | Sample-Rate ≥ 48kHz | Audio-Device-Konfiguration prüfen | ⚠️ Teilweise |
| 7 | SC-007 | Buffer ≤ 128 Samples | Buffer-Size prüfen | ❌ Offen |
| 8 | SC-008 | Dropout Recovery ≤ 500ms | Error-Recovery existiert | ⚠️ Teilweise |

---

## Q12 — Spec 12: Stem Control

Prepare → Stem-Mixer lädt vier vorbereitete Stereo-Spuren für Deck A/B oder erzeugt sie mit FFmpeg, ONNX Runtime und den vier prüfsummengebundenen Spleeter-Graphen (`ml-import`). Das Deck liest die Stems auf seiner Transportposition. Lautstärke, Mute, Solo, Delay, Hall und PFL sind pro Spur bedienbar. Der Worker übernimmt Stapelverarbeitung, Abbruch, Einzel-WAV-Export und Cachepflege. Benannte Presets liegen im aktiven Profil. Die Vollspur-Wellenform, RMS und Clipping beschreiben das extrahierte Signal. Für eine Aussage zur Trennqualität sind Referenzspuren erforderlich.

| SC | Ziel laut Spezifikation | Stand der Abnahme |
|---|---|---|
| 001 | Vier Minuten in höchstens zwei Minuten trennen | Modell- und Rechnerlauf ausstehend |
| 002 | Gesangsisolation ≥ 85 % | Referenzkorpus und Bewertungsverfahren offen |
| 003 | Schlagzeugisolation ≥ 80 % | Referenzkorpus und Bewertungsverfahren offen |
| 004 | Vorbereitete Stems in < 500 ms laden | Quellenhash, Cacheprüfung und Entpacken auf Referenzgerät messen |
| 005 | Umschaltung in < 10 ms, ohne hörbare Klicks | 5-ms-Rampe für Gain, Mute, Solo und Wechsel des Decksignals; Latenzmessung und Hörprobe offen |
| 006 | ≤ 1 ms Versatz über die ganze Spur | Gemeinsame Transportposition und Längenprüfung implementiert; End-to-End-Abnahme offen |
| 007 | Letzte 100 vorbereitete Sets vorhalten | LRU mit höchstens 100 Sets unter Bytequote; 256 MiB Standard, über `DRDJ_STEM_CACHE_MIB` auf bis zu 8 GiB einstellbar. Ein kleineres Budget verdrängt Sets früher. |
| 008 | ≥ 10 Titel stabil als Stapel verarbeiten | Sequenzieller Worker; Langlauf und Speicherbeobachtung offen |

Live-Wiedergabe ist auf 256 MiB PCM pro Deck und Mono-/Stereoquellen begrenzt. Längere Sets können im Cache verbleiben und blockweise exportiert werden. Für Stem-PFL ist ein separater Kopfhörerausgang erforderlich. Keylock und aktives Stem-Mixing schließen einander aus. Modellverteilung, zugehörige Lizenzprüfung, Hardware- und Hörabnahme sind offen. Die Übergangsprobe R08 verwendet vorbereitete Gesangspassagen in `controller/passages/vocals.rs`.

---

## Q13 — Spec 13: Library Management

Der [lokale Teststand vom 12.12.2026](G01_SPEC13_LIBRARY_AUDIT.md#lokaler-teststand-am-12122026) umfasst 178 ausgewählte Desktoptests und 22 Tests des Austauschformats. Die folgenden Abnahmekriterien erfordern eigene Messungen.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Suche ≤ 100 ms bei weniger als 10.000 Tracks | Von der Sucheingabe bis zur sichtbaren Ergebnisliste | Offen |
| 2 | SC-002 | Playlist erstellen und Titel hinzufügen ≤ 200 ms | Neue Liste mit dem hinzugefügten Track anzeigen | Offen |
| 3 | SC-003 | Smart-Playlist nach Metadatenänderung ≤ 1 s aktualisiert | Änderung einer für die Regel relevanten Eigenschaft bis zur aktualisierten Mitgliedschaft | Offen |
| 4 | SC-004 | Ansichtswechsel ≤ 300 ms ohne Ruckeln | Zwischen Liste und Coverraster wechseln | Offen |
| 5 | SC-005 | Stapeloperation für 100 Tracks ≤ 2 s | 100 markierte Titel gemeinsam einer Playlist zuordnen | Offen |
| 6 | SC-006 | Mehrkriterienfilter ≤ 150 ms | Vom Anwenden der kombinierten Filter bis zur sichtbaren Ergebnisliste | Offen |
| 7 | SC-007 | Metadaten sofort lokal gespeichert und in ≤ 5 s synchronisiert | Lokale Persistenz und Abruf auf einem zweiten angemeldeten Client belegen | Offen |
| 8 | SC-008 | Bibliotheken ab 10.000 Tracks ohne Leistungseinbruch organisieren | Gleiche Bedienabläufe mit kleinem Katalog und mit mindestens 10.000 Tracks vergleichen | Offen |

Die Kriterien stammen aus der [Originalspezifikation](13-library-management/spec.md#measurable-outcomes). Für die gemeinsame Abnahme gilt der [Messplan Q13](G01_SPEC13_MEASUREMENT_PLAN.md).

---

## Q14 — Spec 14: Recording System

Quellstand: `src/recording.rs` greift Deck A/B und den logischen Master in `src/playback.rs` ab. Pro Engine begrenzt eine Queue den PCM-Transfer auf 131 072 Stereo-Frames. Ein Hintergrundthread streamt direkt zu FFmpeg (44,1 kHz Stereo; WAV PCM16, FLAC oder MP3 mit 128/256/320 kbps). Er blendet Pausezeiten aus, zählt Quellframes für Splits und veröffentlicht jedes fertige Segment einschließlich Metadaten durch Umbenennen seines Verzeichnisses. Die stabile Mediendatei bleibt beim Umbenennen des Katalogtitels am selben Ort. Der Mixverlauf erhält diesen Pfad nach jeder erfolgreichen Finalisierung. Ein voller Audiopuffer beendet die Aufnahme am ersten verlorenen Frame und meldet das vorzeitige Ende.

Der Aufnahme-Dialog (`ui/recording.slint`, Kopfzeile **REC**) zeigt Laufzeit, Dateigröße, Split-Countdown und den profilspezifischen Katalog. Nach einem Absturz zwischen dem Sichern der Metadaten und dem Veröffentlichen des fertigen Segments kann der Katalog das Segment wieder einordnen. Noch laufende oder abgebrochene Kodierungen bleiben als unfertige Ordner erhalten. Für das Kodieren muss FFmpeg mit den gewählten Codecs im PATH stehen.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Aufnahmeverzögerung < 100 ms | Impulsreferenz gegen gespeicherte Datei messen | Offen |
| 2 | SC-002 | Größenschätzung innerhalb ±5 % | Liveanzeige gegen tatsächliche Dateigröße bei allen Formaten | Offen |
| 3 | SC-003 | WAV 1411 kbps, 44,1 kHz | Header und dekodiertes Stereo-Referenzsignal | Offen |
| 4 | SC-004 | MP3 320 kbps im Blindtest wie verlustfrei | Kontrollierter Hörvergleich | Offen |
| 5 | SC-005 | Splitlücke < 10 ms | Dekodierte Segmentgrenzen gegen durchgehende Referenz | Offen |
| 6 | SC-006 | Pause/Fortsetzen < 50 ms Drift | Synchronisierte Signale und Zeitmarken | Offen |
| 7 | SC-007 | Liste und Sortierung mit 1000+ Aufnahmen flüssig | UI-Latenz und Framezeit | Offen |
| 8 | SC-008 | Speicheranzeige binnen 1 s nach Abschluss | Vom finalen Segment bis zur Kataloganzeige messen | Offen |

---

## Q15 — Spec 15: Live Streaming

Die LIVE-Schaltfläche öffnet den [Sendebereich](../../ui/broadcast.slint). Die [Anbindung](../../src/controller/broadcasting.rs) nutzt den vorhandenen Master-Abgriff und übergibt die Daten an den [Encoder](../../src/broadcast/session.rs). Ein lokaler Probelauf verwirft den Encoder-Ausgang. Der Versand erfordert eine Bestätigung am gewählten Ziel. Die Serverprüfung prüft TCP und bei RTMPS zusätzlich TLS. Erst eine echte Übertragung kann Schlüssel, Plattformannahme und die Sichtbarkeit beim Empfänger bestätigen. Die Anzeige folgt dem Encoderfortschritt.

Streamschlüssel und optionale OAuth-Token gehören ausschließlich zur laufenden Sitzung. Twitch und YouTube verfügen über gesonderte Chat- und Publikumspfade. Facebook und benutzerdefiniertes RTMP unterstützen hier nur den Encoder-Ausgang. Die Ausgabe erzeugt eine Titelfläche mit Einblendungen. Der Live-Videomix aus Q08 ist keine Bildquelle dieser Ausgabe. Ausstehend sind das Verhalten der installierten FFmpeg-Version, Kontoberechtigungen, Zielplattformen, Wiederverbindung, Qualitätsmessung und Hörabnahme.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Stream Start ≤ 3s | `live_streaming.rs` — start_stream | ❌ Offen |
| 2 | SC-002 | Output ≥ 128kbps AAC | Stream-Config existiert | ⚠️ Teilweise |
| 3 | SC-003 | Buffer ≤ 500ms | Buffer-Timing prüfen | ❌ Offen |
| 4 | SC-004 | Multi-Platform ≥ 4 | `live_streaming.rs` — platforms | ⚠️ Teilweise |
| 5 | SC-005 | Chat Integration ≤ 2s | Chat-Callback existiert | ⚠️ Teilweise |
| 6 | SC-006 | Quality ≥ 720p60 | Output-Resolution prüfen | ❌ Offen |
| 7 | SC-007 | RTMP Latenz ≤ 3s | RTMP-Setup prüfen | ❌ Offen |
| 8 | SC-008 | Disconnect Recovery ≤ 5s | Reconnect-Logik existiert | ⚠️ Teilweise |

---

## Q16 — Spec 16: Performance Pads

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Pad Trigger ≤ 8ms | `performance_pads.rs` — trigger_pad | ❌ Offen |
| 2 | SC-002 | Sample Launch ≤ 4ms | Sample-Playback-Timing | ❌ Offen |
| 3 | SC-003 | Pad Visual ≤ 60 FPS | Pad-Render-Timing | ❌ Offen |
| 4 | SC-004 | Hot-Cue ≤ 10ms | `hot_cues.rs` — cue_point | ❌ Offen |
| 5 | SC-005 | Pad Memory ≥ 64 | `pad_mode.rs` — pad_count | ❌ Offen |
| 6 | SC-006 | Mapping Edit ≤ 50ms | Pad-Mapping existiert | ⚠️ Teilweise |
| 7 | SC-007 | Multi-Deck ≥ 4 | Multi-Pad existiert | ⚠️ Teilweise |
| 8 | SC-008 | Preset Save ≤ 100ms | Preset-IO existiert | ⚠️ Teilweise |

---

## Q17 — Spec 17: Beat Grid Sync

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Grid Accuracy ±1 Sample | `beat_grid_engine.rs` — analyze_beats | ❌ Offen — Keine Referenz-Messung |
| 2 | SC-002 | Grid Generate ≤ 5s | Grid-Timing messen | ❌ Offen |
| 3 | SC-003 | Phase Drift ≤ 50ms/Track | `sync_analysis.rs` — detect_drift | ❌ Offen |
| 4 | SC-004 | Correction ≤ 100ms | `beat_grid_engine.rs` — correct_grid | ❌ Offen |
| 5 | SC-005 | Multi-Grid Sync ≤ 200ms | Sync-Timing | ❌ Offen |
| 6 | SC-006 | Grid Export ≤ 50ms | Grid-Export existiert | ⚠️ Teilweise |
| 7 | SC-007 | Downbeat ≥ 95% | Downbeat-Detection prüfen | ❌ Offen |
| 8 | SC-008 | Grid UI ≤ 60 FPS | `beat_grid_ui.rs` — render_grid | ❌ Offen — Kein FPS-Messgerät |

---

## Q18 — Spec 18: Live Remix Engine

Quellabgleich zu FR-001–017: In **Prepare → Live-Remix** dient das geladene Deck A oder B als Quelle. `BeatGrid::remix_cuts` berechnet die Schnitte im vorhandenen Tempo- und Taktverlauf. Manuelle Schnitte werden als Quellframes gesetzt. Mehrfachauswahl, Drag-and-drop, Klonen, Zusammenfügen und Löschen verändern die Arrangementliste. Zum Zusammenfügen müssen die Quellabschnitte aneinandergrenzen und die gleichen vorwärts laufenden Effekte verwenden.

`src/live_remix/render.rs` liest aus dem bereits dekodierten PCM. Eine eigene Stimme mischt das Arrangement vor dem Master-Limiter zu Decks und Sampler. Slice-Effekte umfassen Reverse, einen granularen Pitch-Shifter bei konstanter Dauer, Filter, Delay und frühe Hallreflexionen. Arrangementgrenzen werden kumulativ in Ausgabeframes umgerechnet. Pro tatsächlich begonnenem Trigger wird der Renderzeitpunkt festgehalten. Ein Take speichert Slice und Effekte je Ereignis und spielt auch die Pausen nach.

Muster und Presets werden in der profilbezogenen SQLite-Datei gespeichert. JSON enthält Arrangements und Takes, die Audioquelle muss geladen sein. Der Import prüft Größe (höchstens 2 MiB), Struktur, Zahlenbereiche, Quellenformat, Länge und eine stichprobenbasierte PCM-Kennung. Ein Projekt unterstützt bis zu 2048 aktive Slices und 8192 Ereignisse je Take. Hardware-, Hör- und Laufzeitabnahme stehen aus.

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Auto-Slicing innerhalb 5 s bei einem typischen Vierminutentrack | Rasterberechnung und vollständige Anzeige messen | Offen |
| 2 | SC-002 | Übergangslücken < 1 ms | Gerendertes PCM an Schnittgrenzen gegen Referenz prüfen | Offen |
| 3 | SC-003 | Muster binnen 500 ms wiederherstellen | Ladeweg und sichtbares Arrangement messen | Offen |
| 4 | SC-004 | Zeitstempelpräzision < 10 ms | Aufgezeichnete Frames gegen hörbare Trigger vergleichen | Offen |
| 5 | SC-005 | Störungsfreie Wiedergabe bei 60 FPS | Framezeitprofil und Hörprüfung | Offen |
| 6 | SC-006 | Effekte erhöhen Latenz nicht über 20 ms | Impulsreferenz mit allen Effekten | Offen |
| 7 | SC-007 | Vollständiges Preset innerhalb 2 s laden | Presets mit Effekten, Mustern und Take | Offen |
| 8 | SC-008 | 100+ Slices ohne Leistungseinbußen | Vergleich von Audio-, UI- und Speicherprofil | Offen |

---

## Q19 — Spec 19: Sampler Section

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Sample Load ≤ 50ms | `sampler.rs` — load_sample | ❌ Offen — Timing fehlt |
| 2 | SC-002 | Playback Latency ≤ 10ms | Sample-Playback-Timing | ❌ Offen |
| 3 | SC-003 | Pitch Range ≥ 2 Oktaven | Pitch-Range existiert | ⚠️ Teilweise |
| 4 | SC-004 | Filter ≤ 16ms | Filter-Block-Timing | ❌ Offen |
| 5 | SC-005 | Envelope ADSR ≤ 4ms | Envelope-Generator existiert | ⚠️ Teilweise |
| 6 | SC-006 | Pad Memory ≥ 16 | Pad-Config existiert | ⚠️ Teilweise |
| 7 | SC-007 | Loop ≤ 50ms | Loop-Setup-Timing | ❌ Offen |
| 8 | SC-008 | Preset ≥ 8 | Preset-Config existiert | ⚠️ Teilweise |

---

## Q20 — Spec 20: Multi-Deck Control

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Deck Sync ≤ 200ms | `mixer_channel.rs` — sync_decks | ❌ Offen — Timing nicht belegt |
| 2 | SC-002 | Crossfader ≤ 16ms | Crossfade-Timing | ❌ Offen |
| 3 | SC-003 | EQ ≤ 8ms | Mixer-DSP-Timing | ❌ Offen |
| 4 | SC-004 | Filter ≤ 8ms | Filter-Block existiert | ⚠️ Teilweise |
| 5 | SC-005 | Gain ≤ 4ms | Gain-Stage existiert | ⚠️ Teilweise |
| 6 | SC-006 | Headphone Cue ≤ 10ms | Cue-Mix existiert | ⚠️ Teilweise |
| 7 | SC-007 | 4-Deck ≥ 4 | Deck-Count existiert | ⚠️ Teilweise |
| 8 | SC-008 | Master Out ≤ -1dBFS | Master-Output existiert | ⚠️ Teilweise |

---

## Q21 — Spec 21: Track Preparation

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Analysis Complete ≤ 10s | `track_prep_engine.rs` — analyze | ❌ Offen — Keine Referenz-Messung |
| 2 | SC-002 | BPM Confidence ≥ 80% | Key/BPM confidence existiert | ⚠️ Teilweise |
| 3 | SC-003 | Beat Grid Visible ≤ 100ms | Grid-Render existiert | ⚠️ Teilweise |
| 4 | SC-004 | Cue Point ≤ 50ms | Cue-Persist existiert | ⚠️ Teilweise |
| 5 | SC-005 | Key Detection ≥ 90% | `track_prep_engine.rs` — key_detect | ❌ Offen — Mock-Ergebnisse |
| 6 | SC-006 | Energy Score ≥ 80% | Energy-Scoring existiert | ⚠️ Teilweise |
| 7 | SC-007 | Batch Analysis ≤ 20min/100 | Batch-Job existiert | ⚠️ Teilweise |
| 8 | SC-008 | Metadata Edit ≤ 30ms | Metadata-Edit existiert | ⚠️ Teilweise |

---

## Q22 — Spec 22: Neural Sync Engine

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Sync ≤ 50ms | `neural_sync_engine.rs` — sync_tracks | ❌ Offen — Timing nicht belegt |
| 2 | SC-002 | Phrase Detection ≤ 2s | Phrase-Analysis existiert | ⚠️ Teilweise |
| 3 | SC-003 | Energy Match ≥ 85% | `energy.rs` — energy_profile | ⚠️ Teilweise |
| 4 | SC-004 | Key Sync ≥ 95% | `neural_sync_engine.rs` — key_sync | ⚠️ Teilweise |
| 5 | SC-005 | Drift ≤ 100ms/Track | Drift-Detection existiert | ⚠️ Teilweise |
| 6 | SC-006 | Multi-Deck Sync ≤ 200ms | Multi-Deck existiert | ⚠️ Teilweise |
| 7 | SC-007 | Tolerance Config ≤ 10ms | Settings existieren | ⚠️ Teilweise |
| 8 | SC-008 | Performance Metrics ≤ 16ms | `neural_sync_engine.rs` — metrics | ⚠️ Teilweise |

---

## Q23 — Spec 23: Mix History Analytics

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Transition Log ≥ 99% | `mix_history_analytics.rs` — log_transition | ❌ Offen — Kein Coverage-Check |
| 2 | SC-002 | History Load ≤ 1s | History-IO existiert | ⚠️ Teilweise |
| 3 | SC-003 | Energy Flow ≤ 50ms | Energy-Flow existiert | ⚠️ Teilweise |
| 4 | SC-004 | BPM Analysis ≤ 100ms | BPM-Analyse existiert | ⚠️ Teilweise |
| 5 | SC-005 | Key Distribution ≤ 50ms | Key-Distribution existiert | ⚠️ Teilweise |
| 6 | SC-006 | Pattern Detection ≤ 1s | Pattern-Matching existiert | ⚠️ Teilweise |
| 7 | SC-007 | Export Report ≤ 2s | Report-Export existiert | ⚠️ Teilweise |
| 8 | SC-008 | Data Retention ≥ 30 Tage | History-Cleanup existiert | ⚠️ Teilweise |

---

## Q24 — Spec 24: Smart Playlist Manager

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | Generation ≤ 5s für 500 Tracks | `smart_playlist.rs` — generate_playlist | ❌ Offen — Mock-Daten, kein Library-Query |
| 2 | SC-002 | Relevanz ≥ 85% | Match-Score-Verteilung prüfen | ❌ Offen |
| 3 | SC-003 | Transition Quality ≥ 70 | `smart_playlist.rs` — transition_prediction | ⚠️ Teilweise — Score existiert, Validierung fehlt |
| 4 | SC-004 | Energy Goals ≥ 80% Match | Energy-Flow-Match existiert | ⚠️ Teilweise |
| 5 | SC-005 | Harmonic ≥ 90% Camelot | Key-Compatibility existiert | ⚠️ Teilweise |
| 6 | SC-006 | Storage ≤ 5KB/Playlist | `smart_playlist.rs` — Playlist struct | ⚠️ Teilweise — Struct existiert, Größe nicht gemessen |
| 7 | SC-007 | Regeneration ≤ 2s | Regeneration existiert | ⚠️ Teilweise |
| 8 | SC-008 | User Adoption ≥ 3/monat | Nutzerstudie erforderlich | ❌ Offen |

---

## Q25 — Spec 25: Enhanced Harmonic Mixing

Quellabgleich der produktiven Wege (ohne Build, Laufzeitprüfung oder Messung):

| Anforderungen | Einstieg und Umsetzung |
|---|---|
| FR-001–005 | `ui/camelot-wheel.slint`, `ui/camelot-rings.svg`, `src/controller/camelot_wheel.rs` und `CamelotKey::relationship_to`. 24 Positionen, zwei Ringe, sieben Vorschläge und gerichtete chromatische Intervalle. |
| FR-006–008 | `src/controller/harmonic_finder.rs` und `ui/harmonic-finder.slint`. Quellen sind Deck A/B, Bibliotheksauswahl oder gewählte Tonart. Maximal 80 sichtbare Ergebnisse. Der normale Deckladeweg prüft den Zielzustand erneut. |
| FR-009–010 | `Library::key_distribution` und `ui/harmony-views.slint`. Der Nenner umfasst den ganzen Katalog. Manuell bestätigte Tonarten haben Vorrang. Die Balance ist die Shannon-Entropie der bekannten Tonarten, normiert auf 24 gleich häufige Klassen. Ohne bekannte Tonart bleibt sie unbestimmt. |
| FR-011–015 | Gemeinsame Navigation, Strategietipps, feste Tonartfarben, farbige Deckmarker und zentraler Modaldialog. Der Finder hält vier revisions- und profilgebundene Resultatlisten. Die Verteilung aktualisiert sich bei Änderungen der Tonart. |

| # | SC | Grenzwert | Nachweis | Status |
|---|---|---|---|---|
| 1 | SC-001 | 95 % erkennen die Tonart in höchstens 5 s | Natives Rad mit Deckmarkern | ❌ Offen — UI-Studie erforderlich |
| 2 | SC-002 | Suggestion ≥ 90% Smooth | Effektive Tonart und gerichtete Vorschläge | ❌ Offen — Hörbewertung erforderlich |
| 3 | SC-003 | Search ≤ 300ms für 5k Tracks | Track-Finder existiert | ⚠️ Teilweise |
| 4 | SC-004 | Key Stats ≥ 100% Precision | Key-Distribution existiert | ⚠️ Teilweise |
| 5 | SC-005 | Novel Understanding ≥ 80% | UX-Test erforderlich | ❌ Offen |
| 6 | SC-006 | Wheel Interact ≤ 50ms | Natives Slint-Rad | ❌ Offen — Kein UI-Timing |
| 7 | SC-007 | Smoothness ≥ 40% Improve | Hörtest erforderlich | ❌ Offen |
| 8 | SC-008 | Adoption ≥ 60% /week | Nutzerstudie erforderlich | ❌ Offen |

---

## Zusammenfassung Gesamtstatus

| Kategorie | Anzahl | Status |
|-----------|--------|--------|
| Vollständig offen | 106 | ❌ |
| Blockiert durch G02 | 8 | ⏳ |
| Teilweise (Code existiert, keine Messung/Validierung) | 86 | ⚠️ |
| Mit Unit-Test belegt | 0 | ✅ |
| Mit Unit-Test + Messung belegt | 0 | ✅ |

**Total:** 200 SC geprüft, 0 vollständig belegt.

### Wichtige Hinweise

1. **Unit-Tests ≠ SC-Abdeckung:** Unit-Tests in den Implementierungsmodulen prüfen API-Korrektheit, decken aber keine SC mit Zeitgrenzen, Benutzerquoten oder Echtzeit-Messungen ab.

2. **Hardware-Latenz:** SC für Echtzeit-Latenz (MIDI, Audio, UI) benötigen native Hardware-Tests unter Last, nicht nur Unit-Tests.

3. **Nutzerstudien:** SC mit Benutzerquoten (95%, 90%, 60%) erfordern echte Nutzerstudien, die headless nicht simuliert werden können.

4. **G02-Blockade:** Streaming-Integration (Spec 05) ist ohne Provider-SDKs (Spotify, SoundCloud, TIDAL) nicht testbar.

5. **Messgeräte erforderlich:** FPS-Messung, Latenz-Timer, Memory-Profiler, FPS-Capture sind für die meisten Zeit-SC notwendig.

6. **Referenz-Korpus:** BPM/Key/Beat-Genauigkeit erfordert annotierte Referenzdaten mit bekannten Ground-Truth-Werten.

---

## Nächste Schritte

1. **Q24/Q25 prioritär:** P24b und P25b sind neu implementiert — Timing-SC benötigen zusätzliche Benchmarks.
2. **G02 klären:** Provider-Zugänge beschaffen oder API-Mocks für Q05-Tests erstellen.
3. **Messinstrumente aufbauen:** FPS-Timer, Latenz-Messer, Memory-Profiler in test_support.
4. **Referenz-Korpus beschaffen:** Genre-annotierte Tracks für BPM/Key/Beat-Genauigkeit.
