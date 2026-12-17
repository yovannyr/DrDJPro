# TrackSense · Zwei Abschnitte gemeinsam ausspielen

[Zum Handbuch](README.md) · [Einsätze und Harmonien](04-einsaetze-und-harmonie.md) · [Setplanung](07-setplanung.md)

Diese Übung gehört zum Entwicklungsstand von [Spec 38](../specs/38-tracksense/spec.md). Die Übung zeigt die erwarteten Werte. Das anschließende Praxisbeispiel gibt die Messwerte aus dem Windows-Versuch wieder.

## Acht Takte bis zum Wechsel

Wähle zwei lokale Titel mit gleichmäßigem 4/4-Takt und 120 BPM. Suche in A ein Outro und in B ein Intro von jeweils 16 Takten. Jede Hälfte soll acht Takte lang sein. Kontrolliere die erste Eins im Beatgrid. Pausiere beide Decks und löse Sync und aktive Loops.

1. Öffne die Phrasenübersicht. Stelle A an den Anfang von Takt 8 des Outros. Schalte **Resttakte** ein. Endet hier die erste Phrase nach acht Takten, bleibt noch ein Takt.
2. Schalte **Abschnitte** zu. Umfasst das Outro beide Phrasen, bleiben jetzt neun Takte. In Takt 9 sind es acht. Bei 120 BPM entspricht das 16 Sekunden. Der laufende Takt zählt mit.
3. Klicke in der Wellenform von B auf das Intro. Damit wählst du den Abschnitt im Editor aus. Die Wiedergabe startet erst mit Play.
4. Setze A an den Anfang von Takt 9. Wähle das Intro auf B und klicke auf **Enden ausrichten**. B ist das Zieldeck und sollte jetzt ebenfalls am Anfang von Takt 9 stehen. Bei einem gemeinsamen Start enden beide Abschnitte nach acht Takten. Für eine Korrektur versetzt du B mit **−1 Takt** oder **+1 Takt**.
5. Für einen anderen Übergang wähle auf B einen späteren Drop und **Vorab ausrichten**. Jetzt soll B acht Takte *vor* dem Drop stehen. Starte die Decks so, dass der Drop mit dem Ende des Outros zusammenfällt. Läuft A bereits, vergeht die Vorlaufzeit auch bei pausiertem B.

Die automatische Ausrichtung braucht zueinander passende, gleichmäßige Raster und genügend Musik vor dem Ziel. Prüfe bei einer Ablehnung den gewählten Abschnitt und die Downbeats. Bei Scratch, Rückwärtslauf oder einem Loop, der das Erreichen der Grenze verhindert, entfällt die Zeitprognose.

### Praxisbeispiel mit A als Zieldeck

Im [Windows-Versuch mit zwei Testtiteln](../specs/38-tracksense/TS-13-F1-F6.md) waren beide Decks pausiert. Das Outro auf A und das Intro auf B begannen jeweils bei 0 s. Beide waren als durchgehende Abschnitte von 16 Takten markiert. Falls die automatische Analyse nach acht Takten zwei Abschnitte anzeigt, prüfe die Grenze und verbinde sie bei Bedarf im Editor.

| Schritt bei 120 BPM | A · `A-outro.wav` | B · `B-intro.wav` |
|---|---|---|
| A auf 14,000 s und B auf 16,000 s setzen, **Resttakte** einschalten | −1 · 2,0 s | −8 · 16,0 s |
| **Abschnitte** einschalten | −9 · 18,0 s | −8 · 16,0 s |
| Outro auf A auswählen und **Enden ausrichten** drücken | −8 · 16,0 s | −8 · 16,0 s |
| **Resttakte** ausschalten | 9/16 | 9/16 |

Beim Umschalten auf **Abschnitte** ändert sich nur das Zählziel. Erst beim Ausrichten springt A zwei Sekunden vor. B bleibt an seiner Position.

**Vor dem Ausrichten** hat A noch neun Takte, B noch acht. Wähle im Editor das Outro auf A.

![Phrasenübersicht mit neun Resttakten auf A und acht auf B](bilder/tracksense-vorher.jpg)

**Nach dem Ausrichten** stehen beide Decks am Anfang von Takt 9. Die Restzeit beträgt jeweils 16,0 Sekunden.

