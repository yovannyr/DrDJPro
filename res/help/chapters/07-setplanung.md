# Sets planen, vergleichen und exportieren

## Harmonisch passende Folgetitel suchen
Öffne Set → Set planen… und wechsle zu Tonartvarianten. Markiere den Ausgangstitel in der Bibliothek und übernimm ihn bei Anker-Titel mit Ausgewählten Track verwenden. Gib bei Max. Halbtöne an, um wie viele Halbtöne sich ein Kandidat höchstens verschieben darf. Varianten finden zeigt passende Titel, ihre Originaltonart und die vorgeschlagene Verschiebung. Mit Seed kannst du die Suche mit demselben Ausgangswert wiederholen.
Kennst du sowohl den Start- als auch den Wunschtitel, wechsle zu Bridge-Tracks. Markiere den Starttitel in der Bibliothek und drücke Ausgewählten Track verwenden neben Start A. Markiere dann den Zieltitel und drücke denselben Knopf neben Destination C. Begrenze bei Bedarf die Tempo- und Tonartabstände über Max BPM Δ und Max. Halbtöne. Brücken finden schlägt einen Titel B für die Verbindung vor. Wähle einen Treffer und höre die beiden Übergänge mit Hear A → B und Hear B → C über den separaten Kopfhörerausgang.

## Wünsche und Spielregeln für einen Gig festhalten
Öffne Vorbereiten → Gig-Plan. Gib unter Neuer Gig-Name einen Namen ein und klicke auf Create oder wähle einen vorhandenen Auftritt. Markiere einen Bibliothekstitel. Muss spielen kennzeichnet einen Pflichtsong, Request einen Wunsch und Für heute vermeiden einen für diesen Abend unerwünschten Titel. Du kannst einen Grund ergänzen. Erst Save ordnet die Auswahl dem Gig zu.
Nach dem Start eines Pflichtsongs wechselt sein Status auf erfüllt. Bei einem als Für heute vermeiden markierten Titel erinnert dich eine Warnung an deine Entscheidung. Clear entfernt die gespeicherte Regel.

## Die Reihenfolge einer Crate variieren
Wähle links eine gewöhnliche Crate mit mindestens zwei Titeln und öffne Set → Setliste zusammenstellen…. Hake in Original order die Positionen an, die feststehen sollen, etwa den Eröffnungstitel. Gib einen Seed ein und klicke auf Varianten generieren. Wähle eine Variante aus und prüfe ihre Reihenfolge. Unter Schwierige Übergänge kannst du einen schwierigen Übergang auswählen und mit Übergang hören über Kopfhörer prüfen. Reihenfolge anwenden übernimmt die Reihenfolge für diese Crate. Discard verwirft den Vorschlag.

## Wortmarken für einen Übergang sammeln
Öffne Set → Set planen… → Wordplay. Markiere einen Bibliothekstitel und wähle Neue Markierung auf ausgewähltem Track. Übernimm einen vorhandenen Gespeicherte Cue oder gib unter Position (s) die Zeit der gesungenen Phrase ein. Trage den Text bei Wort oder Phrase ein und klicke auf Save. Damit kannst du später zum Beispiel zwei Titel finden, in denen dasselbe Wort vorkommt.
Gib die genaue Phrase ein und klicke auf Search. Ein leeres Suchfeld zeigt alle Marken. Nächste Seite blättert weiter. Höre eine ausgewählte Marke mit Headphone-Preview an. Unter Cue-Übung kannst du die daraus geplanten Einsätze üben.

## Lautheit und Gesang zweier Passagen vergleichen
Öffne Set → Set planen… → Passages. Markiere den ersten Titel in der Bibliothek und klicke auf Use selected as A. Markiere den zweiten und klicke auf Use selected as B. Gib bei Start (s) für jeden Titel die Startposition und bei Shared duration (s) eine gemeinsame Dauer von 1 bis 16 Sekunden ein. Lautstärke messen zeigt die Differenz B minus A in LU. Ein positiver Wert bedeutet, dass die zweite Passage lauter ist. Für den zusätzlichen Schlagzeugvergleich müssen vorbereitete Drum-Stems vorliegen.
Hast du für beide Aufnahmen Vocal-Stems, kannst du prüfen, ob während des Übergangs zwei Stimmen gleichzeitig singen. Stelle die beiden Tempofaktoren und mit B delay (s) den Zeitversatz ein. Wähle Vokale Überlappungen finden, markiere einen Treffer und höre ihn mit Überlappung hören über Kopfhörer an.

