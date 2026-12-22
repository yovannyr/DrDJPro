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
  `-- --ignored --nocapture --test-threads=1` prüfen acht reguläre und zwei
  native Fälle. Der zweite Aufruf benötigt den konfigurierten Bibliothekspfad.
  Beide nativen Tests bestanden, einschließlich Kontextwechsel, simulierter
  Pufferverlust, Pixelreihenfolge, fehlerhaftes Preset, Signal und Stille.
  Ein echter Grafiktreiber-Reset wurde nicht ausgelöst.
- Im Filter `ui_layout` bestanden mit Feature alle 36 Tests. Die Prüfung umfasst
  auch die Tastenkürzel und die Bedienleiste im Hauptfenster.
- Die 15 Display-Tests des Feature-Builds wurden um drei WGL-Tests ergänzt.
  Im separaten Slint-Testaufbau bestanden alle 18 Tests mit Feature und
  alle 16 Tests ohne Feature. Zusätzlich liefen jeweils zwei Tests der MIDI-Eingabe.

## Frühere Windows-Messungen im selben Prozess

Diese Läufe beschreiben die Entwicklung vor der Trennung der beiden
Grafikprozesse. Sie belegen keine Bildrate der aktuellen Windows-Version.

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

### Ergebnis mit eigener Bildtaktung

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

## Windows mit zwei sichtbaren Fenstern

Im zusätzlichen Test erschienen das vollständige Slint-Hauptfenster
(1536 × 900) und die externe Anzeige (1920 × 1080) gleichzeitig. Ein
Testprogramm aktualisierte beide Wellenformen und Positionen alle 32 ms.
Es verwendete synthetische Daten und die Fensterkomponenten der Anwendung.
Der Denon DJ MC4000 rief über WASAPI zwei Kanäle bei 48 kHz ab. Zwei
Rodio-Quellen mit wechselnden Pegeln durchliefen Mixer und Master-Abgriff.
Nach dem Abgriff schrieb der Test Nullen in die Geräteausgabe. Die Zeiten
messen die Berechnung im Geräte-Callback einschließlich Stummschaltung.
Die Aufzeichnung der Messwerte über eine begrenzte Warteschlange erfolgte
nach dem Zeitstempel.

### Fehlerbild und Umstellung

- Mit 1.800 einzelnen Slint-Balken je Übersicht erreichte der unoptimierte
  Testaufbau 10,99 Bilder/s. Diese Darstellung weicht vom normalen Betrieb ab.
  Bei geladenen Tracks verwendet der Controller vorberechnete Übersichtsbilder
  mit 1600 × 72 Pixeln und Detailbilder mit 1600 × 144 Pixeln.
- Mit diesen Bildformaten erreichte das externe Fenster im unoptimierten
  Testaufbau 25,64 Bilder/s. Bei der anschließenden Umschaltserie blockierten
  der Slint-Thread in DrawArrays und der projectM-Thread beim Wechsel der
  Renderfläche gleichzeitig im Intel-Treiber. Der Test wurde abgebrochen.
- Mit separatem Grafikprozess wurde der Renderer während der Messung
  absichtlich beendet. Die Anzeige verwarf das Bild, gab keine Deckdaten
  frei und lieferte nach dem erneuten Start wieder Bilder. Alle 100
  nachfolgenden Wechsel im Vollbild gelangen. Dieser 20-Sekunden-Lauf
  einschließlich Ausfall erreichte 21,76 Zeichenzyklen/s und 21,71 neue
  Bilder/s. Er diente der Fehlerprüfung.
- Ein Testprogramm mit Windows-GUI-Subsystem prüfte die Prozessbindung.
  Ein absichtlich blockierter Hilfsprozess endete bei Verlust des Elternprozesses
  innerhalb von drei Sekunden. Der Watchdog brach einen blockierten Start nach
  10,05 Sekunden ab. Im selben Aufbau lieferte der Hilfsprozess allein
  300 Bilder in 1080p mit 47,49 Bildern/s. Ein weiterer Presetwechsel und
  die Größenänderung auf 641 × 359 gelangen.

