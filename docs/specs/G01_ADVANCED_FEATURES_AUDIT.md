# G01 – Abgleich fortgeschrittener Audio- und Bibliotheksfunktionen

Quellstand `1d39d7a`, statischer Abgleich am 08.11.2026. Die einzelnen FR sind anhand der unten genannten vorhandenen Grundlagen und der [bisherigen Bestandsanalyse](MISSING_FEATURES_ANALYSIS.md) eingeordnet. „Teilweise“ bedeutet vorhandenen Teilbaustein; „offen“ bedeutet fehlenden vollständigen Funktions- oder Akzeptanznachweis, nicht zwingend das Fehlen jedes Teilbausteins. Bei Specs 22–25 verweist die Kurzbezeichnung auf die Originalüberschrift und alle zugehörigen Unterpunkte im [Anforderungsregister](SPEC_REQUIREMENTS_MATRIX.md).

Alle Erfolgskriterien SC-001–008 der jeweiligen Spec bleiben ohne passende Messung und Nutzer-/Hör-/Geräteabnahme offen. Der dokumentierte Workspace-Test auf `b783a98` ergab 504 bestandene und sechs ignorierte Tests; danach wurden Dokumente geändert.

Der [Messplan für Specs 9, 22, 24 und 25](G01_SPEC09_22_24_25_MEASUREMENT_PLAN.md) konkretisiert Empfehlungs- und Übergangskriterien.

Der [Messplan für Specs 10, 11 und 12](G01_SPEC10_11_12_MEASUREMENT_PLAN.md) konkretisiert unter anderem die Mastering-Kriterien.

Der [Messplan für Specs 18 und 23](G01_SPEC18_23_MEASUREMENT_PLAN.md) konkretisiert unter anderem Session-History-Kriterien.

## Spec 10: Audio Mastering

### Lokaler Masterpfad vor gemeinsamer Abnahme

| Anforderungen | Implementierter Desktop-/Audiopfad |
|---|---|
| FR-001–004 | Gemeinsamer Stereo-Kompressor mit Threshold, Ratio, Attack, Release, Knee und Makeup. Drei separat einstellbare Kompressoren verwenden komplementäre Frequenzbereiche mit nominalen Trennfrequenzen 250 Hz und 4 kHz. Die Programmsumme läuft abschließend durch einen gekoppelten Peak-Limiter mit Schwelle, Ceiling, Release und 0–5 ms Lookahead. [Dynamik](../../src/playback/master_dynamics.rs) · [DSP-Stufen](../../src/playback/master_stages.rs) |
| FR-005–007, FR-016–017 | Einstellbare M/S-Breite und Side-Gain, frequenz- und gainregelbare Low-/High-Shelves, parametrisches Mittenband und regelbarer Sättigungseffekt. Kompressor, EQ, Multiband, Stereobreite und Exciter können beliebig angeordnet werden. Der Schutzlimiter bleibt am Ende. Die Stufen arbeiten in Gleitkomma; trockene und bearbeitete Pfade verwenden dieselbe eingestellte Lookahead-Verzögerung. |
| FR-008, FR-013–014 | Sechs editierbare Ausgangspresets für Club, Festival, Radio, Streaming, Lounge und Outdoor, vier benutzerspezifische Speicherplätze pro Bibliothek, Bypass und Wiederherstellung beim regulären Schließen. Die Werkseinstellungen sind Startwerte. Die erzielte Lautheit hängt vom Musikmaterial ab und ist noch zu messen. [Bedienung](../../ui/mastering.slint) · [Persistenz](../../src/library_store/mixer_session.rs) |
| FR-009–012, FR-015 | Eingangs- und Ausgangs-Sample-Peak, tatsächliche Gain Reduction von Kompressor und Limiter, momentane LUFS, True Peak mit Überlastanzeige und ein logarithmisch gruppiertes Stereospektrum von 20 Hz bis höchstens zur Nyquist-Frequenz. LUFS, True Peak und FFT verwenden das tatsächliche Post-Limiter-Programmsignal. Der Analysethread verarbeitet die PCM-Blöcke abseits des Audiocallbacks. Messlücken setzen die Auswertung zurück. [Meter](../../src/playback/master_meter.rs) |