## Ein Set auf einen anderen Rechner mitnehmen
1. Öffne Set → Portables Set exportieren…, beginne mit Neu und benenne das Set. Ausgewählte Spur hinzufügen ergänzt den markierten Titel, Prep-Warteschlange hinzufügen deine Vorbereitungsliste und Kiste hinzufügen eine gewählte gewöhnliche Crate. Entfernen löscht den gewählten Eintrag aus dem Entwurf.
2. Wähle Alle Originale einbeziehen oder für einzelne Einträge Original ein- oder ausschließen. Die Abspielgrenzen verkürzen die kopierten Dateien nicht.
3. Aktiviere Vorbereitete Stems einbeziehen (nur lokal) separat. Dafür brauchen alle Titel ein v4-Paket. Prüfe den Bedarf mit Paketgröße ermitteln und wähle Paket exportieren…. Kopiere den ganzen Ordner an seinen dauerhaften Platz. Die Originale bleiben dort. Die Stems werden beim Speichern in den Zielcache übernommen. Vier vierminütige Titel überschreiten dessen Standardgröße von 1024 MiB.
4. Wähle auf dem Zielrechner Paket öffnen… und darin die Datei set.json. Falls eine referenzierte Aufnahme fehlt, wähle mit Datei abgleichen… eine inhaltsgleiche Datei. Speichere das Set mit In Katalog speichern. Über Gespeichertes Set öffnen rufst du es später wieder auf.
5. Markiere im geöffneten Set einen verfügbaren Eintrag und lade ihn mit In Deck A laden oder In Deck B laden. Liegen unterschiedliche Cue-Belegungen vor, ersetzt erst die ausdrückliche Aktion Cue-Slots dieses Eintrags auf Bibliothekstitel anwenden die kollidierenden Bibliotheks-Cues.

## Clips auf der Set-Timeline anordnen
Öffne Set → Set-Timeline öffnen… und beginne mit Neu. Gib bei Project BPM das Projekttempo ein und bestätige mit Tempo einstellen. Markiere einen Bibliothekstitel und füge ihn mit Bibliotheks-Spur hinzufügen ein. Wähle den Clip im Projekt aus. At (s) bestimmt seinen Start auf der Timeline, Source (s) den Start innerhalb der Aufnahme und Length (s) die Dauer im Mix. Ergänze bei Bedarf Source BPM und First beat (s). Clip aktualisieren übernimmt die Werte.
Für eine automatisierte Blende wählst du die Kurve Level (dB), Low EQ (dB) oder Crossfader (0–1). Setze mit Clip time (s), Value und Set-Punkt die gewünschten Punkte je Clip. Punkt löschen löscht den gewählten Punkt. Save oder Speichern unter speichert das bearbeitbare Projekt. Open lädt es erneut. Quellen prüfen prüft die benötigten Aufnahmen. Über Quelle neu verknüpfen ordnest du eine verschobene Datei wieder zu.

## Einen Mix als WAV oder MP4 ausgeben
Begrenze den Ausschnitt mit Mix in (s) und Mix out (s). Clip markieren übernimmt die Grenzen des gewählten Clips, Überlappung markieren die seines Übergangs. Mit Hear first 16 s kannst du den Anfang des markierten Ausschnitts über den getrennten Kopfhörerausgang prüfen.
Export WAV schreibt die Audiodatei. Video exportieren rendert ein MP4, auf Wunsch mit Beat-Animation. Dafür muss FFmpeg mit libx264 und AAC über den Suchpfad PATH erreichbar sein. Stop / cancel beendet die Vorschau oder bricht einen laufenden Export ab.
