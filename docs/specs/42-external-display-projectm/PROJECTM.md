# Externe Anzeige einrichten

## Auflegen

1. **Ansicht → Externes Display öffnen** wählen. Unter Windows geht das auch mit
   **Alt+Umschalt+D**. Das Fenster öffnet zunächst Deck A. Vor einer öffentlichen
   Projektion deshalb zuerst den Visualizer auswählen und erst dann den Beamer
   freigeben.
2. Im Hauptfenster die Leiste **Externe Anzeige** verwenden. **Beide Decks**
   zeigt A links und B rechts. **Visualizer (projectM)** zeigt ausschließlich die
   Animation. Über **Ansicht → Externe Anzeige**
   (**Strg+Umschalt+D**) lässt sich die Leiste ein- und
   ausblenden. Die Einstellungen für MIDI und die kleinen Deckbilder bleiben im
   externen Deckfenster.
3. Das Fenster auf den Zielmonitor ziehen, dann **Vollbild** wählen. **Esc** im
   externen Fenster beendet das Vollbild. Auf dem Hauptbildschirm bleibt die
   Moduswahl verfügbar. Eine erneute Deckauswahl zeigt dem Publikum sofort die
   Deckdaten.
4. Zum Start ist **DrDJ – Orbit** eingebaut. **Preset-Ordner…** öffnet eine
   lokale Auswahl. Die Anwendung sucht direkt im gewählten Ordner nach
   `.milk`-Dateien, sortiert sie nach Dateinamen und überspringt unlesbare
   oder abgelehnte Presets. **Vorheriger** und **Weiter** wechseln zyklisch.
   **Standard-Preset** kehrt zu Orbit zurück. Beim Schließen der Sitzung
   endet die Ordnerwahl.

Nur vertrauenswürdige Presets und Texturen verwenden. Windows führt projectM in
einem separaten Hilfsprozess ohne Sandbox mit den Rechten der Anwendung aus.
Unter Linux läuft der native Renderer im Anwendungsprozess. Die Dateigrenze liegt bei 1 MiB.
Einige Winamp-Effekte verwenden andere Formate oder erfordern zusätzliche
Texturen. Visuals können flackern. Presets vor einer Veranstaltung prüfen.

## Fehlersuche

- Bei deaktiviertem Visualizer den Hinweis im Hauptfenster lesen. Das Feature,
  eine Laufzeitbibliothek oder eine unterstützte Plattform kann fehlen.
- Bei schwarzer Ausgabe den Grund im Hauptfenster prüfen. **Erneut versuchen**
  startet den Renderer neu. Bei Presetproblemen **Standard-Preset** wählen.
  Bei einer fehlenden Bibliothek diese installieren und die Sitzung neu öffnen.
- Bei fehlender Musikreaktion den Master-Pegel prüfen. Reines Kopfhörer-Cue
  steuert die Animation nicht. Die Anwendung öffnet kein zweites Audiogerät.

## Build und Laufzeit

```sh
cargo build --locked --release --features projectm --bin drdjpro-ui-spike
```

Der normale Build ohne Feature bietet alle drei Deckansichten. Für Visuals
braucht der Feature-Build Desktop-OpenGL ab 3.3 mit privater Renderfläche
und eine passende projectM-4-Bibliothek. Die Anwendung lädt sie aus dem
Programmverzeichnis oder über den absoluten Dateipfad in
`DRDJ_PROJECTM_LIBRARY`. Keine Suche im aktuellen Arbeitsverzeichnis.
Der Build lädt keine Presets oder nativen Bibliotheken herunter.

| Plattform | Laufzeit |
| --- | --- |
| Windows x64 | `projectM-4.dll` und die dazu passende dynamische `glew32.dll` im selben Verzeichnis. WGL mit Pbuffer-Unterstützung erforderlich. |
| Linux | `libprojectM-4.so.4`, Desktop-OpenGL und EGL mit Pbuffer-Unterstützung. |
| macOS | Deckansichten verfügbar. Visualizer deaktiviert, da der verwendete projectM-4.1.8-Renderer in den Standard-Framebuffer zeichnet und dieser Pfad hier keinen geeigneten privaten Core-Profile-Puffer bereitstellt. |

### Getestete Windows-Quellen

