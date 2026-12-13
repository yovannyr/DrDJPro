# Abgleich der Specs 1–25 mit DRDJPro-Rust

Fortführung: [Implementierungsplan für alle 25 Specs](IMPLEMENTATION_PLAN.md) mit [vollständigem FR-/SC-Register](SPEC_REQUIREMENTS_MATRIX.md).

## Aktualisierter Live-Bestand — 09.12.2026

Dieser Abschnitt ersetzt kein Einzelmessprotokoll. Er trennt zusätzliche
Quellmodule, die seit dem statischen Altstand hinzugekommen sind, von
belegbarer Desktop-Funktion.

**Vorhandene, aber nicht vollständig abgenommen:**

- `src/automix.rs` und `src/automix_override.rs` enthalten Scores,
  Crossfade-Zustände, Mixpläne, Overrides und Lern-Daten.
- `src/smart_playlist.rs` enthält Playlist-, Generator- und Mock-Track-Verträge.
- `src/tap_tempo.rs` enthält `BatchAnalysisScheduler`; die Batch-Verarbeitung
  ist als Simulation implementiert. Der Implementierungsplan verweist für G04
  auf `src/analysis_scheduler.rs`, diese Datei existiert jedoch nicht.
- `src/harmonie_wheel.rs` und `src/harmony_wheel_ui.rs` enthalten harmonische
  Daten- und UI-Bausteine.
- Die Library-, Sampler-, Mixer-, Cue-, Beatgrid- und Wiedergabemodule besitzen
  weiter ausgebaute Kontroll- und Unit-Testpfade.

**Nicht als End-to-End-Abnahme anzusehen:**

- Quellmodule ohne Aufruf aus dem Desktop-Controller oder der Slint-GUI.
- Mock-/Stub-Trackdaten, isolierte Engine-APIs und Unit-Tests ohne
  Persistenz-, Worker-, UI- und Echtzeitkopplung.
- Zeitversprechen ohne Release-Build, Plattform, Hardware, Referenzdaten und
  dokumentierte Rohwerte.
- Nutzerquoten und subjektive Qualitätsziele ohne Nutzerstudie.
- Controller-, DVS-, Hör-, Lautsprecher- und Liveprovider-Abnahmen ohne die
  dafür benötigten Systeme.

**Verbindlicher Status für diesen Plan:**

1. Ein FR bleibt offen, bis Quellpfad, Persistenz, UI/Controller, Recovery und
   relevante Tests für alle Unterpunkte belegt sind.
2. Ein SC bleibt offen, bis die unveränderte Zielgrenze mit reproduzierbaren
   Daten, Plattform und Stichprobe gemessen wurde.
3. Externe und native Gates werden als getrennte Blocker ausgewiesen.
4. Kein Test- oder Modulstatus wird als Feature-, Nutzer- oder
   Hardwareabnahme umgemeldet.

Stand: 08.11.2026; statischer Quellcodeabgleich gegen Git-HEAD `72ecf5e` und den vorgefundenen Arbeitsbaum. Die Specs stammen aus einer älteren Implementierung; ihre Statusangaben sind kein Nachweis für Rust. Diese Bestandsaufnahme dient einem späteren Implementierungsplan, legt aber keine Prioritäten oder Übernahme aller Anforderungen fest.

**Bewertung:** „Teilweise“ bedeutet vorhandene relevante Bausteine mit wesentlichen Lücken oder unbelegter Vollständigkeit. „Nicht gefunden“ bedeutet, dass bei der Quellcode- und UI-Recherche keine entsprechende End-to-End-Funktion nachgewiesen wurde; dies ist kein mathematischer Negativbeweis. Mehrteilige FR gelten erst bei Nachweis aller Teilanforderungen als erfüllt. Bei Specs 22–25 sind die FR-Nummern um die jeweilige Spec-Nummer ergänzt. Tests wurden für diesen Dokumentationsabgleich nicht neu ausgeführt. Quantitative Erfolgsziele und native Hardware-/Hörakzeptanz sind ohne passende Messungen nicht nachgewiesen.

