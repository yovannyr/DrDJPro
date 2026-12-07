# Einsätze üben und Harmonien vergleichen

Ein globaler Tonartwert sagt wenig darüber aus, ob ausgerechnet die letzte gesungene Silbe von A zur ersten Harmonie von B passt. Hier arbeitest du am tatsächlichen Ausschnitt. Kleine Änderungen an Einsatz, Tonhöhe und Zeitfenster lassen sich einzeln hören und wieder verwerfen.

## Einen Hot Cue genau auf den Anschlag setzen

Markiere in der Bibliothek einen Titel mit einem gespeicherten Hot Cue und öffne im Reiter Vorbereiten das Werkzeug Cue-Trim. Wähle zuerst den belegten Cue-Platz. Unter Free verschiebst du den Entwurf mit −1 frame oder +1 frame um einen Audioframe. Möchtest du dich am Rhythmus orientieren, wähle Beatgrid oder einen anderen belegten Cue als Referenz. Die Schritttasten arbeiten dann in Viertelschlägen. Einen bekannten Zeitpunkt kannst du auch in Sekunden bei Position (s) eingeben und mit Set in den Entwurf übernehmen.

Über PFL hörst du den neuen Einsatz im separaten Kopfhörerausgang, Stop beendet die Hörprobe. Erst Cue speichern verschiebt den gespeicherten Hot Cue in der Bibliothek. Mit Cancel verwirfst du den Entwurf.

![Cue 1 liegt bei 0,000000 Sekunden. In der deutschen Ansicht heißt die freie Referenz „Kostenlos“. Die beiden Frame-Tasten verschieben den Entwurf um jeweils einen Audioframe.](bilder/cue-trim.png)

*Cue 1 liegt bei 0,000000 Sekunden. In der deutschen Ansicht heißt die freie Referenz „Kostenlos“. Die beiden Frame-Tasten verschieben den Entwurf um jeweils einen Audioframe.*

### Den Konsonanten retten

Bei einem gesprochenen „Komm“ entscheidet der kurze Konsonant über die Verständlichkeit. Höre den vorhandenen Cue, verschiebe seinen Entwurf ein kleines Stück nach vorn und vergleiche. Speichere die Position, an der der ganze Anlaut hörbar ist und der vorherige Atemzug draußen bleibt.

## Die Tonart am Einstieg und Ausstieg nachsehen

Markiere einen Titel in der Bibliothek und öffne Vorbereiten → Lokale Keys. In der Abschnittsliste siehst du, wie sich die erkannte Tonart im Stück verändert. Gib bei Entry (s) den geplanten Einstieg und bei Exit (s) den Ausstieg in Sekunden ein. Ein leeres Ausstiegsfeld steht für das Titelende. Apply zeigt die beiden lokalen Tonarten. So kannst du etwa einen Refrain für den Übergang wählen, auch wenn das Intro in einer anderen Tonart steht. Bei uneindeutigen Passagen zeigt die App „Unknown“.

![Für den gewählten Ausschnitt können die lokalen Schätzungen am Ein- und Ausstieg unbekannt bleiben.](bilder/lokale-keys.png)

*Für den gewählten Ausschnitt können die lokalen Schätzungen am Ein- und Ausstieg unbekannt bleiben.*

### Ein Intro ohne Harmonie

Wähle als Einstieg erst einen reinen Schlagzeugtakt, dann einen Takt mit Bass und Akkord. Prüfe die Ergebnisse getrennt. „Unknown“ am ersten Punkt ist eine verwertbare Auskunft. Plane dort einen rhythmischen Übergang oder höre den späteren harmonischen Einsatz zusätzlich ab.

## Die Akkorde zweier Passagen vergleichen

Öffne bei ausgewähltem Bibliothekstitel Vorbereiten → Akkordpaar. Über Pick A… und Pick B… wählst du die beiden Titel und bestätigst jeweils mit Use as A oder Use as B. Gib für jede Seite den Start in Sekunden, den Tempofaktor bei Tempo × und bei Bedarf die Transposition in Halbtönen bei Pitch (st) an. Window (s) legt die Dauer des gemeinsamen Ausschnitts fest, B offset (s) verschiebt B zeitlich gegen A.

