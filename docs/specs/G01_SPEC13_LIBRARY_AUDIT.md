# G01 – Einzelabgleich Spec 13: Library Management

Quellstand `0f979e3`, statischer Abgleich am 08.11.2026. [Spec 13](13-library-management/spec.md) und [Register](SPEC_REQUIREMENTS_MATRIX.md) enthalten den vollständigen Wortlaut. Der letzte Workspace-Test auf `b783a98` ergab 504 bestandene und sechs ignorierte Tests; nachfolgende Commits änderten Dokumentation. Die Einstufungen sind keine aktuelle UI-, Performance- oder Cloud-Abnahme.

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | [crates.rs](../../src/crates.rs) besitzt Erstellen, Umbenennen und Löschen von Crates; ein vollständig gleichwertiger Playlistvertrag mit eigener Reihenfolge ist gesondert nachzuweisen. |
| FR-002 | Teilweise | `add`, `add_many`, `remove` in `crates.rs` und GUI-Aktionen in [app.slint](../../ui/app.slint); Crate-Mitgliedschaft ist nicht automatisch vollständige Playlistsemantik. |
| FR-003 | Offen | Crate-Mitgliedschaften sind Mengen; frei bearbeitbare Trackreihenfolge einer Playlist ist darin nicht nachgewiesen. Prep Queue und Crate nicht gleichsetzen. |
| FR-004 | Teilweise | Tabellenansicht, Smart-Crate-Abfragen und Trigrammindex verwenden dieselben [durchsuchbaren Felder](../../src/library/search_text.rs). Neben Titel, Interpret, Album und Pfad sind Genre, Stimmung, Jahr, Kommentar, Bewertung, Dauer, musikalische Analysewerte, Cue-/Loopnamen und Wiedergabeverlauf durchsuchbar. Die Suche entspricht einer Teilzeichenfolge innerhalb eines Feldes. Zeitangaben im Suchindex sind UTC. Messung bei 10.000 Titeln und native Bedienprüfung stehen aus. |
| FR-005 | Teilweise | Der [Bibliotheksfilter](../../ui/library-filters.slint) verknüpft Kriterien für BPM, effektive Tonart, Genre, Jahr und Sternebewertung mit UND. Der Bereich 120..130 schließt beide Grenzen ein. Fehlende Werte erfüllen die entsprechende Bedingung nicht. Gemeinsame Bedien- und Latenzprüfung stehen aus. |
| FR-006 | Teilweise | Smart Crates speichern wahlweise die bisherige wörtliche Textsuche oder einen gültigen Regelausdruck. Die [Auswertung](../../src/library/rules.rs) verwendet die aktuelle Katalogprojektion bei Import und Metadatenänderung sowie im Planungs- und Exportpfad. Neustart und Aktualisierungszeit sind gemeinsam zu prüfen. |
| FR-007 | Teilweise | Innerhalb einer Gruppe gelten alle Bedingungen (UND), zwischen Gruppen genügt eine passende Gruppe (ODER). Beispiel: `bpm between 120..130 and key = 8a or genre contains "deep house"`. Für Texte stehen Gleichheit und Teiltext zur Verfügung, für Zahlen Gleichheit, größer, kleiner und inklusive Bereiche. Manuell vergebene Key- und Grid-BPM-Werte haben Vorrang. Die gemeinsame Funktionsprüfung steht aus. |
| FR-008 | Teilweise | Verschachtelte Crates mit `create_under`, `ordered_with_depth` und Test `nested_crates_validate_order_and_promote_children_on_delete` vorhanden; Ordner mit vollwertigen Playlists gesondert prüfen. |
| FR-009 | Offen | Vollständiger Editor für alle aufgeführten Metadaten und dauerhafte Overrides ist nicht nachgewiesen. |
| FR-010 | Teilweise | Der [Metadateneditor](../../ui/prepare-tags.slint) in Bibliothek und Prepare speichert beliebige RGB-Farben am Track. Die Tabelle zeigt Farbfeld und Hexwert am Titel, der Screenreader erhält den Farbwert im Zeilennamen. Entfernen, konkurrierende Änderungen und Wiederherstellung sind im SQLite- und Protobuf-Pfad berücksichtigt. Die gemeinsame Laufzeitprüfung steht aus. |
| FR-011 | Teilweise | `record_play` in `library.rs` erhöht `play_count` und speichert `last_played_ms`; `playback_history_delta_survives_restart` in [library_store.rs](../../src/library_store.rs) belegt Persistenz als Testpfad. UI, Zählzeitpunkt und Grenzen prüfen. |
| FR-012 | Offen | Listenansicht vorhanden; Umschaltung auf eine eigenständige Grid-Ansicht nicht nachgewiesen. |
| FR-013 | Teilweise | Sortierung vorhandener Spalten in `library.rs`; beliebige Metadatenfelder und beide Richtungen sind nicht pauschal nachgewiesen. |
| FR-014 | Teilweise | `add_many` und Import-/Mehrfachpfade sind vorhanden; konsistente Mehrfachauswahl für alle Batchoperationen ist nicht belegt. |
| FR-015 | Teilweise | Cratezeilen besitzen `count` in `app.slint`; Gesamtdauer einer Playlist ist nicht als vollständiger Anzeigevertrag nachgewiesen. |
| FR-016 | Offen | M3U-/PLS-Export von Playlists ist nicht nachgewiesen. |
| FR-017 | Teilweise | „Bibliothek → Dateien → Duplikate suchen“ prüft den bestehenden Katalog im Hintergrund. Größe, SHA-256 und Bytevergleich belegen exakte Kopien. Metadaten oder Dateinamen liefern Hinweise auf mögliche Bearbeitungen. Die Ansicht zeigt die betroffenen Pfade und unprüfbare Fälle. Akustische Fingerabdrücke werden nicht erhoben. Gemeinsame Bedien- und Lastprüfung stehen aus. |

