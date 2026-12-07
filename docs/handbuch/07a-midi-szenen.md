# MIDI-Szenen und Begleitung

Eine MIDI-Note beschreibt, was gespielt werden soll. Die Audioaufnahme enthält bereits den Klang. Im Szeneneditor kannst du vom gehörten Motiv zu bearbeitbaren Noten und von dort zur Begleitung gelangen. Halte die erste Szene kurz genug, um jeden Ton noch selbst prüfen zu können.

## Eine Szene anlegen und wieder öffnen

Mit dem Szeneneditor kannst du eine Melodie als MIDI-Noten festhalten und eine passende Bass- oder Akkordbegleitung ausprobieren. Öffne Set → Set planen… → MIDI scene editor, beginne mit New und gib der Szene einen Namen. Lege BPM, Taktart, Taktanzahl (Bars) und Tonart (Key) fest. Bestätige mit Confirm timing / key.

Wähle Save und einen Ordner. Die Szene wird unter ihrem Namen mit der Endung .drdjscene.json gespeichert. Zum Weiterarbeiten trägst du denselben Szenennamen ein, wählst Open und dann den Ordner. Undo nimmt den letzten Bearbeitungsschritt zurück.

![Die Szene zeigt ein bestätigtes Melodie-Ereignis. Tempo, Taktart und Tonart stehen über den Reitern.](bilder/szene.png)

*Die Szene zeigt ein bestätigtes Melodie-Ereignis. Tempo, Taktart und Tonart stehen über den Reitern.*

### Eine lesbare erste Szene

Beginne mit vier Takten in C-Dur bei 120 BPM. Lege als erstes Ereignis C4 an. Speichere die Szene, öffne sie wieder und kontrolliere Tonart, Taktzahl und das Ereignis. Ein gespeichertes MIDI-Ereignis und ein exportierter Audiomix sind zwei verschiedene Arbeitsergebnisse.

## Noten bearbeiten und Sampler-Pads koppeln

Wähle im Reiter Events die Rolle Melody, Accompaniment oder eines der vier Pads. Mit Pitch und Velocity legst du Tonhöhe und Anschlagstärke fest. Start-Takt und Duration bestimmen Einsatz und Länge in MIDI-Ticks. Approved bestätigt die Note. Add legt sie an. Für Änderungen an einer vorhandenen Note markierst du die Zeile und klickst nach der Bearbeitung auf Update. Remove entfernt die gewählte Note.

Im Reiter Sampler-Groove wählst du die Pad-Spuren, die denselben Groove erhalten sollen. Stelle mit Intensity (%) die Stärke und mit Max shift (ms) die maximale zeitliche Verschiebung ein. Groove anwenden übernimmt beides. Über Sampler-Groove hören hörst du das Ergebnis am separaten Kopfhörerausgang.

![Die vier Padspuren lassen sich im Groove-Reiter auswählen. Stärke und maximale Verschiebung sind getrennte Größen.](bilder/groove.png)

*Die vier Padspuren lassen sich im Groove-Reiter auswählen. Stärke und maximale Verschiebung sind getrennte Größen.*

### Die Snare bewegt sich, die Kick bleibt

Kopple für einen Versuch nur die gewünschten Padspuren. Erhöhe die Verschiebung vorsichtig und höre denselben Takt noch einmal. Wenn schon die Kick ihren festen Platz verliert, prüfe die ausgewählten Spuren. An einer einzelnen Note unterscheidest du Velocity von der zeitlichen Position.

## Eine Audiophrase in Melodienoten übertragen

1. Bestätige zuerst das Szenentempo. Markiere in der Bibliothek eine Aufnahme mit gut erkennbarer einstimmiger Melodie und öffne den Reiter Audio-Phrase. Wähle Original / isolated file oder einen vorbereiteten Bass- oder Gesangs-Stem.
2. Grenze die Passage mit Source start (s) und Duration (s) auf höchstens 60 Sekunden ein. Ausgewähltes Audio verknüpfen verknüpft den Ausschnitt mit der Szene. Original hören spielt ihn am Kopfhörer.
3. Ausgewählten Track transkribieren ermittelt Notenvorschläge und ersetzt damit die bisherigen Melodie-Ereignisse der Szene. Prüfe die Tonhöhen und Einsätze im Reiter Events. Setze bei passenden Noten Approved und übernimm es mit Update.
4. Vergleiche die bestätigten Noten über Noten hören mit der Originalpassage. Export melody MIDI schreibt die Melodie in den gewählten Ausgabeordner.

![Der Reiter Audio-Phrase bietet Quelle, Startzeit, Dauer, Transkription und MIDI-Export.](bilder/transkription.png)

