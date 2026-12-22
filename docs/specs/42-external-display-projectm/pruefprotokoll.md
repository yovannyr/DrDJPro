# Prüfprotokoll zu Spec 42

Stand 22. Dezember 2026 · [Spezifikation](spec.md) · [Bedienung und Einrichtung](PROJECTM.md)

## Automatisierte Prüfungen

- `cargo test -p drdj-remote` prüft den Renderer, gekoppelte Frames und die
  MIDI-Grundfunktionen. Alle zehn Tests bestanden.
- `cargo test --locked --bin drdjpro-ui-spike playback::visualizer -- --test-threads=1 --nocapture`
  prüft den echten Rodio-Mixer mit zwei Testsignalen bei 44,1 und 48 kHz,
  Crossfader, Fader, Master-Gain, Kopfhörer, Überlauf, Gerätewechsel,
  Zeitgrenzen und die unveränderte Ausgabe. Sieben Tests bestanden. In den
  gemessenen Blöcken gab es keine Allokationen, Reallokationen oder Freigaben.
  Im gesamten Filter `playback::` bestanden 96 Tests, 17 waren als ignoriert markiert.
- `cargo test --locked --features projectm --lib remote_display -- --test-threads=1`
  prüft unter anderem die 128 × 32- und 128 × 64-Ansichten, leere Decks,
  Unicode und lange Titel, vier Slots, MIDI-Halteverhalten, das Verwerfen
  überholter Antworten, Abbruch beim Laden, Presetwechsel und Fehleranzeige.
- `cargo test --locked -p drdj-projectm --release` und anschließend mit
  `-- --ignored --nocapture --test-threads=1` prüfen fünf reguläre und zwei
  native Fälle. Der zweite Aufruf benötigt den konfigurierten Bibliothekspfad.
  Beide nativen Tests bestanden, einschließlich Kontextwechsel, simulierter
  Pufferverlust, Pixelreihenfolge, fehlerhaftes Preset, Signal und Stille.
  Ein echter Grafiktreiber-Reset wurde nicht ausgelöst.
- Im Filter `ui_layout` bestanden mit Feature alle 36 Tests. Die Prüfung umfasst
  auch die Tastenkürzel und die Bedienleiste im Hauptfenster.
- Die 15 Display-Tests des Feature-Builds wurden um zwei WGL-Tests ergänzt.
  Im separaten Slint-Testaufbau bestanden alle 17 Tests mit Feature und
  alle 14 Tests ohne Feature.

## Windows-Messaufbau

Intel Core i7-11850H, Intel UHD Graphics, OpenGL 3.3.0, Treiber 32.0.101.7088.
Windows meldet drei Bildschirme mit 1920 × 1080 Pixeln. projectM 4.1.8
und GLEW 2.3.1 aus den in der Anleitung genannten Archiven. Preset **DrDJ – Orbit**.
Der Test verwendete das echte externe Slint-Fenster mit dem Display-Code,
der Renderbibliothek und einem reduzierten Hauptfenster als Testumgebung.
Nur das externe Fenster war sichtbar. Die gleichzeitige Grafiklast der
vollständigen DJ-Oberfläche war somit in keinem der Läufe enthalten.

Ein lokaler Messaufbau speiste zwei überlagerte Signale (60-Hz-Bassimpulse
und 440 Hz, Stereo) über den Rodio-Quellpfad, `MasterOutput` und
`VisualizerCapture` ein. Die 480 Stereoframes je Block bei 48 kHz entsprechen
10 ms. Der Testthread simulierte den Abruf ohne Lautsprecher. Ein Zähler
im Slint-Callback `AfterRendering` erfasste gerenderte Fensterbilder.
Speicher und Handle-Anzahl wurden alle 30 Sekunden erfasst. Parallel liefen
Rust-Builds. Der Vergleich prüft Verhalten unter Last und liefert keine
isolierte Messung der CPU-Kosten. Der lokale Messaufbau gehört nicht zum
ausgelieferten Programm. Der Zähler misst die Zeichenzyklen des Fensters.
Er erfasst weder die Zahl einzigartiger Animationen noch die physisch
angezeigten Bilder.