SC-001–008 bleiben offen: definierte Messungen für Suche, Erstellen, Regeln, Ansichtswechsel, Batch und Filter mit 10.000+ Tracks sowie der vollständige Cloud-Sync-Pfad für SC-007 fehlen. Vorhandene Performance-Tests ersetzen keine dokumentierte Messung genau dieser Szenarien.

Der [Messplan für Spec 13](G01_SPEC13_MEASUREMENT_PLAN.md) beschreibt die acht Messstrecken und offenen Voraussetzungen.

### Lokaler Implementierungsstand nach dem ursprünglichen Abgleich

- **FR-004 und FR-013** Neue Katalogeinträge erhalten einen dauerhaft gespeicherten UTC-Zeitpunkt. „Hinzugefügt am“ zeigt das lokale Datum. Die Bibliothek indiziert das Datum als `YYYY-MM-DD` und sortiert nach dem Zeitstempel. Ältere Einträge ohne überlieferten Zeitpunkt erscheinen ohne Datum.

- **FR-003** Im Crate-Tab verschieben zwei Aktionen den ausgewählten Track innerhalb der gespeicherten Playlist um einen Platz. Der SQLite-Worker tauscht die Positionen in einer Transaktion. Dieser Weg gilt bis zur Kataloggrenze, auch über Seitengrenzen hinweg. Der separate Setlisteneditor unterstützt bis zu 2048 Titel und berücksichtigt fixierte Positionen beim Bearbeiten eines Entwurfs.
- **FR-015** Die Bibliothek summiert die Dauer der ausgewählten Crate über alle Seiten. Bei unvollständigen Zeitangaben zeigt sie die Dauer der bekannten Titel und deren Anteil.
- **FR-016** Die Crateverwaltung exportiert alle Titel der gewählten Crate als M3U oder PLS. Weitere Einstiege exportieren die gewählte Variante im Setlisteneditor oder die gespeicherte Smart-Playlist in der Setplanung.

### Lokaler Teststand am 12.12.2026

Auf dem lokalen Arbeitsstand von `main` mit Basis `0438b6f` bestanden 178 ausgewählte Tests von `drdjpro-ui-spike` und 22 Tests von `drdj-proto`. Beide Läufe verwendeten das Testprofil mit `--locked --offline`. Der Desktoplauf ließ 598 weitere Tests außerhalb der Auswahl. Die Ergebnisse beziehen sich auf den Stand vor der anschließenden Erweiterung des Cloud-Sync.

- **FR-002 und FR-014** Die Ablage auf einer normalen Playlist übernimmt markierte Titel gemeinsam. Der Test prüft auch wiederholtes Ablegen, unbekannte Dateien und die Ablehnung durch Smart-Playlists.
- **FR-004 und FR-013** Die Tests prüfen die Migration von SQLite-Version 47 auf 48, den Erhalt des Datums bei einer Metadatenaktualisierung und den lokalen Kalendertag in Suche und Anzeige. Ein Neustart mit derselben Testdatenbank stellt Spaltenwahl und Sortierrichtung wieder her. Titel ohne Datum stehen bei beiden Sortierrichtungen am Ende.
- **FR-005 bis FR-007** Ein kombinierter Filter berücksichtigt Tempo, Tonart, Genre, Jahr und Bewertung. Eine geänderte Bewertung aktualisiert die Treffer einer gespeicherten UND/ODER-Regel.
- **FR-016 und FR-017** Die Exporttests vergleichen M3U und PLS einschließlich Reihenfolge, Unicode und fehlender Dauer mit dem erwarteten Dateiinhalt. Die Duplikatprüfung unterscheidet identische Dateien, Varianten und unprüfbare Eingaben.

Der Test mit 250.000 Titeln prüft Suche, Sortierung und Auswahl ohne sichtbares Fenster. Die sichtbaren Reaktionszeiten, die native Bedienung einschließlich Drag-and-drop, der Import in einem externen Player und der Abgleich auf zwei Geräten bleiben für die gemeinsame Abnahme offen.
