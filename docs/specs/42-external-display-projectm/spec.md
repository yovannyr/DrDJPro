# Spec 42 – Beide Decks und projectM auf dem externen Display

**Status** Implementiert · Native Sicht- und Hörabnahme offen · [Prüfprotokoll](pruefprotokoll.md) · [Einrichtung](PROJECTM.md) · Erweiterung von [Spec 29](../29-akai-remote-screen/spec.md)

Als DJ möchte ich auf demselben Bildschirm beide Decks im Blick behalten und
für das Publikum auf musikreaktive Animationen im Stil von Winamp MilkDrop
wechseln. Mein Mix läuft beim Umschalten unverändert weiter.

## Bedienung

**Ansicht → Externes Display öffnen** (Windows **Alt+Umschalt+D**) öffnet
weiterhin ein verschiebbares Fenster. Erneutes Öffnen aktiviert dieselbe
Sitzung. Ich ziehe das Fenster auf den Zielmonitor und wähle im Hauptfenster
unter **Ansicht → Externe Anzeige** den Modus und optional **Vollbild**.
Die Moduswahl ist bei geschlossenem Fenster deaktiviert. Alle neuen
Bedienelemente erhalten übersetzbare Namen und sind per Tastatur erreichbar.

| Modus | Inhalt des externen Fensters |
| --- | --- |
| Deck A / Deck B | Bisherige Einzelansicht mit lokaler Auswahl, Auflösung, Seiten, Widgets und MIDI-Einstellungen. Deck A ist der Startwert jeder neuen Sitzung. |
| Beide Decks | Links A, rechts B, gleich breit. Pro Seite eigener Frame und lesbarer Titel, Interpret sowie Spielzeit/Gesamtdauer. Ein leeres Deck zeigt seine Kennung und „Kein Titel“. |
| Visualizer (projectM) | Nur die Animation in Fensterauflösung, ohne Deckdaten, Statuszeile, Menü oder MIDI-Bedienung. Im Vollbild auch ohne Fensterrahmen und mit verborgenem Mauszeiger. |

Die lokale Auswahl in den Deckansichten und das Hauptmenü steuern denselben
Zustand. In **Beide Decks** gelten Auflösung (128 × 64 oder 128 × 32 je
Deck), Transportseite und Widget-Schalter für beide Seiten. Pegel, Loops
und Hot Cues stammen vom jeweiligen Deck. Metadaten bleiben als Unicode
zugänglich. Bei Platzmangel Titel kürzen und beide Bilder proportional
skalieren. Auch bei vier Slots bleibt die Zuordnung A/B.

**Beide Decks → Visualizer → Beide Decks** erfordert jeweils nur eine
Moduswahl im Hauptfenster. Monitor, Fenstergeometrie, Vollbildzustand und
Widget-Einstellungen bleiben erhalten. Nur die ausdrückliche Auswahl einer
Deckansicht gibt Deckdaten wieder frei. **Esc** im externen Vollbild
verlässt nur das Vollbild. Schließen beendet die Anzeigesitzung. Laufende
MIDI-Pads behalten beim Wechsel ihre Zuordnung und verarbeiten auch das
Loslassen. Beim Schließen gilt die bisherige Freigabelogik.

## Animationen und Ausfälle

Im Hauptfenster lässt sich ein lokaler Preset-Ordner wählen. Beim ersten
Start lädt projectM das erste ladbare `.milk`-Preset in stabiler
Dateinamenfolge. **Vorheriger** und **Weiter** wechseln zyklisch. Defekte
Einträge pro Wechsel höchstens einmal prüfen. Das zuletzt aktive Preset
innerhalb der Sitzung erneut verwenden, solange verfügbar. Keine Downloads,
kein Winamp-Prozess und keine vorausgesetzte Kompatibilität mit allen Presets.
Ein Release mit Visualizer soll mindestens ein geprüftes, zur Weitergabe
freigegebenes Preset als Standard enthalten. Lizenz und Herkunft von
Bibliothek, Presets und Texturen vor Auslieferung dokumentieren.

Ohne projectM-Unterstützung bleibt der Eintrag deaktiviert, den Grund
zeigt das Hauptfenster. Bei Aktivierung zuerst die Deckausgabe ausblenden
und schwarz darstellen, dann initialisieren. Fehlen nutzbare Presets oder
scheitern Grafikstart oder Rendering, bleibt die Ausgabe schwarz. Im
Hauptfenster erscheinen Ursache, **Erneut versuchen** und die Moduswahl.
Bei Stille keine alten Samples wiederholen. Die Animation darf ausklingen
und reagiert bei erneutem Signal automatisch. Kein automatischer Rücksprung
auf Deckdaten, auch bei Kontextverlust oder verspäteten Frames.

