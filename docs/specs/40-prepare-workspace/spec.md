# Spec 40 – Prepare im unteren Bibliotheksbereich

**Stand 17. Dezember 2026 · Korrektur nach dem Live-Test · Classic, Modern und Performance**

**Ziel für den DJ.** Ich sehe die laufenden Decks, Wellenformen und den Mixer auch beim Vorbereiten. Der Wechsel zwischen Library, Files und Prepare ändert nur den Inhalt unten. Die Vollansicht aus dem ersten Entwurf entfällt.

## Bedienung und Abnahme

- Die Bibliothek beginnt in allen drei Reitern an derselben Stelle. Transport und Drag-and-drop auf sichtbare Decks bleiben bedienbar. Der Wechsel löst keinen Transportbefehl aus. Suche, Auswahl und Analysemarkierungen bleiben erhalten.
- „Dateien analysieren“ bleibt neben den Bibliotheksreitern. Analyse, BPM & Cues, Tonart und Werkzeuge zeigen nur die jeweilige Aufgabe. Die Pfeiltaste am rechten Rand klappt die Werkzeuge ein. Ein Klick auf eine Gruppe öffnet sie wieder.
- Die Werkzeugfläche hat 56 px Höhe. Ein geöffneter Detail-Editor ersetzt die Gruppenleiste und nutzt bis zu 96 px. Inhalte mit Überlauf sind unabhängig von der Liste scrollbar. Suchfeld und benachbarte Buttons sind 22 px hoch und mittig ausgerichtet. Bei Platzmangel rückt die gesamte Suchzeile nach unten.
- Auswahl und Markierungen sind getrennt beschriftet. Häkchen und Vorbereitungsstatus bleiben in einer festen Spalte links. „Details“ blendet den ausführlichen Status pro Titel ein. In der kompakten Ansicht passen bei rund 290 px Bibliothekshöhe mindestens vier vollständige Titel unter die geöffneten Werkzeuge.
- Jede Ansicht muss auf dem aktuellen einzelnen Bildschirm nutzbar sein. In kleinen Fenstern behält der obere Bereich sein gewohntes Scrollverhalten.

## Prüfung und Grenzen

Mit Beispieldaten bei 850 × 600, 1280 × 720, 1920 × 1032 und 1920 × 1080 prüfen. DE, EN und ES berücksichtigen. Deck- und Bibliotheksposition vor und nach Tabwechsel vergleichen. Werkzeuge separat scrollen und einklappen, Details umschalten, Spalten verschieben und die Liste bis zum Ende scrollen. Monitorwechsel mit unterschiedlicher Skalierung, Controller und Hörprüfung mit laufender Musik bleiben separate Praxisprüfungen.

Keine Änderungen an Audio, Analyseverfahren, Datenbank oder gespeicherten Sets.