Der erste 30-Minuten-Lauf erreichte im Mittel **28,08 Bilder/s**. Die
Vorgabe von 30 Bildern/s wurde verfehlt. Die 179.863 berechneten Blöcke
brauchten am 99. Perzentil 61 µs und maximal 7.840 µs. Bei 90 Abrufen
wurde der Testthread mehr als 10 ms verspätet geweckt. Für die Bildausgabe
verwendet der Visualizer auf unterstützten WGL-Fenstern die
eigene Taktung des Renderers. Zum Wechsel auf die Deckansicht stellt die
Anwendung das vorherige Swap-Intervall wieder her.

## Ergebnis mit eigener Bildtaktung

Der zweite 30-Minuten-Lauf erreichte bei 1920 × 1080 im Schnitt **58,94 Bilder/s**.
Er verwendete die eigene Bildtaktung vor Ergänzung der abschließenden
WGL-Prüfungen für Fensterkennung und Treiberunterstützung.
Die folgende Tabelle zeigt die Zeit zur Berechnung der Audioblöcke.

| Phase | Blöcke | p99 | Maximum | Dauer über 10 ms | Aufwachen über 10 ms verspätet |
| --- | ---: | ---: | ---: | ---: | ---: |
| Deck A, ca. 31 Sekunden | 3.104 | 65 µs | 154 µs | 0 | 0 |
| Visualizer, 30 Minuten | 179.890 | 62 µs | 4.166 µs | 0 | 82 |

Die unterschiedlich langen Phasen erlauben keinen direkten Vergleich der
Maximalwerte. Die 82 verspäteten Aufrufe betreffen die Planung des Testthreads
durch Windows. Audioaussetzer am Gerät wurden in diesem Aufbau nicht gemessen.

Vor dem Wechsel meldete Windows 56,7 MiB privaten Speicher, 126,7 MiB
Arbeitsspeicher (Working Set) und 434 Handles. Während der Animation lagen
die 60 Stichproben bei 193,9–206,1 MiB privatem Speicher, 312,4–327,2 MiB
Working Set und 448–460 Handles. Der private Speicher betrug im Mittel
sowohl über die ersten als auch die letzten zehn Stichproben 199,9 MiB.
In den letzten zehn Stichproben blieb die Anzahl der Handles bei 448.

Nach dem Dauertest gelangen Esc, der Wechsel auf einen anderen Monitor und
100 Moduswechsel im Fenster. Ein separater Test mit den finalen
WGL-Prüfungen erreichte über zehn Sekunden 58,67 Bilder/s. Dieser Kurztest
speiste einen 60-Hz-Sinus direkt in den Visualizer ein und ließ den
MasterOutput-Pfad aus. Nach Esc und Monitorwechsel durchlief er im Vollbild bei
1920 × 1080 erneut 100 Wechsel zwischen beiden Decks und Visualizer.
Zwei lokale Varianten von Orbit wurden in der Reihenfolge A → B → A geladen.
Einschließlich Start und Presettest bestätigte der Treiber 52 Umstellungen
auf Intervall 0 und 52 Wiederherstellungen von Intervall 1. Esc wurde als
Slint-Tastaturereignis eingespeist. Der Test übergab den Preset-Ordner direkt.

## Offene native Abnahme

Eine Person muss die Wiedergabe mit einem echten Audiointerface unter
Mixlast hören und die Anzeige auf Lesbarkeit, mögliche Bildrisse, Flackern,
Mauszeiger und visuelle Reaktion prüfen. Die Termine des Testthreads belegen
keine Aussetzerfreiheit am Hardwaregerät. Ebenfalls offen sind ein echter
Monitor-Hotplug, physische MIDI-Pads und ein Linux-Lauf mit EGL. Unter macOS
ist der Visualizer deaktiviert. Die Deckansichten bleiben verfügbar.