## Technischer Rahmen

1. In [RemoteDisplayWindow](../../../ui/remote-display.slint) und
   [remote_display.rs](../../../src/remote_display.rs) die bisherige
   Indexabfrage in `snapshot` durch explizite Deckauswahl ergänzen.
   Ein typisierter Modus steuert die Sitzung. Für A+B beide Snapshots im
   selben UI-Takt erfassen und als zusammengehöriges Paar über den
   vorhandenen Renderer ausgeben. Veraltete Ergebnisse nach Moduswechsel,
   erneutem Versuch oder Schließen anhand der Sitzungs- und Anforderungs-ID
   verwerfen. Anzeigewechsel verändern weder Deckzustand noch MIDI-Routing.
2. projectM 4 über die C-API hinter optionalem Cargo-Feature `projectm`
   kapseln. Zuerst Slint-Integration mit kompatiblem OpenGL-Kontext,
   eigenem Renderziel, Resize, DPI-Wechsel und Wiederherstellung des
   Grafikzustands nachweisen. Nur der Thread mit aktuellem Kontext darf
   projectM initialisieren, rendern und regulär freigeben. Kontextverlust
   gesondert behandeln. Keine Skalierung des kleinen Deckbilds für Visuals.
   Ziel sind 60 Bilder/s, bei Last 30, danach Bilder auslassen. Preset-Suche
   und Datei-I/O außerhalb von Audio-Callback und UI-Ereignisverarbeitung.
3. Den tatsächlich hörbaren Stereo-Master nach Summierung, Crossfader,
   Master-Effekten und Master-Gain vor der Geräteausgabe abgreifen.
   Reines Kopfhörer-Cue bleibt ausgeschlossen. Den Anschluss im aktiven
   Ausgabepfad nachweisen. Ein vorhandener `master_tap()`-Getter allein
   belegt keinen Datenfluss. Kein zweites Audiogerät öffnen.
4. Nur bei aktivem Visualizer PCM in einen vorab reservierten, begrenzten
   SPSC-Puffer kopieren. Pro Ausgabestrom genau ein Produzent und ein
   Konsument. Bei Platzmangel neue vollständige Stereoframes verwerfen und
   zählen. Der Leser überspringt Rückstände über 100 ms. Keine Locks,
   Allokationen, Wartezeiten, Logs oder Grafikaufrufe im Audio-Callback.
   Format- und Ratenanpassung für die gewählte API beim Leser durchführen.
   Bei Gerätewechsel, Signalabriss oder Modusende alte Daten verwerfen.
   Speicher erst nach bestätigter Abmeldung beider Seiten freigeben.

## Umsetzung und Abnahme

| Schritt | Nachweis vor Abschluss |
| --- | --- |
| 1 · Deckansichten | Automatisiert A/B mit unterschiedlichen Titeln, Zeiten, Loops und Cues prüfen, beide Auflösungen, leere Seite, vier Slots, wiederholtes Öffnen und gehaltenes Pad über den Wechsel hinweg abdecken. |
| 2 · Master-Signal | Testsignale links/rechts bei 44,1 und 48 kHz, Crossfader-Endlagen, Master stumm, ausschließlich Cue, Überlauf und Gerätewechsel prüfen. Gleiche Audioausgabe mit und ohne Abgriff, null zusätzliche Callback-Allokationen. |
| 3 · projectM | Builds mit und ohne Feature prüfen. Mit Test-Renderer verspätete Frames, fehlende Presets, Grafikfehler, Wiederanlauf und Schließen während des Ladens simulieren. Kein einziger Deckframe nach Umschaltung auf Publikumsausgabe. |
| 4 · Native Abnahme | Auf jeder freigegebenen Plattform mit echtem projectM und zweitem Monitor bei 1080p beide Modi 100-mal wechseln, Vollbild, Esc, Monitorwechsel und Presetwechsel prüfen. 30 Minuten unter Mixlast hören und messen. |

Im Prüfprotokoll Hardware, Grafiktreiber, Preset, Audiopuffer, Bildrate,
Callback-Laufzeiten (p99 und Maximum), Audioaussetzer und Speicherverlauf
mit und ohne Visualizer festhalten. Auf der Referenzhardware mindestens
30 Bilder/s im Mittel bei stabiler Wiedergabe, keine zusätzlichen
Audioaussetzer, kein fortlaufender Ressourcenanstieg und sichtbare Reaktion
auf Bassimpulse. Native Sicht- und Hörprüfung bleiben separat erforderlich.
