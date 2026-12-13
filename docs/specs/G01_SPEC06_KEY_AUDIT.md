# G01 – Einzelabgleich Spec 6: Key Detection

Quellstand `7928de5`, statische Nachprüfung am 08.11.2026. [Spec 6](6-key-detection/spec.md) und das [Register](SPEC_REQUIREMENTS_MATRIX.md) bleiben für den vollständigen Wortlaut maßgeblich. Die Einstufungen belegen keine vollständige End-to-End- oder Nutzerabnahme. Der letzte Workspace-Test auf `b783a98` bestand mit 504 Tests und sechs ignorierten Tests; die nachfolgenden Commits änderten Dokumente, keinen Produktcode.

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | [audio_analyzer.rs](../../src/audio_analyzer.rs): Chroma-Aufbau und `estimate_key` im Analysepfad; Genauigkeit für Musik und Eingabegrenzen sind gesondert zu messen. |
| FR-002 | Teilweise | `camelot` in `audio_analyzer.rs`, Bibliothekszeile und Analysezusammenfassung in [controller.rs](../../src/controller.rs) zeigen Camelot-Schätzungen; vollständige Darstellung aller Fälle und Bedienwege prüfen. |
| FR-003 | Teilweise | In Prepare kann die erkannte Tonart mit traditionellem Notennamen und Tongeschlecht angezeigt werden. Die gemeinsame Bedienprüfung steht aus. |
| FR-004 | Teilweise | In Prepare lässt sich die geschätzte Tonart in Open Key anzeigen. Die Umrechnung verwendet 8B = 1d und 8A = 1m. Der Katalog behält Camelot als gespeicherte Darstellung. Die gemeinsame Bedienprüfung steht aus. [Referenztabelle](https://mirrors.xmission.com/gentoo/distfiles/79/mixxx-manual-2.3-kn.pdf#page=144) |
| FR-005 | Teilweise | Der lokale [Analyzer](../../src/audio_analyzer.rs) speichert die optionale Profilkonfidenz der geschätzten Tonart. [Prepare](../../ui/library.slint) zeigt sie in Prozent und empfiehlt unter 50 % die Prüfung nach Gehör. Die gemeinsame Laufzeitprüfung und die Auswertung mit unabhängig annotiertem Corpus stehen aus. |
| FR-006 | Teilweise | Der lokale [Prepare-Dialog](../../ui/camelot-wheel.slint) zeigt 24 Positionen mit Dur außen und Moll innen. Klick, Tastatur und Tooltips sind verdrahtet. Die native Bedienprüfung und die Zeitmessung zu SC-004 stehen aus. |
| FR-007 | Teilweise | Der [Controller](../../src/controller/camelot_wheel.rs) verwendet beim Öffnen die effektive Tonart des ausgewählten Titels. Jede neue Radposition berechnet die 24 Beziehungen mit derselben Funktion wie die Decks. Farbmarkierungen, Legende und Tooltip-Text zeigen die Klassen. Das Verhalten im laufenden Dialog ist gemeinsam zu prüfen. |
| FR-008 | Offen | Live-Kompatibilitätsanzeige zwischen Deck-Tonarten nicht nachgewiesen. |
| FR-009 | Offen | Die geforderten vier Kompatibilitätsstufen sind nicht als vollständige Regelmatrix nachgewiesen; Regelkonflikte in [D1](G01_DECISIONS_AND_MEASUREMENT.md) klären. |
| FR-010 | Teilweise | Der [Mix-Assistent](../../src/controller/harmonic_finder.rs) sucht im lokalen Katalog nach Kandidaten für Deck A, Deck B oder den ausgewählten Titel. Die Ergebnisliste zeigt bis zu 80 Treffer und die Gesamtzahl. Laden und Aktualisierung nach Quellenwechsel sind gemeinsam zu prüfen. |
| FR-011 | Teilweise | Die [Trefferansicht](../../ui/harmonic-finder.slint) benennt die Beziehung vom Ausgangstitel zum Kandidaten, etwa parallele Molltonart, Quarte oder Quinte, zusammen mit der Harmonieklasse. Die native Bedienprüfung steht aus. |
| FR-012 | Offen | Manuelle Key-Eingabe und dauerhafter Override gegenüber der Analyse sind nicht als kompletter Pfad nachgewiesen. |
| FR-013 | Teilweise | `ChromaBuilder` in `audio_analyzer.rs` sammelt ein zwölfteiliges Pitch-Class-Profil; `chroma_builder_finds_c_major_triad` prüft ein synthetisches Signal. Genreabdeckung und Visualisierung gesondert prüfen. |
| FR-014 | Teilweise | `estimate_key` vergleicht das Chroma per Pearson-Korrelation mit 24 rotierten Krumhansl-Kessler-Profilen. Die Gleichwertigkeit zum konkret geforderten Krumhansl-Schmuckler-Verfahren und dessen Genauigkeit sind gesondert zu belegen. |
| FR-015 | Teilweise | Im Analysepfad werden Dur- und Mollprofile verglichen; `detects_key_from_profile` testet synthetische Profile. Reale Dur-/Moll-Erkennungsraten sind nicht belegt. |
| FR-016 | Teilweise | `TrackAnalysisResult.musical_key` und der Analyse-Persistenzpfad in [library_store.rs](../../src/library_store.rs) speichern den Camelot-Wert; Format- und Migrationsfälle umfassend prüfen. |
| FR-017 | Teilweise | Der globale Analyzer speichert zwölf relative Tonklassenenergien von C bis B. Prepare kann die Verteilung als Balkendiagramm anzeigen. Der höchste Wert entspricht 100 %. Stille, beschädigte Quellen und ältere Ergebnisse ohne Profil bleiben ohne Diagramm. Die gemeinsame Sicht- und Persistenzprüfung steht aus. |

Alle acht Erfolgskriterien **SC-001–008 bleiben offen**: Corpus und Messung für Erkennungsquote/Laufzeit/Confidence, Theorie- und UI-Messung für Wheel/Kompatibilität, verfügbare passende Tracks für den Assistenten, Override ohne Neuanalyse sowie geeigneter Nutzertest. Synthetische Profiltests ersetzen diese Abnahme nicht.

Für den lokalen Confidence-Wert werden dieselben 24 Pearson-Korrelationen wie bei der Tonartwahl verwendet. Sei `b` der beste Koeffizient (höchstens 1) und `r` der zweitbeste (mindestens 0). Der Prozentwert ist `round(100 × (b − r) / (1 − r))`. Eine perfekte Übereinstimmung mit einem eindeutig besten Profil ergibt 100 %. Nahe beieinanderliegende Kandidaten ergeben bei gleichem besten Koeffizienten kleinere Werte. Gleichstand, fehlende Tonarterkennung, beschädigtes Audio und alte Ergebnisse ohne Wert bleiben ohne Konfidenzangabe. Das Maß beschreibt den Abstand der Profile. Eine statistische Kalibrierung auf korrekte Tonartvorhersagen steht aus.

Der [Key-Messplan](G01_SPEC06_MEASUREMENT_PLAN.md) konkretisiert alle acht Messungen und ihre Voraussetzungen.