Der Recorder erhält den bearbeiteten Master. Die separaten PFL-Kanäle durchlaufen die Masteringstufen nicht. Der Audiocallback legt keine neuen PCM-Puffer an. Die Meterwarteschlange fasst 64 Blöcke mit je 256 Stereoframes (128 KiB PCM-Nutzlast), der Lookahead-Ring höchstens 5 ms Stereo zuzüglich eines Frames. Die FFT-Arbeitsbereiche entstehen beim ersten Öffnen des Panels im Hintergrund. Tests, Benchmarks, Build und CI sind pausiert. Die Referenzmessungen für SC-001–008, Abhörprüfung, Geräte-Latenz und UI-Bildrate bleiben offen. [Messplan](G01_SPEC10_11_12_MEASUREMENT_PLAN.md)

### Historischer Abgleich vom 08.11.2026

Deck-EQ und Peakmeter existieren. Die integrierte Track-Lautheits-/True-Peak-Analyse ist kein Live-Master-LUFS- oder True-Peak-Meter und keine Mastering-Kette. Quellen: [mixer_dsp.rs](../../src/mixer_dsp.rs), [peak_meter.rs](../../src/peak_meter.rs); [Originalspec](10-audio-mastering/spec.md).

| ID | Anforderung / Originalüberschrift | Status |
|---|---|---|
| FR-001 | System MUST provide master channel compressor with threshold, ratio, attack, release, knee, makeup gain | Offen: Master-Kompressor mit allen Parametern nicht nachgewiesen. |
| FR-002 | System MUST provide master channel limiter with threshold, release, ceiling, look-ahead | Offen: Master-Limiter inklusive Look-ahead nicht nachgewiesen. |
| FR-003 | System MUST provide multiband compressor with 3 bands: Low (20-250Hz), Mid (250-4kHz), High (4-20kHz) | Offen: dreibandiger Master-Kompressor nicht nachgewiesen. |
| FR-004 | System MUST allow independent threshold, ratio, attack, release per band | Offen: unabhängige Dynamikparameter pro Band nicht nachgewiesen. |
| FR-005 | System MUST provide stereo enhancer with width control (0-200%), side gain, mid-side processing | Offen: M/S-Stereo-Enhancer mit Width/Side-Gain nicht nachgewiesen. |
| FR-006 | System MUST provide master EQ with 3-band parametric: Low, Mid, High shelves with gain and frequency controls | Teilweise: Deck-EQ vorhanden; parametrierbarer Master-EQ nicht nachgewiesen. |
| FR-007 | System MUST provide harmonic exciter for adding warmth/brightness | Offen: Master-Exciter nicht nachgewiesen. |
| FR-008 | System MUST include venue presets: Club, Festival, Radio, Streaming, Lounge, Outdoor | Offen: sechs Venue-Mastering-Presets nicht nachgewiesen. |
| FR-009 | System MUST display real-time gain reduction meters for compressor and limiter | Offen: Gain-Reduction-Anzeigen für Master-Kompressor und -Limiter nicht nachgewiesen. |
| FR-010 | System MUST display LUFS loudness metering (-23 LUFS to 0 LUFS range) | Teilweise: Offline-Track-LUFS in audio_analyzer.rs; Live-Master-LUFS nicht nachgewiesen. |
| FR-011 | System MUST display real-time frequency spectrum analyzer (20Hz-20kHz) | Offen: Live-Master-Spektrumanzeige nicht nachgewiesen. |
| FR-012 | System MUST display true peak metering with overload indicators | Teilweise: Offline-Track-True-Peak für Gain; vorhandenes Live-Peakmeter beansprucht ausdrücklich keinen True-Peak-Nachweis. |
| FR-013 | System MUST allow saving and loading custom mastering presets | Offen: benutzerdefinierte Mastering-Presets nicht nachgewiesen. |
| FR-014 | System MUST support bypass toggle for A/B comparison | Offen: Bypass einer Mastering-Kette nicht nachgewiesen. |
| FR-015 | System MUST provide input/output level meters | Teilweise: Kanal-/Master-Sample-Peakmeter vorhanden; vollständige Mastering-Eingangs-/Ausgangsmeter fehlen als Nachweis. |
| FR-016 | System MUST implement proper gain staging to prevent clipping between stages | Teilweise: einzelne Gain-/Headroom-Maßnahmen vorhanden; Clippingfreiheit zwischen allen Masteringstufen nicht belegt. |
| FR-017 | System MUST support processing chain reordering (compressor → EQ → limiter, etc.) | Offen: veränderbare Reihenfolge einer Mastering-Kette nicht nachgewiesen. |

SC-001–008: offen; Originalkriterien und Unterpunkte im [Register](SPEC_REQUIREMENTS_MATRIX.md).

