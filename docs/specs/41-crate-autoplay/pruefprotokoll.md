# Prüfprotokoll zu Spec 41

Stand 21. Dezember 2026 · Windows · Branch `crate-autoplay`

Die automatisierten Tests verwenden das Slint-Testbackend und einen virtuellen
Audioausgang mit erzeugten WAV-Dateien. Die letzte Spalte nennt zusätzliche
Prüfungen, die am Desktop noch ausstehen.

| ID | Automatisiert bestanden | Nicht geprüft |
|---|---|---|
| 41-01 | Buttonposition, Start auf A und Vorbereitung auf B | Scrollen mit 24 realen Titeln |
| 41-02 | Gefilterte Smart Crate mit 201 Treffern, Dauer und Reihenfolge nach dem Seitenwechsel | Gesamter Durchlauf bei markierter Zeile auf Seite 2 |
| 41-03 | Wechsel der Quelle während der Wiedergabe, stabiler Name und Folge, übersprungene verschobene Datei | Umsortieren im laufenden Mix |
| 41-04 | Leeres Suchergebnis, fehlender erster und letzter Titel, Einzelwiedergabe bis zum Ende, alle Dateien fehlen | Beschädigte, noch vorhandene Mediendateien |
| 41-05 | Doppelter Startbefehl, Start während der Suche, laufendes B, kein nachgeholter Start | Doppelklick mit physischer Maus |
| 41-06 | Direkter Wechsel, zehn Sekunden Überlappung, vorzeitiger Wechsel und Pause in einer zweisekündigen Blende | Aussetzer und Tempo am realen Ausgang |
| 41-07 | Übernehmen beim ersten Laden, in Pause und nach dem Übergang | Übernehmen mitten in der Blende |
| 41-08 | Position und Tastatur in acht Kombinationen, allgemeine Layoutwechsel | Wechsel mit laufendem Crate-Mix und belegten C/D |
| 41-09 | Bestehende Set-Wiedergabe, Prepare-Layout, Library-Shortcuts und Mixer-Fader | Gemeinsamer manueller Durchlauf mit Hardware |

## Abnahme je Ansicht

| Ansicht | Decks | Button und Tastatur automatisiert | Sichtprüfung am Desktop | Hörprüfung |
|---|---|---|---|---|
| Classic | 2 | bestanden | nicht geprüft | nicht geprüft |
| Classic | 4 | bestanden | nicht geprüft | nicht geprüft |
| Modern | 2 | bestanden | nicht geprüft | nicht geprüft |
| Modern | 4 | bestanden | nicht geprüft | nicht geprüft |
| Performance | 2 | bestanden | nicht geprüft | nicht geprüft |
| Performance | 4 | bestanden | nicht geprüft | nicht geprüft |
| Fluid | 2 | bestanden | nicht geprüft | nicht geprüft |
| Fluid | 4 | bestanden | nicht geprüft | nicht geprüft |

## Reproduktion

```powershell
cargo test --locked --bin drdjpro-ui-spike -- crate auto_queue smart_playlist_workflow automix prep_queue mix_preferences controller::tests::small_library controller::tests::search_ --test-threads=1
cargo test --locked --test ui_layout -- --test-threads=1
```

47 gezielte Tests und 35 Layouttests bestanden. Der standardmäßig deaktivierte
Benchmark für die modale Playlist-Vorschau mit 1.000 WAV-Dateien wurde ausgelassen.
