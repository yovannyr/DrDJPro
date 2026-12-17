# Spec 40 – Eigener Arbeitsbereich für Prepare

**Stand 17. Dezember 2026 · UI-Slice · Classic, Modern und Performance**

**Ziel für den DJ.** Während ein Titel läuft, öffne ich Prepare, suche in der Bibliothek und sehe sofort, welchen Titel ich bearbeite. Für eine Stapelanalyse markiere ich weitere Titel mit Häkchen. Über „Decks“ kehre ich zur laufenden Wiedergabe zurück.

## Bedienung und Abnahme

- Prepare nutzt die Fläche der Decks, Wellenformen und des Mixers. Die Decks bleiben geladen. Die Rückkehr zur Bibliothek über „Decks“ löst keinen Transportbefehl aus. Suche, Auswahl und Analysemarkierungen bleiben erhalten.
- Analyse ist der Einstieg. BPM & Cues, Tonart und Werkzeuge zeigen jeweils nur die zugehörigen Aktionen. Geöffnete Editoren bleiben bis zum Abschluss oder Abbruch erreichbar.
- Aktiver Reiter, Mauszeiger und Tastaturfokus sind unterscheidbar. Suchfeld und benachbarte Buttons sind 22 px hoch und mittig ausgerichtet. Bei Platzmangel rückt die gesamte Suchzeile nach unten. Texte und Bedienelemente überdecken sich nicht.
- Die Auswahl betrifft einen Titel, Häkchen gelten für die Stapelanalyse. Der Zähler zeigt die Anzahl der Markierungen. Häkchen und Vorbereitungsstatus bleiben auch bei horizontal verschobenen Spalten erreichbar.
- Die Liste nutzt im Standardzustand mindestens 40 % der Fensterhöhe. Werkzeugbereich und Titelliste scrollen unabhängig. Der vertikale Bildlauf der Liste bleibt bei breiten Tabellen im Fenster.

## Prüfung und Grenzen

Das maximierte Fenster muss auf dem aktuellen Bildschirm allein nutzbar sein, auch wenn zwei oder drei Monitore angeschlossen sind. Der Werkzeugbereich scrollt bei Überlauf in beide Richtungen. Den Monitorwechsel mit unterschiedlichen Skalierungen separat am Gerät prüfen.

Mit Beispieldaten bei 850 × 600, 1280 × 720 und 1920 × 1080 prüfen. DE, EN und ES berücksichtigen. Titel auswählen, andere markieren, Werkzeug wechseln, zum Listenende scrollen und zu den Decks zurückkehren. Die Hörprüfung mit laufender Musik und die Prüfung am Controller erfolgen separat.

Keine Änderungen an Audio, Analyseverfahren, Datenbank oder gespeicherten Sets.
