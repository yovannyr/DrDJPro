# Spec 41 – Auto Play direkt aus einer Crate

**Status** Implementiert · Native Abnahme offen · [Prüfprotokoll](pruefprotokoll.md)

**Umfang** Classic, Modern, Performance und Fluid mit zwei und vier Decks

Als DJ möchte ich eine Crate auswählen und mit einem Klick auf **Auto Play**
ihre Titel der Reihe nach abspielen lassen. Ich muss weder ein Set anlegen
noch Titel zu Prepare hinzufügen oder vorher ein Deck starten.

## Bedienung in der Bibliothek

Der Button sitzt fest **unten links direkt unter der Crate-Liste**. Die Liste
scrollt darüber. Rechts vom Button stehen Anzahl und Gesamtdauer der Titel
in der aktuellen Auswahl. Bei unbekannter Dauer erscheint ein Gedankenstrich.
Die Skizze zeigt dieselbe Fußzeile vor und nach dem Start.

```text
  Bachata
▶ Cuba
  Merengue
──────────────────────────────────────────────────────────
[ ▶ Auto Play ]   24 Titel · 1 h 43 min

[ Ⅱ Pause ]       Cuba · 3 von 24   [ Jetzt überblenden ] [ Übernehmen ]
```

Die Bedienposition folgt dem Serato-Beispiel. Schrift, Symbole, Farben und
Fokusmarkierung stammen aus Dr. DJ Pro. Bei wenig Platz nutzt die Fußzeile
die Breite unter der Trackliste mit. Bestehende Bibliotheksaktionen bleiben
erreichbar. Alle Zustände sind ohne Hover und unabhängig von Farbe erkennbar.
Die Beschriftungen sind auf Deutsch und Englisch verfügbar. Tab erreicht
die Schaltflächen, Eingabe oder Leertaste löst die fokussierte Aktion einmal aus.

## Welche Titel laufen?

1. Die aktive lokale Crate oder Smart Crate bestimmt die Quelle. Suche, Filter
   und Sortierung gelten über **alle Ergebnisseiten**. Die Zahl neben dem
   Button entspricht dieser Ergebnismenge. Eine markierte Zeile ist kein Startpunkt.
2. Der Klick hält die Reihenfolge der Titel mit ihrer Dateiidentität fest.
   Die Wiedergabe beginnt beim ersten spielbaren Treffer. Bei nur einem
   spielbaren Titel läuft dieser einmal bis zum Ende.
3. Blättern, Umsortieren, Crate-Wechsel und spätere Änderungen an der Crate
   ändern den laufenden Durchgang nicht. Die Fußzeile zeigt weiter den Namen
   der gestarteten Crate. Erst ein neuer Start übernimmt die neue Auswahl.
4. Ohne aktive Crate, bei leerem Ergebnis oder während einer noch laufenden
   Suche ist der Start gesperrt. Der Grund steht in der Statuszeile.

## Wiedergabe und manuelle Kontrolle

- **Start** ist nur bei ruhenden Decks A und B möglich. Die vorhandenen
  Schutzprüfungen für Auto Play gelten auch hier. Bei laufendem Transport,
  vorgemerktem Start, laufendem Ladevorgang oder aktiver Automatik wird kein
  Start nachgeholt. Die App erklärt den Konflikt und lässt die Wiedergabe
  unverändert. Pausiert geladene Titel auf A und B dürfen beim Start ersetzt werden.
- **Laden** sperrt weitere Startklicks. Deck A startet nach erfolgreichem
  Laden, B bereitet den Folgetitel vor. Danach wechseln sich A und B ab.
  C und D bleiben unverändert. Ein Ansichtswechsel startet keinen zweiten Lauf.
- **Übergang** nutzt das Originaltempo und die bestehende Auto-Play-Einstellung
  von 0 bis 10 Sekunden. Bei 0 Sekunden beginnen die Titel nacheinander
  ohne Überlappung. Es gibt keine automatische BPM-Anpassung.