- [projectM 4.1.8](https://github.com/projectM-visualizer/projectm/releases/tag/v4.1.8)
  aus `libprojectM-4.1.8.tar.gz` (LGPL-2.1-or-later, siehe COPYING und
  LICENSE.txt der Distribution). SHA-256
  `f72135e8b8e5fd807f908537255b41ac7ba4830309265e830cb756535487239e`.
- [GLEW 2.3.1](https://github.com/nigels-com/glew/releases/tag/glew-2.3.1)
  aus `glew-2.3.1-win32.zip` (BSD-artige Lizenz und weitere Hinweise in
  LICENSE.txt). SHA-256
  `3792b7bb563d2870ce08491fd3f1147f2fe6a27a43076df475eea7c2b853fd0f`.
- [Orbit](../../../assets/projectm/README.md) ist eine eigene MIT-lizenzierte
  Datei ohne Fremdtexturen. Sie wird beim Kompilieren eingebettet.

Nach Entpacken beider Archive in ein gemeinsames Arbeitsverzeichnis mit
Visual Studio 2026 und CMake 4.5 in PowerShell ausführen.

```powershell
cmake -S libprojectM-4.1.8 -B build64 -G "Visual Studio 18 2026" -A x64 `
  "-DGLEW_ROOT=$PWD/glew-2.3.1" "-DCMAKE_POLICY_VERSION_MINIMUM=3.5" `
  -DENABLE_PLAYLIST=OFF -DENABLE_SYSTEM_PROJECTM_EVAL=OFF "-DCMAKE_INSTALL_PREFIX=$PWD/prefix"
cmake --build build64 --config Release --target INSTALL --parallel 4
Copy-Item glew-2.3.1/bin/Release/x64/glew32.dll prefix/bin/
$env:DRDJ_PROJECTM_LIBRARY = (Get-Item prefix/bin/projectM-4.dll).FullName
```

Bei einer Weitergabe die Lizenztexte und Hinweise aller mitgelieferten
Komponenten einschließlich der eingebundenen Drittbibliotheken beifügen,
den entsprechenden Bibliotheksquellcode gemäß LGPL bereitstellen und den
Austausch der dynamischen Bibliothek ermöglichen. Ab 0.5.0 enthält der Windows-Installer die dynamischen Bibliotheken, Lizenzhinweise und den zugehörigen projectM-Quellcode. Die übrigen Installer enthalten diese Bibliotheken nicht.

## Technische Grenzen

Unter Windows teilen sich Hauptfenster und externe Anzeige einen UI-Thread.
Wartet eines der Fenster auf den nächsten Bildwechsel, kann dadurch auch das
andere Fenster langsamer werden. Bei WGL mit geeigneter Treiberunterstützung
setzt die externe Anzeige ihr eigenes Swap-Intervall daher während der
gesamten Sitzung auf null. Die Deckansicht ist über einen Timer auf
30 Aktualisierungen pro Sekunde begrenzt. Der Visualizer taktet seine Bilder
selbst. Nur während der Animation wird auch das Swap-Intervall des Hauptfensters
auf null gesetzt. Beim Wechsel zur Deckansicht, bei einem Fehler oder beim
Schließen der Anzeige kehrt das Hauptfenster beim nächsten Zeichnen zur
bisherigen Einstellung zurück. Das externe Fenster gibt seine Einstellung
beim Abbau der Grafikfläche frei.
Im Messmodus mit `DRDJ_LIBRARY_PERF_PATH` behält das Hauptfenster seinen
eigenen Mess-Callback und seine bisherige Bildtaktung. Auf manchen Monitoren
können in der externen Deckansicht und während der Animation Bildrisse auftreten. Die globale Treibereinstellung
bleibt unverändert.

Unter Windows startet die Anwendung für projectM eine eigene Instanz derselben
EXE. Dadurch verwenden die DJ-Oberfläche und die privaten OpenGL-Flächen
getrennte Grafiktreiberzustände. Eine Prozessüberwachung beendet den
Hilfsprozess nach zehn Sekunden ohne Antwort auf eine einzelne Anfrage.
Eine Windows-Auftragsgruppe (Job Object) bindet ihn an die Lebensdauer des
Hauptprozesses. Wird der Start blockiert oder die Verbindung unterbrochen,
bleibt die Ausgabe schwarz. **Erneut versuchen** startet eine neue Instanz.

Der Audiothread schreibt nur in den vorab angelegten Ringpuffer des aktuellen
Ausgabestroms. Der Leser passt die Rate für die Visualisierung an. Ein eigener
Thread verwaltet OpenGL und projectM. Eine laufende native Operation kann die
nächste Animation verzögern. Widerrufene Anfragen dürfen kein Bild mehr liefern.
Beim unwiederbringlichen Verlust des Kontexts können native Ressourcen bis zum
Prozessende erhalten bleiben, damit kein Treibercode mit ungültigem Kontext
aufgerufen und kein noch aktiver nativer Code entladen wird.