![Nach dem Ausrichten zeigen A und B jeweils acht Resttakte](bilder/tracksense-nachher.jpg)

## Einen falsch erkannten Übergang korrigieren

Im **Abschnittseditor** wählst du Deck und Abschnitt. **An Abspielposition** übernimmt den Abschnitt und Takt am Abspielkopf. Wähle den Typ und bei Bedarf einen eigenen Namen. Mit **Name speichern** bleibt deine Bezeichnung am Titel.

- **Beginn verschieben** legt die gemeinsame Grenze mit dem vorigen Abschnitt auf die Eins des gewählten Takts.
- **Teilen** legt innerhalb des Abschnitts eine neue Grenze an. **Mit nächstem verbinden** behält den ersten Namen und übernimmt das Ende des zweiten Abschnitts.
- Beim Entfernen wächst der Vorgänger um den frei werdenden Teil. Beim ersten Abschnitt übernimmt der Nachfolger diesen Platz.
- Aktiviere **Zurücksetzen bestätigen**. **Auswahl wiederherstellen** übernimmt die erkannten Grenzen und Namen nur innerhalb des gewählten Zeitraums. **Erkennung wiederherstellen** entfernt alle Strukturkorrekturen dieses Titels. Eigene Hot Cues und das Grid bleiben bestehen.

Die Zeitpunkte sind Positionen in der Quelldatei. Ein Wechsel des Tempos beim Auflegen verschiebt sie nicht. Ändert sich die Titellänge oder erkennt der Guide auf A/B anhand von Audiostichproben eine andere Aufnahme, bleiben die gespeicherten Korrekturen zur Klärung erhalten. Die Markierung **Randstille** schneidet kein Audiomaterial ab.

## Übergänge bewerten und vorhören

Die gelbe Linie zeigt Energie je Takt. In den Vorschlägen steht links die Energie unmittelbar vor dem Ausstieg und rechts die am Einstieg. Die Energietoleranz begrenzt den Abstand dieser Werte. Bei 60 % und 30 % beträgt er 30 Prozentpunkte. Eine Toleranz von 30 % lässt dieses Paar durch den Energiefilter. Weitere Filter können es dennoch ausschließen. Ab 40 Prozentpunkten weist eine separate Warnung auf den großen Sprung hin.

Unter **Analyse** findest du die Herkunft des Rasters und der Tonart, die gemessene Lautheit des Titels und der Passage, den Spitzenpegel, einen Gain-Vorschlag und die eingestellte Verstärkung. Eine manuelle Tonart hat Vorrang. Fehlt eine lokale Bestimmung, ist der Ersatzwert des Titels gekennzeichnet. Bei ausgeschaltetem Keylock kann die Tempoänderung auch die Tonart verschieben. Ein Vorschlag ändert den Kanalpegel nicht.

Öffne in der Bibliothek **Cues und Titelauswahl** und dann **Titel finden**. **Ähnlich zur Auswahl** nimmt den markierten Titel als Ausgangspunkt. **Nach A** oder **Nach B** bewertet den nächsten Übergang und berücksichtigt zuletzt gespielte Titel. Wähle einen Treffer und höre den **Höhepunkt**, eine Stelle in der Wellenform oder die eingetragene Sekundenposition ab. Die dreisekündige Vorschau benötigt einen getrennten Kopfhörerausgang. Mit **Zurücksetzen** kehrst du zur angezeigten Bibliotheksseite zurück.

## Automatische Cues für mehrere Titel

1. Öffne in der Setplanung eine gespeicherte Smart-Playlist und wähle **Automatische Cues**. Für die aktuelle Bibliotheksauswahl einschließlich ihrer Filter öffnest du dieselbe Ansicht über **Cues und Titelauswahl**.
2. Wähle beispielsweise Pad 2, Typ **Drop**, erstes Vorkommen und 0 %. Übernimm die Regel. Mit 50 % läge der Cue in der Mitte dieses Drops. Alternativ leitet **Aus Liste lernen** pro Pad den häufigsten Typ mit Vorkommen und den mittleren Positionswert aus deinen eigenen Cues ab.
3. Prüfe den Entwurf und speichere ihn unter einem Namen. Wähle **Auf Titel anwenden** oder öffne die **Listenvorschau**. Klicke auf eine Ergebniszeile, um die Pads dieses Titels zu sehen. Bis zur Bestätigung kannst du abbrechen. Fehlende Dateien und nicht passende Abschnitte siehst du im Bericht.
4. Wähle in der Performance-Leiste den Hot-Cue-Modus. Klicke auf den Deckbuchstaben, um für dieses Deck zwischen den eigenen Pads und der mit ◆ markierten Automatik zu wechseln. Die Automatik verwendet auf C/D die gespeicherte Bibliotheksanalyse. Das Preset **Abschnittsfolge** stellt die chronologische Zuordnung wieder her.