## Übersicht

| Nr. | Spec | Status |
|---:|---|---|
| 1 | [Auto-Updates](1-auto-updates/spec.md) | Nicht gefunden |
| 2 | [Cloud-Sync](2-cloud-sync/spec.md) | Desktop und Server-Skript lokal implementiert, Abnahme offen |
| 3 | [BPM Detection](3-bpm-detection/spec.md) | Teilweise |
| 4 | [MIDI Controller](4-midi-controller/spec.md) | Teilweise |
| 5 | [Streaming Integration](5-streaming-integration/spec.md) | Nicht gefunden |
| 6 | [Key Detection](6-key-detection/spec.md) | Teilweise |
| 7 | [Advanced Waveform](7-advanced-waveform/spec.md) | Teilweise |
| 8 | [Video Mixing](8-video-mixing/spec.md) | Nicht gefunden |
| 9 | [AI Auto-Mix](9-ai-automix/spec.md) | Nicht gefunden |
| 10 | [Audio Mastering](10-audio-mastering/spec.md) | Teilweise |
| 11 | [DVS Control](11-dvs-control/spec.md) | Nicht gefunden |
| 12 | [Stem Control](12-stem-control/spec.md) | Nicht gefunden |
| 13 | [Library Management](13-library-management/spec.md) | Teilweise |
| 14 | [Recording System](14-recording-system/spec.md) | Nicht gefunden |
| 15 | [Live Streaming](15-live-streaming/spec.md) | Nicht gefunden |
| 16 | [Performance Pads](16-performance-pads/spec.md) | Teilweise |
| 17 | [Beat Grid & Sync](17-beat-grid-sync/spec.md) | Teilweise |
| 18 | [Live Remix Engine](18-live-remix-engine/spec.md) | Nicht gefunden |
| 19 | [Sampler Section](19-sampler-section/spec.md) | Teilweise |
| 20 | [Multi-Deck Control](20-multi-deck-control/spec.md) | Teilweise |
| 21 | [Track Preparation](21-track-preparation/spec.md) | Teilweise |
| 22 | [Neural Sync Engine](22-neural-sync-engine/spec.md) | Teilweise |
| 23 | [Mix History Analytics](23-mix-history-analytics/spec.md) | Teilweise |
| 24 | [Smart Playlist Manager](24-smart-playlist-manager/spec.md) | Teilweise |
| 25 | [Enhanced Harmonic Mixing](25-enhanced-harmonic-mixing/spec.md) | Teilweise |

## Einzelanalyse

### 1. [Auto-Updates](1-auto-updates/spec.md) — Nicht gefunden

**Vorhanden:** Kein Update-Check, Download oder Installer nachgewiesen.

**Lücken und Prüfbedarf:** FR-001–013: automatischer und manueller Check, Benachrichtigung, Fortschritt, Integritätsprüfung, Installation, Fehler, Kanäle und Datenerhalt.

**Quellnachweise:** [Cargo.toml](../../Cargo.toml), [src/main.rs](../../src/main.rs).

### 2. [Cloud-Sync](2-cloud-sync/spec.md) — Lokaler Implementierungsstand

**P02a** Im Cloud-Dialog meldet sich der Nutzer per E-Mail-Code an und wählt die Kategorien. Die Supabase-Funktionen ordnen Daten dem angemeldeten Konto zu. Der Desktop verwaltet Gerätekennung und letzten Abgleich. Manuelle und zeitgesteuerte Übertragung nutzen denselben Hintergrunddienst.