- **Pause** hält die beteiligten Transporte und eine laufende Überblendung
  an. **Fortsetzen** führt beides an derselben Stelle weiter.
- **Jetzt überblenden** startet den Wechsel vorzeitig und ist nur bei
  vorbereitetem Folgetitel außerhalb eines laufenden Übergangs verfügbar.
- **Übernehmen** beendet die Automatik sofort, auch beim Laden oder in Pause.
  Transportzustände und aktuelle Mixerwerte bleiben erhalten. Ausstehende
  Ladevorgänge dürfen danach keinen Titel starten oder Regler bewegen.
- **Ende** nach dem letzten Titel. Die Fußzeile zeigt wieder **Auto Play**.
  Es gibt keine Wiederholung und keinen Wechsel in eine andere Crate.
- **Dateifehler** überspringen den betroffenen Eintrag einmal mit sichtbarem
  Hinweis. Der laufende Titel spielt weiter, bis ein Nachfolger bereit ist
  oder der Titel endet. Fehlt jeder spielbare Nachfolger, endet der Lauf
  mit einer Meldung. Keine Endlossuche und keine Überblendung ins Leere.

## Technische Grenzen

Die Crate liefert eine weitere Quelle für die vorhandene Auto-Queue in
`src/controller/auto_queue`. Der Einstieg gehört in `ui/library.slint`.
Die bestehende Set-Wiedergabe, Prepare und gespeicherte Listen bleiben
unverändert. Kein zweiter Wiedergabecontroller. Ergebnisermittlung und
Dateiprüfungen laufen außerhalb des Audiocallbacks. Vor dem Start werden
Bibliotheksversion und Deckzustand erneut geprüft.

## Abnahme

| ID | Prüfung | Erwartung |
|---|---|---|
| 41-01 | Crate mit 24 Titeln öffnen, in der Liste scrollen, einmal klicken | Button bleibt unten links. A startet Titel 1 ohne weiteren Dialog. B bereitet Titel 2 vor. |
| 41-02 | Smart Crate filtern, absteigend sortieren, auf Seite 2 eine Zeile markieren | Alle Treffer laufen ab Seite 1 in der angezeigten Reihenfolge genau einmal. |
| 41-03 | Während der Wiedergabe die Crate wechseln und neu sortieren | Quelle und Folge bleiben stabil. Nach Übernahme nutzt ein neuer Start die neue Auswahl, sobald A und B ruhen. |
| 41-04 | Leere Crate, Einzeltrack, fehlende erste und letzte Datei sowie ausschließlich defekte Dateien prüfen | Klarer Status, korrektes Ende, keine Wiederholung und kein Hängenbleiben. |
| 41-05 | Bei spielendem A starten, danach A stoppen. Im Ruhezustand doppelt klicken | Kein verzögerter Start. Der Doppelklick erzeugt nur einen Lauf. |
| 41-06 | Mit 0 und 10 Sekunden testen, vorzeitig wechseln, während der Blende pausieren und fortsetzen | Richtige Dauer, konstantes Originaltempo, keine Sprünge oder doppelten Starts. |
| 41-07 | Beim Laden, in Pause und während der Blende übernehmen | Keine spätere automatische Transport- oder Mixeraktion. |
| 41-08 | Alle vier Ansichten mit zwei und vier Decks, schmalem Fenster und Tastatur prüfen. Während der Wiedergabe Ansicht wechseln | Bedienung bleibt erreichbar, Audio läuft ohne Aussetzer, C/D und Bibliotheksauswahl bleiben erhalten. |
| 41-09 | Bestehendes Set starten und Prepare sowie manuelles Laden, Transport und Mixer prüfen | Bestehende Abläufe funktionieren unverändert. |

Für die Umsetzung sind Reihenfolge, Zustandswechsel und Fehlerfälle automatisiert
zu testen. Sicht- und Hörprüfungen je Ansicht und Deckzahl separat als
**bestanden**, **fehlgeschlagen** oder **nicht geprüft** dokumentieren.