## Spec 22: Neural Sync

Beat-/Bar-Sync und manuell angelegte Grid-Daten sind vorhandene Grundlagen; erkannte musikalische Phrasen und intelligente Vorschläge sind damit nicht belegt. Quellen: [phase_sync.rs](../../src/phase_sync.rs), [beatgrid.rs](../../src/beatgrid.rs); [Originalspec](22-neural-sync-engine/spec.md).

| ID | Anforderung / Originalüberschrift | Status |
|---|---|---|
| FR-022-001 | Track Analysis | Teilweise: BPM/Key und manuelles Grid vorhanden; Phrasen, Energiewerte und Confidence nicht belegt. |
| FR-022-002 | Phrase Detection | Offen: automatische Phrase-Klassifikation aus Energie, Spektren und Wiederholung fehlt als Nachweis. |
| FR-022-003 | Sync Suggestion Generation | Offen: Syncvorschläge mit exakten Positionen und Einzelbewertungen nicht nachgewiesen. |
| FR-022-004 | Suggestion Ranking | Offen: Ranking nach Phrase, Energie, Key und Nähe nicht nachgewiesen. |
| FR-022-005 | Visual Phrase Display | Teilweise: Wellenform und Gridmarker vorhanden; erkannte Phrasenregionen und Beschriftung nicht belegt. |
| FR-022-006 | Auto Sync Application | Teilweise: konventioneller Sync vorhanden; Anwendung eines höchstbewerteten Phrasenvorschlags nicht belegt. |
| FR-022-007 | Sync Modes | Teilweise: Beat-/Bar-Modus vorhanden; Phrase und Smart fehlen als Nachweis. |
| FR-022-008 | Real-Time Phrase Tracking | Teilweise. [Controller](../../src/controller/phrase_guide.rs) und [Phrasenübersicht](../../ui/phrase-guide.slint) zeigen für A/B Phrasentyp, Taktposition oder Resttakte, Sekunden und nächste Phrase. Native Abnahme offen. |
| FR-022-009 | Energy Matching | Offen: Energietoleranz, Kurven und Warnungen nicht nachgewiesen. |
| FR-022-010 | Key Sync Integration | Offen: Key-Kompatibilität als Vorschlagsgewichtung nicht nachgewiesen. |
| FR-022-011 | Phrase Alignment Scoring | Offen: Phrasen-/Übergangs-Scoring nicht nachgewiesen. |
| FR-022-012 | Sync Tolerance Settings | Offen: getrennte und globale Toleranzen nicht nachgewiesen. |
| FR-022-013 | Performance Metrics | Offen: Phrasenanalyse- und Vorschlagsmetriken nicht nachgewiesen. |
| FR-022-014 | Waveform Rendering | Teilweise: Wellenform vorhanden; geforderte Phrasenannotation und Darstellung nicht belegt. |
| FR-022-015 | Settings Persistence | Offen: Persistenz der Neural-Sync-Einstellungen nicht nachgewiesen. |

**Nachtrag vom 13.12.2026 zu P22b.1**

Die Anzeige zählt den laufenden Takt mit. Bei Takt 9 von 16 wechselt der Zähler auf −8. Der gemeinsame Schalter bleibt während der Sitzung erhalten und wirkt auch im pausierten Zustand. Der Controller verwendet die vorhandenen Grid- und Phrasengrenzen. Die Tests stehen in `controller::phrase_guide::tests` und `tests/ui_layout.rs` unter `phrase_guide_switches_both_frozen_counters_without_a_playback_tick`.

Die Factory erkennt [P22a](FACTORY_SLICES.json) erst nach Abschluss aller drei Teilschritte an. In [state.json](../../.software-factory/state.json) steht nur G01 als laufend. Die [offenen Entscheidungen und Einzelprüfungen](G01_DECISIONS_AND_MEASUREMENT.md) verhindern eine Bestätigung von G01. Der Stand im Fortschrittstext des Plans ersetzt keine Abschlussnachweise. Dieser Nachtrag zum Zähler erteilt keine Freigabe für P22b.1 oder FR-022-009.

SC-001–008: offen; Originalkriterien und Unterpunkte im [Register](SPEC_REQUIREMENTS_MATRIX.md).

## Spec 23: Mix History Analytics