**P02b** Die lokale Warteschlange erfasst Änderungen pro Konto und Kategorie. Automatische Wiederholungen, Status und Zähler begleiten den Abgleich. Bei Konflikten entscheiden Änderungszeit und Gerätekennung. Eine Löschung hat Vorrang vor einer überholten Änderung. Die Übernahme in die lokale Bibliothek erfolgt ausdrücklich. Audio bleibt lokal. Titel ohne passende Datei erscheinen als fehlend und lassen sich später zuordnen. Die App öffnet keine vom anderen Gerät gelieferten Pfade.

**Betrieb** Für die Einrichtung sind die [Mixer-](2-cloud-sync/supabase-mixer.sql), [Set-](2-cloud-sync/supabase-playlists.sql) und [Katalogfunktionen](2-cloud-sync/supabase-catalog.sql) im eigenen Supabase-Projekt erforderlich. Der Stand vom 12.12.2026 ist lokal und ungeprüft. [Desktopanbindung](../../src/controller/cloud_sync.rs) · [Katalog](../../src/controller/cloud_sync/local/catalog.rs) · [Einstellungen](../../src/library_store/cloud_settings.rs)

### 3. [BPM Detection](3-bpm-detection/spec.md) — Lokal implementiert, Abnahme offen

**P03a** Die [Dateianalyse](../../src/audio_analyzer.rs) sucht zwischen 40 und 240 BPM. Sie vergleicht den Puls mit seinen Unterteilungen und gleicht ihn mit [Bass- und Breitbandhistogrammen](../../src/audio_analyzer/tempo_histogram.rs) ab. Der Basspfad nutzt einen 200-Hz-Tiefpass. Die [Beatmarken](../../src/audio_analyzer/beat_events.rs) folgen gemessenen Anschlägen. Bei ausreichender Übereinstimmung der Abstände passt sich die Suche abschnittsweise dem lokalen Tempo an. Eine fehlende oder mehrdeutige Pulsphase kann Lücken lassen. Die Schätzung umfasst Tempoklasse, Taktart und eine unkalibrierte Konfidenz.

**P03b** In [Prepare](../../ui/library.slint) lassen sich Titel markieren und nacheinander analysieren. Die Anzeige nennt Titelnummer, Einzel- und Gesamtfortschritt, geschätzte Restzeit sowie Erfolge und Fehler. Die Bibliothek speichert die Analyse getrennt von der manuellen BPM-Korrektur im Beatgrid. Die Korrektur gilt beim nächsten Laden. Für geladene Decks gibt es [Track-Tap](../../src/controller/track_tap.rs) ab vier gleichmäßigen Taps. Nach fünf Sekunden Pause beginnt die Zählung neu.

**Stand vom 12.12.2026** Die Implementierung ist lokal. Die Messziele für Erkennungsqualität, Laufzeit und Stabilität bleiben bis zur gemeinsamen Abnahme offen. Der [frühere Einzelabgleich](G01_SPEC03_BPM_AUDIT.md) beschreibt einen älteren Quellstand.

### 4. [MIDI Controller](4-midi-controller/spec.md) — Lokal implementiert, Abnahme offen

Der [MIDI-Editor](../../ui/midi-mapping.slint) unterstützt Learn mit zehn Sekunden Wartezeit und direkte Zuweisungen für Noten, CC und Pitch Bend. [Profile](../../src/controller/midi_mapping/profile.rs) enthalten Deck-, Mixer- und Pad-Belegungen für DDJ-400, DDJ-SB3 und Party Mix. Eigene Belegungen haben Vorrang. Die LED-Ausgabe folgt dem aktuellen Mapping und ist für unbekannte Geräte zunächst aus. Die [Portverwaltung](../../src/controller/midi_mapping/ports.rs) verarbeitet bis zu 16 eindeutig benannte Eingänge separat. Der MC4000 behält seine eigene Anbindung. Gleichnamige, nicht eindeutig unterscheidbare Anschlüsse, physische LED-Zustände und Durchsatz bleiben bei der Abnahme zu berücksichtigen.