### Taktung und Wiederanlauf

Mit optimierten Windows-Komponenten und separatem Grafikprozess lag die
Rate nach zwei Minuten zunächst bei 21,09 Bildern/s. Wartezeiten beim
Zeichnen des Hauptfensters verzögerten auch die externe Anzeige.
Bei eigener Bildtaktung beider Fenster im Visualizer stieg die Rate im
30-Minuten-Lauf auf 39,85 neue Bilder/s bei 49,71 Zeichenzyklen/s.
Dabei gelangen 100 Wechsel, Esc und der Presetwechsel A → B → A.

Die Rückkehr in die Deckansicht zeigte ein weiteres Problem. Während das
externe Fenster auf die Bildschirmaktualisierung wartete, blieb das
Hauptfenster in einer zehnsekündigen Messung nach nur einem neuen Bild stehen.
Deshalb gibt jetzt in der Deckansicht der bestehende 30-Hz-Timer allein
den Takt des externen Fensters vor. Im Vergleichstest zeichnete das
Hauptfenster während zehn Sekunden mit externer Vollbildanzeige
239 Bilder und in neun Sekunden mit externer Fensteranzeige 213 Bilder.
Auch die ursprünglichen Swap-Intervalle wurden im Vergleichstest für
beide Fenster wiederhergestellt.

### Messdaten des 30-Minuten-Laufs mit zwei Fenstern

Der Zeitvergleich erfasst die Konfiguration mit separatem Windows-Hilfsprozess
und eigener Bildtaktung beider Fenster im Visualizer. Die anschließende
Korrektur der Deckansicht ist im separaten Vergleichstest oben erfasst.
Parallel lief ein Release-Build. Der Test verwendete die optimierten
Fensterkomponenten, die originale Wellenformberechnung und den Display-Code
mit Messzählern. Er startete keine Bibliotheks- oder Controllerverwaltung.

| Modus | Aufrufe | Stereoframes je Aufruf | Rechenzeit p99 | Maximum | Zeitbudget überschritten |
| --- | ---: | ---: | ---: | ---: | ---: |
| Deck A, ca. 31 Sekunden | 3.103 | 480–1.056 | 146 µs | 411 µs | 0 |
| Visualizer, 30 Minuten | 166.851 | 480–960 | 160 µs | 2.294 µs | 0 |

WASAPI meldete keinen Gerätefehler. Der größte Abstand zwischen Aufrufen
betrug in der Deckansicht 15,21 ms und im Visualizer 69,86 ms. Das
99. Perzentil lag bei 11,06 und 20,12 ms. Aus diesen Abständen und
variierenden Blockgrößen lässt sich keine Aussetzerzahl ableiten. Die
Messung erfasst weder die akustische Ausgabe noch physische Bildwechsel.

Vor dem Wechsel belegte das Testprogramm 100,1 MiB privaten Speicher,
197,1 MiB Working Set und 513 Handles. Über 60 Messpunkte mit Visualizer
belegten beide Prozesse zusammen 281,5–311,4 MiB privaten Speicher,
477,7–506,5 MiB Working Set und 760–774 Handles. Der private Speicher
betrug im Mittel über die ersten zehn Messpunkte 294,6 MiB und über
die letzten zehn 293,1 MiB.

## Offene native Abnahme

Eine Person muss die Wiedergabe mit einem echten Audiointerface unter
Mixlast hören und die Anzeige auf Lesbarkeit, mögliche Bildrisse, Flackern,
Mauszeiger und visuelle Reaktion prüfen. Die Termine des Testthreads belegen
keine Aussetzerfreiheit am Hardwaregerät. Ebenfalls offen sind ein echter
Monitor-Hotplug, physische MIDI-Pads und ein Linux-Lauf mit EGL. Unter macOS
ist der Visualizer deaktiviert. Die Deckansichten bleiben verfügbar.