Die trackbezogene History speichert Zähler und letzten Zeitpunkt, jedoch nicht alle spezifizierten Sessions und Übergangsereignisse. Quellen: [library.rs](../../src/library.rs), [library_store.rs](../../src/library_store.rs); [Originalspec](23-mix-history-analytics/spec.md).

| ID | Anforderung / Originalüberschrift | Status |
|---|---|---|
| FR-023-001 | Session Creation | Offen: automatische/manuelle Mix-Sessionerstellung ist nicht nachgewiesen. |
| FR-023-002 | Session Metadata | Offen: Session-ID, Name, Start/Ende, Venue, Hörer und Aufnahmeverknüpfung fehlen als nachgewiesener Sessionvertrag. |
| FR-023-003 | Transition Recording | Lokal implementiert für eindeutige Deckwechsel mit Quell-/Zieltrack, Zeitpunkt, Faderverlauf und optionaler Bewertung. Effekte und Bewegungen auf A/B werden heuristisch zugeordnet. Praktische Prüfung offen. |
| FR-023-004 | Quality Scoring Algorithm | Offen: heuristische Qualitätsbewertung mit den geforderten Eingaben nicht nachgewiesen. |
| FR-023-005 | Session Statistics | Sitzungsbezogene BPM- und Energiedaten sowie paginierte Genreanteile, Übergangsarten und meistgespielte Tracks sind angebunden. Gemeinsame Prüfung offen. |
| FR-023-006 | Session List Display | Offen: Sitzungsliste mit Spec-Anzeigen nicht nachgewiesen. |
| FR-023-007 | Session Filtering | Offen: Filter auf Sessionmetadaten und Qualität nicht nachgewiesen. |
| FR-023-008 | Session Sorting | Offen: Sortierung der Sessions nach den vier Kriterien nicht nachgewiesen. |
| FR-023-009 | Detailed Transition View | Detailansicht mit beiden Tracks, Technik, Zeitpunkt, Dauer und vorhandenen BPM-, Tonart- und Qualitätswerten. Sichtprüfung offen. |
| FR-023-010 | Session Deletion | Offen: Sessionlöschung mit Aufnahme-Erhaltungsoption nicht nachgewiesen. |
| FR-023-011 | Overall Statistics | Offen: spezifizierte sessionübergreifende Statistik nicht nachgewiesen. |
| FR-023-012 | Data Export | Offen: JSON-/CSV-/PDF-Sessionexport nicht nachgewiesen. |
| FR-023-013 | Session Replay | Offen: visuelles Session-Replay und Laden aus History nicht als gesamter Vertrag nachgewiesen. |
| FR-023-014 | Data Persistence | Teilweise: lokale trackbezogene History wird persistiert; sie speichert pro Track letzten Zeitpunkt/Zähler/Deck, keine chronologische Folge aller Sessionübergänge. Session-Retention und Backup/Restore gesondert. |
| FR-023-015 | Performance Tracking | Offen: langfristige Qualitäts-, Genre- und Techniktrends nicht nachgewiesen. |

SC-001–008: offen; Originalkriterien und Unterpunkte im [Register](SPEC_REQUIREMENTS_MATRIX.md).

## Spec 24: Smart Playlist Manager

Smart Crates mit Textsuche und persistente Crates existieren; automatische sequenzierte Playlists und Empfehlungen sind dadurch nicht belegt. Quellen: [crates.rs](../../src/crates.rs), [library.rs](../../src/library.rs); [Originalspec](24-smart-playlist-manager/spec.md).