*Der Reiter Audio-Phrase bietet Quelle, Startzeit, Dauer, Transkription und MIDI-Export.*

### Vier gesungene Töne

Nimm einen kurzen, einstimmig gesungenen Ruf. Wähle nur dessen eigentliche Länge. Vergleiche Vorschlag und Original Note für Note. Korrigiere einen falsch erkannten Ton im Ereigniseditor und bestätige erst dann die Note. Speichere vor einem neuen Transkriptionsversuch die vorherige Szene, wenn du sie behalten möchtest.

![Der Audioclip liefert Notenvorschläge. Die bestätigten Ereignisse kannst du weiterbearbeiten und musikalisch neu verwenden.](bilder/midiweg.png)

*Der Audioclip liefert Notenvorschläge. Die bestätigten Ereignisse kannst du weiterbearbeiten und musikalisch neu verwenden.*

## Eine Bass- oder Akkordbegleitung erzeugen

Verwende eine viertaktige Szene mit bestätigter Dur- oder Molltonart, bestätigtem Tempo und bestätigten Melodienoten. Klicke im Reiter Accompaniment auf Bass- und Akkordvarianten generieren. Über Nur Original, Bass hören und Akkorde hören vergleichst du die Varianten mit der verknüpften Passage am Kopfhörer. Vorschau stoppen beendet das Vorhören. Bass verwenden oder Akkorde verwenden übernimmt die gewünschte Begleitung. Export accompaniment MIDI schreibt sie als MIDI-Datei.

![Der Begleitungsreiter führt von den Varianten über die Hörprobe bis zum Übernehmen und Export.](bilder/begleitung.png)

*Der Begleitungsreiter führt von den Varianten über die Hörprobe bis zum Übernehmen und Export.*

### Bass oder Akkorde unter derselben Melodie

Teste bei bestätigter viertaktiger Melodie zunächst nur die Bassvariante. Höre danach die Akkordvariante an derselben Stelle. Achte auf den tiefsten Ton und darauf, ob der Einsatz der Melodie verständlich bleibt. Übernimm die Variante, die in deiner geplanten Instrumentierung noch Platz lässt.

## Noten auf eine andere Tonleiter übertragen

Wähle im Reiter Scale den Grundton und Dur oder Moll für die Ausgangs- und die Zieltonleiter. Klicke auf Noten zuordnen. Prüfe die vorgeschlagenen Änderungen. Bei einem chromatischen Ton oder einem Ton außerhalb des MIDI-Bereichs behält Original-Pitch beibehalten die bisherige Tonhöhe. Für eine eigene Entscheidung gibst du die gewünschte MIDI-Tonhöhe ein und bestätigst mit Use MIDI pitch.

Vergleiche Ausgangs- und Zielfassung mit Quelle hören und Ziel hören. Mapping anwenden übernimmt die geprüfte Zuordnung in die Szene. Mit Discard verwirfst du den Vorschlag.

![In der realen Vorschau wird aus MIDI 60 (C4) MIDI 62 (D4). Der erste Skalengrad bleibt erhalten.](bilder/tonleiter.png)

*In der realen Vorschau wird aus MIDI 60 (C4) MIDI 62 (D4). Der erste Skalengrad bleibt erhalten.*

### C-Dur nach D-Dur

Wähle für eine kurze C-Dur-Szene D-Dur als Ziel. Prüfe am ersten C, ob es zum D wird. Enthält deine Phrase zusätzlich einen chromatischen Durchgangston, entscheide für diesen Ton einzeln über die Tonhöhe. Höre beide Fassungen, bevor du das Mapping anwendest.

## Performance-Praxis · Ein viertaktiges Motiv für den Übergang anlegen

Öffne aus dem Performance-Pult Set → Plan a set… → MIDI scene editor. Stelle für die Übung 120 BPM, 4/4, vier Takte und C:maj ein. Bestätige mit Confirm timing / key. Trage unter Events den ersten Melodieton auf Start tick 0 ein und füge ihn mit Add hinzu.

![Der Szenenkopf zeigt Tempo, Zähler, Nenner, Taktanzahl und Tonart. Events ist der gewählte Reiter.](bilder/performance-07a.png)

*Der Szenenkopf zeigt Tempo, Zähler, Nenner, Taktanzahl und Tonart. Events ist der gewählte Reiter.*

**Prüfpunkt.** Im Ereignisbereich erscheint der Ton mit seinem Startwert. Zähle beim späteren Abspielen vier Takte zu je vier Schlägen, bevor du zum Einsatz im Deck zurückkehrst.

---

[Inhaltsverzeichnis](README.md) · [Zurück · Sets planen, vergleichen und exportieren](07-setplanung.md) · [Weiter · Audio, Controller und externes Display](08-audio-und-controller.md)