Die MIDI-Adressen stammen aus den Tabellen zum [DDJ-400](https://downloads.support.alphatheta.com/software_info/dj-controllers/DDJ-400/DDJ-400_MIDI_Message_List_E1.pdf), [DDJ-SB3](https://www.pioneerdj.com/-/media/pioneerdj/software-info/controller/ddj-sb3/ddj-sb3_midi_message_list_j2.pdf) und dem [Party-Mix-Profil](https://sources.debian.org/src/mixxx/2.5.0%2Bdfsg-3/res/controllers/Numark-Party-Mix.midi.xml).

### 5. [Streaming Integration](5-streaming-integration/spec.md) — Katalog lokal umgesetzt, Deck-Audio offen

Der [Katalog](../../src/controller/stream_catalog/online.rs) verbindet Spotify, SoundCloud und TIDAL per OAuth mit PKCE. Er verwendet den verschlüsselten Tresor, erneuert Tokens und unterstützt Abmeldung, parallele Abfragen, persönliche Playlists, Metadaten, Cover, Filter, Folgeseiten, Verfügbarkeitshinweise und begrenzte Zwischenspeicherung. Spotify wird bei mehreren verbundenen Diensten ohne Freigabe zur gemeinsamen Katalogsuche separat ausgewählt.

**Grenzen** Die [Einrichtung](5-streaming-integration/Einrichtung.md) beschreibt App-Registrierungen und Rücksprungadressen. Die Titelseite öffnet sich beim Anbieter. Für FR-007, FR-010 und den Wiedergabeteil von FR-011 fehlen die freigegebenen Partnerzugänge und die native Audioanbindung. Keine Laufzeit- oder Providerabnahme am 12.12.2026.

### 6. [Key Detection](6-key-detection/spec.md) — Teilweise

**Vorhanden:** 12-Klassen-Chroma, Dur-/Moll-Profilkorrelation und Camelot-Code werden berechnet und gespeichert; synthetische Profiltests vorhanden.

**Lücken und Prüfbedarf:** FR-001–002, 013–016 teilweise. FR-003–012 und 017: andere Notationen, Confidence, Wheel, Kompatibilität, Empfehlungen, manuelle Korrektur und Chromagramm-Anzeige. Genauigkeit mit echter Musik nicht nachgewiesen.

**Quellnachweise:** [src/audio_analyzer.rs](../../src/audio_analyzer.rs), [src/track_metadata.rs](../../src/track_metadata.rs).

### 7. [Advanced Waveform](7-advanced-waveform/spec.md) — Teilweise

**Vorhanden:** Übersichts- und Detailwellenform, frequenzabhängige Farben, Playhead, Navigation sowie Grid-/Cue-Darstellung vorhanden.

**Lücken und Prüfbedarf:** FR-004, 006, 014–016 teilweise. FR-001–003, 005, 007–013, 017–018: RMS/Peak, sieben Frequenzbänder, alle Farbschemata, Phrasenmarker, Spektrogramm mit FFT/Skalen/Crosshair, Live-Spektrum, Tooltips und PNG-Export.

**Quellnachweise:** [src/waveform.rs](../../src/waveform.rs), [src/waveform_color.rs](../../src/waveform_color.rs), [src/beatgrid.rs](../../src/beatgrid.rs), [ui/app.slint](../../ui/app.slint).

### 8. [Video Mixing](8-video-mixing/spec.md) — Nicht gefunden

**Vorhanden:** Kein Video-Deck oder Video-Compositing nachgewiesen; ein Audio-Containerdecoder ist kein Videodecoder.

**Lücken und Prüfbedarf:** FR-001–020: Videoformate, zwei Decks, Crossfade, Effekte, Chroma Key, Übergänge, Layouts, synchrones Audio, Vorschau und Capture. 1080p/30 FPS nicht gemessen.

**Quellnachweise:** [Cargo.toml](../../Cargo.toml), [src/audio_formats.rs](../../src/audio_formats.rs).

### 9. [AI Auto-Mix](9-ai-automix/spec.md) — Nicht gefunden

**Vorhanden:** BPM-/Key-Analyse und manueller Deck-Sync sind nur Grundlagen.

**Lücken und Prüfbedarf:** FR-001 teilweise; FR-002–017: Energie-/Genreanalyse, Kompatibilität, Sequenzplanung, automatische Übergänge, Override, Planeditor/-speicherung und Lernen.

**Quellnachweise:** [src/audio_analyzer.rs](../../src/audio_analyzer.rs), [src/sync_control.rs](../../src/sync_control.rs).

### 10. [Audio Mastering](10-audio-mastering/spec.md) — Teilweise

**Vorhanden:** Deck-EQ, Gain, Ausgang und Pegelanzeigen vorhanden, aber keine dedizierte Mastering-Kette. Track-Lautheitsanalyse ist kein Live-LUFS-Meter.

**Lücken und Prüfbedarf:** FR-015–016 nur teilweise. FR-001–014 und 017: Master-Kompressor/Limiter, Multiband, Stereo-Enhancer, Master-EQ, Exciter, Presets, Gain-Reduction/LUFS/True-Peak/Spektrum, Bypass und Umordnung. Headroom ist kein Limiter.

**Quellnachweise:** [src/mixer_dsp.rs](../../src/mixer_dsp.rs), [src/peak_meter.rs](../../src/peak_meter.rs), [src/render_bus.rs](../../src/render_bus.rs), [src/audio_analyzer.rs](../../src/audio_analyzer.rs).

### 11. [DVS Control](11-dvs-control/spec.md) — Nicht gefunden

**Vorhanden:** Jog/Platter und Reverse sind vorhanden, jedoch kein Timecode-Eingang oder Decoder.

**Lücken und Prüfbedarf:** FR-001–017: Vinylformate, Positions-/Geschwindigkeits- und Scratch-Erkennung, Kalibrierung, Signalqualität, Recovery, Modi und RPM.

**Quellnachweise:** [src/controller.rs](../../src/controller.rs), [src/mc4000.rs](../../src/mc4000.rs).

### 12. [Stem Control](12-stem-control/spec.md) — Nicht gefunden

**Vorhanden:** Kein Separationsmodell, Stem-Cache oder synchroner Stem-Audiopfad nachgewiesen.

**Lücken und Prüfbedarf:** FR-001–017: Extraktion, vier Stimmen, Einzelpegel/Mute/Solo, Effekte und Cue, Wellenformen, Presets, Export, Batch und Cache.

**Quellnachweise:** [Cargo.toml](../../Cargo.toml), [src/deck_render.rs](../../src/deck_render.rs).

### 13. [Library Management](13-library-management/spec.md) — Teilweise

**Vorhanden:** Persistente Bibliothek, verschachtelte Crates, Mitgliedschaften, textbasierte Smart Crates, Suche/Sortierung und einfache Historie vorhanden. Die Historie führt bereits Wiedergabezähler und letzten Wiedergabezeitpunkt; siehe [G01-Bestandsnachweis](G01_BASELINE_EVIDENCE.md).

**Lücken und Prüfbedarf:** FR-001–004, 006, 008, 011–014 nur teilweise: Crates sind keine nachgewiesenen vollständig geordneten Playlists; Smart Crates nutzen Textsuche statt allgemeiner AND/OR-Regeln. Suche erfasst Titel, Artist, Album, Namen und Pfad, nicht alle Felder. Offen/nicht belegt FR-005, 007, 009–010, 015–017: Filter, vollständiger Metadateneditor, Farben, Gesamtdauer, M3U/PLS und Duplikaterkennung; Grid-Ansicht und vollständige Sortierung prüfen.

**Quellnachweise:** [src/library.rs](../../src/library.rs), [src/crates.rs](../../src/crates.rs), [src/library_store.rs](../../src/library_store.rs).

### 14. [Recording System](14-recording-system/spec.md) — Nicht gefunden

**Vorhanden:** Kein Audioaufnahme-/Encoderpfad oder Aufnahmekatalog nachgewiesen.

**Lücken und Prüfbedarf:** FR-001–017: WAV/MP3/FLAC, Quellen/Qualität, Pause, Split, Fortschritt, Tags, Speicherwarnung und Verwaltung. Masterausgabe und History sind keine Aufnahme.

**Quellnachweise:** [src/render_bus.rs](../../src/render_bus.rs), [Cargo.toml](../../Cargo.toml).

### 15. [Live Streaming](15-live-streaming/spec.md) — Nicht gefunden

**Vorhanden:** Kein RTMP-/Plattform-Streaming mit Encoder, Chat oder Overlays nachgewiesen.

**Lücken und Prüfbedarf:** FR-001–017 einschließlich Schlüsselverwaltung, Qualitätsstufen, Statistiken, Reconnect und Sessionhistorie. Von Musikprovider-Streaming in Spec 5 unterscheiden.

**Quellnachweise:** [Cargo.toml](../../Cargo.toml).

### 16. [Performance Pads](16-performance-pads/spec.md) — Teilweise

**Vorhanden:** Acht GUI-/Keyboard-Hot-Cues pro Deck; MC4000-App-Modi Hot Cue und Sampler mit vier physischen Pads pro Deck. Gespeicherte Loops und Beat-Jump-Bausteine existieren separat.

**Lücken und Prüfbedarf:** FR-001–005, 011 und 015 teilweise. FR-006–010, 012–014, 016–017: vollständige Padmodi Roll, Slicer, Beat Jump, Saved Loop mit Längen, Sync-/Release-Semantik und Velocity. <10 ms und Verhalten bei Last nicht hardwaregemessen.

**Quellnachweise:** [src/hot_cues.rs](../../src/hot_cues.rs), [src/pad_mode.rs](../../src/pad_mode.rs), [src/saved_loops.rs](../../src/saved_loops.rs), [docs/GUI_COMPONENTS.md](../../docs/GUI_COMPONENTS.md).

### 17. [Beat Grid & Sync](17-beat-grid-sync/spec.md) — Teilweise

**Vorhanden:** Manuelles Grid mit BPM, Anker, Takt, Tempoänderungen und Warp; Quantisierung sowie Beat-/Takt-Ausrichtung und Deck-Sync vorhanden. Variable Tempo-Grids werden beim Phase-Sync abgewiesen.

**Lücken und Prüfbedarf:** FR-001–006, 008, 011–012, 014 teilweise; automatische BPM-Schätzung ist keine Beat-/Downbeat-Erkennung. Offen/nicht belegt FR-007, 009–010, 013, 015–017: Grid-Lock, vollständige Anzeigen, Track-Tap, explizite Reanalyse und 30-Minuten-Nachweis. UI-Schrittweiten separat prüfen.

**Quellnachweise:** [src/beatgrid.rs](../../src/beatgrid.rs), [src/phase_sync.rs](../../src/phase_sync.rs), [src/sync_control.rs](../../src/sync_control.rs), [src/controller.rs](../../src/controller.rs).

### 18. [Live Remix Engine](18-live-remix-engine/spec.md) — Nicht gefunden

**Vorhanden:** Grid, Loops und Deck-FX sind Grundlagen, aber keine Slice-/Arrangement-Engine.

**Lücken und Prüfbedarf:** FR-001–017: Slice-Modi, Bearbeitung, Anordnung, Patterns, Performance-Aufnahme, Slice-FX, Presets, Import/Export und Positionsanzeige. ±5 ms und lückenlose Übergänge nicht gemessen.

**Quellnachweise:** [src/looping.rs](../../src/looping.rs), [src/fx_chain.rs](../../src/fx_chain.rs).

### 19. [Sampler Section](19-sampler-section/spec.md) — Teilweise

**Vorhanden:** Vier simultane One-Shot-Slots, Laden/Play/Stop/Clear, Stop All, globaler Pegel und persistente Bank. Mono/Stereo, maximal 10 Sekunden und 480.000 Quellframes; Downsampling wird abgewiesen.

**Lücken und Prüfbedarf:** FR-004–005, 008, 012, 014–015, 017 teilweise: vier statt acht Stimmen; Headroom garantiert keine Clippingfreiheit des Masters, <10 ms nicht gemessen. FR-001–003, 006–007, 009–011, 013, 016: acht Pads, Loop, Einzelpegel, Browser/Kategorien, vollständige Anzeige, Loop All und acht Shortcuts.

**Quellnachweise:** [src/sampler.rs](../../src/sampler.rs), [docs/GUI_COMPONENTS.md](../../docs/GUI_COMPONENTS.md).

### 20. [Multi-Deck Control](20-multi-deck-control/spec.md) — Teilweise

**Vorhanden:** Zwei Decks mit Fadern, Gain, 3-Band-EQ, Crossfader, Master, Cue/Master-Kopfhörermix und Metern.

**Lücken und Prüfbedarf:** FR-001–005, 008–011, 013, 017 teilweise: kein 4-Deck-Modus oder belegtes frei zuweisbares Routing; Persistenz aller Mixerparameter unbestätigt. FR-006–007, 012, 014–016: Mute/Solo, Master-Limiter, Kanalreset, Clear Solos und vollständige Statusanzeige. Cue ist nicht gleich Solo.

**Quellnachweise:** [src/mixer_dsp.rs](../../src/mixer_dsp.rs), [src/cue_bus.rs](../../src/cue_bus.rs), [src/output_routing.rs](../../src/output_routing.rs), [src/controller.rs](../../src/controller.rs).

### 21. [Track Preparation](21-track-preparation/spec.md) — Teilweise

**Vorhanden:** BPM-/Key-Hintergrundanalyse, editierbares persistentes Grid, Hot Cues mit Editor und persistente Trackdaten.

**Lücken und Prüfbedarf:** FR-001, 003–009, 013–014, 016 teilweise; berechnete Gridlinien sind keine erkannten Beats mit Stärke. Offen/nicht belegt FR-002, 010–012, 015, 017 und Energie/Danceability aus 001: Confidence, manueller Key-/Metadateneditor, vollständiger Status/Grid-Lock, Reanalyse. Exakte Fortschritts- und Schrittweiten prüfen.

**Quellnachweise:** [src/audio_analyzer.rs](../../src/audio_analyzer.rs), [src/beatgrid.rs](../../src/beatgrid.rs), [src/hot_cues.rs](../../src/hot_cues.rs), [src/library_store.rs](../../src/library_store.rs).

### 22. [Neural Sync Engine](22-neural-sync-engine/spec.md) — Teilweise

**Vorhanden:** Konventionelles Beat-/Bar-Sync und manuelle Grid-/Downbeatdaten existieren.

**Lücken und Prüfbedarf:** FR-022-007 teilweise sowie grundlegende Bausteine von 001/005/006/014. Im vollständigen Umfang fehlen 001–006 und 008–015: Phrasenklassifikation/Confidence, Energieprofile, Vorschläge/Ranking, intelligente Syncpunkte, Phrase-/Smart-Modus, Metriken und Darstellung. Beat-/Bar-Sync ist keine Phrasenerkennung.

**Quellnachweise:** [src/phase_sync.rs](../../src/phase_sync.rs), [src/sync_control.rs](../../src/sync_control.rs), [src/beatgrid.rs](../../src/beatgrid.rs).

### 23. [Mix History Analytics](23-mix-history-analytics/spec.md) — Teilweise

**Vorhanden:** Einfache trackbezogene Wiedergabehistorie wird persistiert; Einträge werden pro Track verwaltet.

**Lücken und Prüfbedarf:** FR-023-014 teilweise. Offen 001–013, 015 und Rest von 014: Sessions, Übergänge/-kurven, Qualitätsbewertung, Statistiken, Replay, Export und Retention. Die History ist kein vollständiges chronologisches Eventlog und keine Audioaufnahme.

**Quellnachweise:** [src/controller.rs](../../src/controller.rs), [src/library.rs](../../src/library.rs), [src/library_store.rs](../../src/library_store.rs).

### 24. [Smart Playlist Manager](24-smart-playlist-manager/spec.md) — Teilweise

**Vorhanden:** Persistente Crates und Smart Crates mit textbasierter Suchabfrage existieren.

**Lücken und Prüfbedarf:** FR-024-003, 009–011, 015 nur als Grundlagen: Live-Textabfrage ist keine generierte geordnete Playlist mit Kriterien/Analysen. Offen 001–008, 012–014 und Rest von 009–011/015: Typen, Kriterien, Sequenzierung, Energy-Flow, Empfehlungen, Generierung, Regeneration und Prognosen.

**Quellnachweise:** [src/crates.rs](../../src/crates.rs), [src/library.rs](../../src/library.rs), [src/library_store.rs](../../src/library_store.rs).

### 25. [Enhanced Harmonic Mixing](25-enhanced-harmonic-mixing/spec.md) — Teilweise

**Vorhanden:** Tonartanalyse erzeugt Camelot-Codes als Datenbaustein von FR-025-001.

**Lücken und Prüfbedarf:** Rest von 001 und 002–015: Wheel, Beziehungsmodell, Track-Finder, Deck-Kompatibilität, Verteilungsanalyse, Tipps, Ansichten und Performance. Überschneidung mit Spec 6. Die Halbtonbeispiele wurden berichtigt; bei Überlappung von Perfect und Dramatic hat nach Nutzerentscheidung Perfect Vorrang, das Halbtonintervall wird zusätzlich angezeigt.

**Quellnachweise:** [src/audio_analyzer.rs](../../src/audio_analyzer.rs), [src/library.rs](../../src/library.rs).

## Hinweise für den späteren Implementierungsplan

1. Umfang und Akzeptanz pro Spec fachlich bestätigen. Alte Web-/Electron-Abhängigkeiten und Statusangaben sind keine Architekturvorgabe für Rust/Slint. Vorhandene Bausteine nicht mit bedienbaren End-to-End-Funktionen gleichsetzen.
2. Gemeinsame Grundlagen bündeln: Bibliothek/Metadaten (2, 5, 9, 13, 21, 23–25), BPM/Beatgrid (3, 7, 16–18, 21–22), Tonart/Kompatibilität (6, 9, 22, 24–25) und Mixer/Routing (10–12, 14–20). Datenmigration und persistente Kompatibilität einplanen.
3. Externe Entscheidungen gesondert klären: Providerrechte/API und Datenhaltung (2, 5, 15), Timecode-Formate (11), Modelle/Compute/Lizenzen (12, 22), Signierung und Plattformpakete (1). Alte technische Annahmen auf heutige Umsetzbarkeit prüfen.
4. Echtzeitpfade frei von blockierenden Operationen und unnötigen Allokationen halten; Timing, Thread-Sicherheit und Ressourcenbudget im Entwurf bewerten. Repräsentative Musik, reale Geräte, Langzeitläufe und Messungen ergänzen; synthetische Tests und ältere MC4000-Dokumentation sind keine neue Abnahme.
5. Messwerte, widersprüchliche Regeln und konkrete UI-Anforderungen vor Umsetzung als überprüfbare Akzeptanzkriterien klären. Nichtnachweis ist nicht gleich Fehlfunktion. Reihenfolge und Aufwand sind noch nicht festgelegt.