| ID | Anforderung / Originalüberschrift | Status |
|---|---|---|
| FR-024-001 | Playlist Types | Offen: fünf spezifizierte generierte Playlisttypen nicht nachgewiesen. |
| FR-024-002 | Playlist Criteria | Teilweise: Crate-Suchtext vorhanden; kombinierte BPM-/Key-/Genre-/Rating-/Energiekriterien nicht belegt. |
| FR-024-003 | Track Filtering | Teilweise: Textsuche und Verfügbarkeitsdaten vorhanden; geforderte kombinierte Kriterien nicht vollständig belegt. |
| FR-024-004 | Track Sequencing | Offen: spezifizierte Sequenzierung nach Energie, Key, BPM, Genre und Mood nicht nachgewiesen. |
| FR-024-005 | Energy Flow Patterns | Offen: vier Energieverlaufsmuster nicht nachgewiesen. |
| FR-024-006 | Track Recommendations | Offen: Top-10-Empfehlungen mit gewichteten Einzelgründen nicht nachgewiesen. |
| FR-024-007 | Match Indicators | Offen: Match-Badges und Gesamtscore nicht nachgewiesen. |
| FR-024-008 | Playlist Generation | Offen: Generierung persistenter geordneter Playlists aus Kriterien nicht nachgewiesen. |
| FR-024-009 | Playlist Storage | Teilweise: Crates persistieren; Typ, Kriterien, geordnete Track-IDs und Analysedaten nicht vollständig belegt. |
| FR-024-010 | Playlist Display | Teilweise: Crate-Namen/-Anzahl vorhanden; generierte Playlist-Metadaten und Energiegraph nicht belegt. |
| FR-024-011 | Track List View | Teilweise: Library-Trackliste und Deckladen vorhanden; geforderte Empfehlungsliste mit Bewertungs- und Übergangsdaten nicht belegt. |
| FR-024-012 | Playlist Regeneration | Offen: Regeneration mit gespeicherten Kriterien nicht nachgewiesen. |
| FR-024-013 | Playlist Analysis | Offen: Playlist-Energie-/BPM-Profil und Übergangsqualität nicht nachgewiesen. |
| FR-024-014 | Transition Quality Prediction | Offen: mehrdimensionale Übergangsprognose nicht nachgewiesen. |
| FR-024-015 | Playlist Deletion | Teilweise: Crates können gelöscht werden; Löschung einer generierten Smart Playlist mit Spec-Vertrag nicht belegt. |

SC-001–008: offen; Originalkriterien und Unterpunkte im [Register](SPEC_REQUIREMENTS_MATRIX.md).

## Spec 25: Enhanced Harmonic Mixing

Die Audioanalyse erzeugt Camelot-Codes, aber Wheel, Finder und vollständige Beziehungslogik sind nicht als End-to-End-Funktion belegt. Quellen: [audio_analyzer.rs](../../src/audio_analyzer.rs), [library.rs](../../src/library.rs); [Originalspec](25-enhanced-harmonic-mixing/spec.md).

| ID | Anforderung / Originalüberschrift | Status |
|---|---|---|
| FR-025-001 | Camelot Wheel Data Model | Teilweise: Camelot-Codes für Dur/Moll vorhanden; vollständiges Wheel-Modell mit Namen, Farben und Koordinaten nicht belegt. |
| FR-025-002 | Wheel Visualization | Offen: interaktives Camelot-Wheel und Deckmarkierung nicht nachgewiesen. |
| FR-025-003 | Key Compatibility Rules | Offen: Halbtonbeispiele und Vorrangregel sind nach Nutzerentscheidung berichtigt; die vollständige Implementierung der Kompatibilitätsregeln ist nicht nachgewiesen. |
| FR-025-004 | Transition Classification | Offen: Typ, Schwierigkeit, Beziehung und Beschreibung für Tonartpaare nicht nachgewiesen. |
| FR-025-005 | Compatible Keys List | Offen: sortierte Liste kompatibler Tonarten nicht nachgewiesen. |
| FR-025-006 | Track Finder | Offen: Key-basierter Bibliotheksfinder nicht nachgewiesen. |
| FR-025-007 | Track Finder Display | Offen: Finderanzeige mit Metadaten, Schwierigkeit und Laden nicht nachgewiesen. |
| FR-025-008 | Deck Integration | Teilweise: Decks und Key-Metadaten existieren; geforderte Wheel-/Finder-Integration nicht belegt. |
| FR-025-009 | Key Distribution Analytics | Offen: Verteilung und Top-5-Statistik aller 24 Tonarten nicht nachgewiesen. |
| FR-025-010 | Key Analyzer View | Offen: interaktive Key-Analyzer-Ansicht nicht nachgewiesen. |
| FR-025-011 | Mixing Strategy Tips | Offen: vier Strategiekategorien und Tipps nicht nachgewiesen. |
| FR-025-012 | View Modes | Offen: Wheel-, Finder- und Analyzer-Modi nicht nachgewiesen. |
| FR-025-013 | Interactive Elements | Offen: geforderte Wheel-/Finder-Interaktionen nicht nachgewiesen. |
| FR-025-014 | Color Coding | Offen: vollständige semantische Farbzuordnung nicht nachgewiesen. |
| FR-025-015 | Performance Optimization | Offen: spezifizierte Finder-/Analyzer-Caches und Reaktionszeiten nicht nachgewiesen. |

SC-001–008: offen; Originalkriterien und Unterpunkte im [Register](SPEC_REQUIREMENTS_MATRIX.md).