Compare stellt die geschätzten Akkorde beider Seiten auf derselben Zeitachse dar. Mit ‹ und › gehst du durch die Intervalle. Paar hören spielt den Ausschnitt über einen separaten Kopfhörerausgang, Stop beendet die Hörprobe. Um einen Quellenakkord zu korrigieren, gib ihn im Feld „Source chord or Unknown“ ein und wähle A bestätigen oder B bestätigen. Für den MIDI-Export braucht die betreffende Quelle ein gespeichertes Beatgrid. Wähle MIDI A oder MIDI B und einen Zielordner, um die bestätigten Akkorde dieser Quellpassage als MIDI-Datei zu speichern.

![A und B werden getrennt gewählt. Das gemeinsame Fenster und der zeitliche Versatz stehen unter den Quelltiteln.](bilder/akkordpaar.png)

*A und B werden getrennt gewählt. Das gemeinsame Fenster und der zeitliche Versatz stehen unter den Quelltiteln.*

### Acht Sekunden unter der Lupe

Vergleiche das Ende einer Gesangsphrase mit dem Anfang einer zweiten. Lasse Tempo und Transposition zunächst neutral. Verschiebe nur B und höre das Paar neu. Verschwindet die Reibung schon durch den späteren Einsatz, kannst du beide Originaltonhöhen beibehalten.

## Eine Folge von Hooks im richtigen Moment auslösen

Öffne Set → Set planen… → Wordplay → Cue-Übung. Damit kannst du prüfen, ob du mehrere markante Einsätze nacheinander zum gewünschten Zeitpunkt triffst. Die Übung spielt über die echten Decks. Stelle die Lautstärke vor Beginn entsprechend ein.

1. Markiere den Quelltitel in der Bibliothek und klicke im Übungsfenster Ausgewählten Track verwenden. Wähle einen auf Pad 1 bis 4 gespeicherten Hot Cue und drücke Add. Stelle auf diese Weise drei bis fünf Hooks zusammen. Mit Up und Down änderst du ihre Reihenfolge, Remove entfernt einen Schritt.
2. Wähle ab dem zweiten Schritt den gewünschten Zeitpunkt bei Target (s from start) und die erlaubte Abweichung bei ± (s). Set-Fenster übernimmt das Zeitfenster.
3. Lade den ersten Titel über In Deck A laden oder In Deck B laden in ein pausiertes Deck, beende aktive Loops und löse Sync. Start abspielen startet die Wiedergabe am ersten Hook. Für jeden weiteren Schritt muss der zugehörige Titel bereits auf einem Deck liegen. Löse seinen Hot Cue mit dem passenden MC4000-Pad oder mit Ausgewählten Hook abspielen aus.
4. Nächsten überspringen überspringt den nächsten Schritt. In der Schrittliste siehst du, wie genau du das Zeitfenster getroffen hast. Mit Ende der Wiederholung beendest du den Durchlauf und stoppst auch den letzten von der Übung gestarteten Hook.

![Das gezeigte Ziel liegt 30 Sekunden nach Beginn. Das Zeitfenster beträgt zwei Sekunden in jede Richtung.](bilder/hook.png)

*Das gezeigte Ziel liegt 30 Sekunden nach Beginn. Das Zeitfenster beträgt zwei Sekunden in jede Richtung.*

### Ein Hook als zeitliche Antwort

Lege drei markante Hooks auf die ersten vier Pads ihrer Titel. Gib dem zweiten Hook das gezeigte Ziel. Ein Einsatz bei 31 Sekunden liegt im Fenster, einer bei 33 Sekunden außerhalb. Lies die Rückmeldung und wiederhole genau den Übergang, bei dem du zu früh oder zu spät warst.

## Performance-Praxis · Einen markierten Einstieg wiederfinden

Lade einen Übungstitel mit vorbereitetem Hot Cue auf B. In der Aufnahme heißt der erste Punkt Entry. Starte kurz vor dem Punkt, höre bis zum Einsatz und rufe anschließend den belegten Pad-Platz auf. Zähle ab dort vier Schläge.

![Auf Deck B trägt der belegte Platz 1 den Namen Entry. CUE und PLAY liegen in der eigenen Transportreihe darunter.](bilder/performance-04.png)

*Auf Deck B trägt der belegte Platz 1 den Namen Entry. CUE und PLAY liegen in der eigenen Transportreihe darunter.*

**Prüfpunkt.** Der Sprung führt bei jedem Versuch zur selben musikalischen Stelle. Hörst du vor der nächsten Eins noch einen Auftakt, notiere ihn für die Übergabe.

---

[Inhaltsverzeichnis](README.md) · [Zurück · Mixer, Kopfhörer, Effekte und Sampler](03-mixer-effekte-sampler.md) · [Weiter · Bibliothek und Musikimport](05-bibliothek.md)