## Abschnitte live spielen

Im Abschnittseditor springst du sofort, nach der gewählten Quantisierung oder zum nächsten Takt. **Abschnitt loopen** übernimmt seine tatsächliche Länge. Im Menü für den Takt-Sprung öffnet **Abschnitte und Vormerkungen** die Folge pro Deck.

Reihe Intro, Drop, Drop und Break ein. Markiere den Break und verschiebe ihn mit den Pfeilen vor den ersten Drop. Die zwei Einträge des Drops stehen für zwei Durchläufe. Du kannst einen Eintrag entfernen oder alle Vormerkungen abbrechen. Bei einem aktiven Loop dient dessen Ende als Auslöser. Sonst gilt das Ende des aktuellen Abschnitts.

Du kannst auch einen Hot Cue, Pause, den Start des vorbereiteten Gegendecks, einen Deckwechsel oder eine Stem-Schaltung vormerken. Für Stems muss der Stem-Mixer mit vorbereitetem Material aktiv sein. Ein fester Loop über zwei, vier oder acht Beats behält seine Länge. Im Live-Remix teilt **Nach Abschnitten teilen** den Titel für das Arrangement. Die Quelldatei bleibt dabei unverändert.

## Einen automatischen Wechsel vorbereiten

Spiele genau einen Bibliothekstitel auf A oder B. Pausiere das andere Deck. Ordne A links und B rechts zu, öffne beide Kanäle und stelle den Crossfader ganz auf die spielende Seite. Löse Sync und Loops. Pausiere C/D und beende Solo.

Öffne **Setplanung → Live-Warteschlange**. Wähle eine zuvor geöffnete Playlist, passende lokale Titel, die Vorbereitungsliste oder den ausgewählten Bibliothekstitel. Lass dir die Reihenfolge anzeigen und starte anschließend die Warteschlange.

| Einstellung | DJ-Mix | Auto Play |
|---|---|---|
| Tempo | Optional Auto-BPM mit bis zu 1,5 s Vorbereitung auf dem pausierten Zieldeck | Originaltempo |
| Überblendung | 15 bis 60 Sekunden als Obergrenze, bei kurzen Passagen kürzer | 0 bis 10 Sekunden, bei 0 direkter Wechsel |
| Randstille | Erkannte Randstille auslassen | Überspringen wählbar |
| Zeitlimit | Kein zusätzliches Limit | 0 bis 3600 Sekunden einschließlich Blende. 0 schaltet das Limit aus. Beim ersten laufenden Titel zählt die Zeit ab Titelbeginn, danach ab Einstieg. |

Im DJ-Mix kannst du nach dem Vorladen Ausstieg und Einstieg in Millisekunden der jeweiligen Quelldatei ändern. **Einmal übernehmen** gilt für dieses Paar. Fehlen verwertbare Abschnitte, arbeitet die Warteschlange mit einer zeitbasierten Blende. Du kannst sofort überblenden oder die Bedienung am aktuellen Faderstand übernehmen.

## Wenn die Anzeige stockt

Wähle in der Phrasenübersicht **Zeitverlauf** und starte die Erfassung. Stoppe sie nach der auffälligen Stelle. Kopiere die CSV-Daten, bevor du eine neue Erfassung beginnst. Sie umfassen höchstens 4096 Aktualisierungen. Vergleiche die verstrichene Zeit, ausgegebenen Audioframes, Fehlermeldungen des Ausgabestreams und Quellpositionen von A und B mit der Aufnahmezeit. Ein Treiber meldet nicht zwingend jeden hörbaren Aussetzer.
