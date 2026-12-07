# Mixer, Kopfhörer, Effekte und Sampler

Zwei einzeln gut klingende Titel können im Übergang zusammen zu laut werden. Beginne deshalb am Eingang jedes Decks, höre B am Kopfhörer vor und entscheide dann, was im Raum ankommen soll. Effekte und Samples kommen erst hinzu, wenn dieser trockene Übergang trägt.

## Pegel einstellen und Bässe beim Übergang tauschen

Öffne in Classic EQ. TRIM (in Modern Gain) passt den Eingangspegel eines Titels an. LOW, MID und HIGH regeln Bässe, Mitten und Höhen. Für einen Übergang mit zwei kräftigen Basslinien kannst du LOW auf B zunächst absenken. Wenn B übernimmt, nimm auf A die Bässe zurück und bringe LOW auf B wieder zur Mitte. FILTER links von der Mittelstellung lässt die tiefen Frequenzen durch, rechts die hohen. OFF neutralisiert den Filter. ZURÜCKSETZEN setzt Trim, EQ und Filter dieses Decks zurück.

Der Kanalfader bestimmt den Anteil eines Decks, der CROSSFADER blendet zwischen A links und B rechts über. PRE misst nach Trim und EQ, vor den Fadern. PRE LAST zeigt den letzten Messwert eines inaktiven Decks. Ist schon PRE zu hoch, senke TRIM. Steigt erst BUS PEAK beim Überblenden zu stark an, senke den Kanalpegel oder reduziere den Effektanteil.

![Von links nach rechts siehst du Trim, die drei Frequenzbänder und den Filter von Deck A.](bilder/eq.png)

*Von links nach rechts siehst du Trim, die drei Frequenzbänder und den Filter von Deck A.*

### Der Bass wechselt die Seite

Starte mit einer kräftigen Kick auf A. Lass die Höhen von B dazukommen und nimm seine Tiefen zunächst zurück. Tausche die Bässe auf der Eins. Höre auf den kurzen Moment, in dem entweder beide Basslinien Platz beanspruchen oder das Fundament ganz verschwindet. Vergleiche PRE und BUS PEAK an dieser Stelle.

## Einen Einsatz vorhören und ein Signal analysieren

Öffne MON in Classic oder Einstellungen → Kopfhörer und Vorhören…. Für getrenntes Vorhören brauchst du einen separat ansteuerbaren Kopfhörerkanal. Aktiviere CUE A (pre-fader) oder CUE B (pre-fader), in Modern PFL am Kanalzug. So kannst du das spielende Deck bei geschlossenem Kanalfader abhören. HEADPHONE LEVEL regelt die Kopfhörerlautstärke. Mit MIX blendest du im Kopfhörer vom Cue-Signal zum Master. Bei CUE TEILEN liegt der Cue in Mono links und der Master in Mono rechts.

Öffne im Monitorbereich Quellen-Monitor, um das tatsächlich anliegende Signal zu untersuchen. Wähle Deck A oder Deck B für das Signal vor dem Fader oder Master für den fertigen Mix. Lass einige Sekunden Musik laufen. Die Anzeige schätzt BPM, Tonart und Einzelton. Bei Stille oder einem musikalisch uneindeutigen Signal können einzelne Angaben „unknown“ bleiben.

![Im Monitor stellst du die Kopfhörerlautstärke und die Mischung zwischen Cue und Master ein.](bilder/monitor.png)

*Im Monitor stellst du die Kopfhörerlautstärke und die Mischung zwischen Cue und Master ein.*

### Eine Quelle eindeutig erkennen

Lass A am Master spielen und B bei geschlossenem Kanalfader laufen. Wechsle im Quellen-Monitor von Deck B zu Master. Vergleiche die Anzeige mit dem jeweils gewählten Signal. Eine stille oder reine Schlagzeugpassage liefert oft zu wenig harmonische Information für eine sichere Tonart.

## Eine Effektkette aufbauen und wiederverwenden

Öffne FX und wähle auf dem gewünschten Deck Slot 1, Slot 2 oder Slot 3. Der Ton durchläuft die drei Plätze nacheinander. Wähle Delay für ein Echo, Low-pass zum Abdunkeln oder High-pass zum Ausdünnen. Schalte den Platz mit Enabled ein. Bei den Filtern regelt Filter intensity die Stärke.

Für ein Echo im Takt wähle bei Delay die Zeitbasis Deck BPM und etwa 1/2 beat. Dry/Wet mischt Original und Echo, Feedback bestimmt die Stärke der Wiederholungen. Fehlt ein geeignetes Grid, nutze Milliseconds für eine feste Verzögerung oder Tap BPM für ein eigenes Tempo. Tippe TAKT mindestens dreimal im Takt. Eine Sekunde Halten setzt die Zeitbasis auf Deck BPM zurück. Speichere die ganze Kette mit SPEICHERN auf einem der acht Presetplätze dieses Decks. Mit LOAD rufst du sie wieder ab.

![Slot 1 zeigt Delay mit Zeit, Feedback und Dry/Wet. Die Slot-Auswahl sitzt darüber.](bilder/fx.png)

*Slot 1 zeigt Delay mit Zeit, Feedback und Dry/Wet. Die Slot-Auswahl sitzt darüber.*

### Ein Echo in die Lücke setzen

Bei 120 BPM dauert ein Schlag 500 ms. Stelle das Delay auf einen halben Beat oder vergleichsweise auf 250 ms. Spiele eine kurze Silbe mit einer anschließenden Pause. Erhöhe zuerst nur Dry/Wet, dann nur Feedback. Höre, welche Einstellung die erste Wiederholung lauter macht und welche weitere Wiederholungen hinzufügt.

## Ein Sample vorhören und spielen

Öffne in Classic SAMPLER. Jeder der vier Plätze spielt einen Clip. LOAD öffnet die Dateiauswahl. Möchtest du vorher mehrere Samples vergleichen, klicke beim gewünschten Platz auf BROWSE, dann auf Ordner wählen. Klicke eine Datei an oder blättere mit Previous und Next. Bei eingerichtetem separatem Kopfhörerausgang hörst du die Auswahl. Mit Assign to slot 1 bis Assign to slot 4 weist du sie dem angezeigten Platz zu.

PLAY spielt den Clip einmal. Erneutes Drücken startet ihn von vorn. Mehrere Plätze können gleichzeitig klingen. STOP beendet einen Clip, ALLE STOPPEN alle laufenden Clips. LÖSCHEN entfernt die Zuordnung des Platzes. SAMPLER LEVEL regelt die gemeinsame Lautstärke. Der Sampler geht direkt in den Mastermix. Er bleibt beim Überblenden hörbar und ist beim Vorhören im Masteranteil enthalten.

Verwende kurze Mono- oder Stereoclips bis zehn Sekunden und höchstens 480.000 Audioframes. Die Abtastrate des Samples darf maximal so hoch sein wie die des Ausgangs. Beim nächsten Start stehen die gespeicherten Plätze wieder bereit und warten auf PLAY.

Auch das Tempo des Samplers bleibt beim Ändern der Deckgeschwindigkeit eigenständig. Ein kurzer Effektklang verträgt das oft gut. Für einen längeren rhythmischen Loop überprüfst du das Zusammenspiel über mehrere Takte.

![Jede der vier Zeilen besitzt eigene Lade-, Start- und Stopptasten. Darunter liegt der gemeinsame Pegel.](bilder/sampler.png)

*Jede der vier Zeilen besitzt eigene Lade-, Start- und Stopptasten. Darunter liegt der gemeinsame Pegel.*

Im [Übungsaudio](Dr_DJ_Pro_Uebungsaudio.zip) findest du zwei kurze Klänge im Ordner **Sampler**. Lade *Pad 1.wav* und *Pad 2.wav* in zwei getrennte Plätze. Beide sind kurz genug für die Samplebank.

### Eine Antwort auf die Snare

Lade einen kurzen Clap auf Platz 1. Lass A spielen und tippe den Clap zunächst auf zwei und vier. Bewege den Crossfader bei leiser Lautstärke. Der Clap bleibt im Master. Ist er zu dominant, ändere den Sampler-Level, dann spiele dieselbe Figur ein zweites Mal.

## Pads stimmen, Samples schichten und tonal spielen

Öffne im Sampler Pad-Tools und wähle Pad 1 bis Pad 4. Unter Tuning stellst du den Grundton als MIDI-Notennummer bei Root (MIDI) ein. Mit Correction (ct) stimmst du das Sample in Cent. Über Reference · PFL kannst du den gewählten Referenzton im Kopfhörer vergleichen. Stimmung bestätigen übernimmt die Einstellungen für das Pad, Reset setzt die Stimmung zurück.

Unter Layers kannst du etwa einen tiefen Kick mit einem kurzen Klick kombinieren. Gib der Kombination einen Namen. Lege mit Delay (ms), Level (%) und Pan (L/R) den Einsatz, den Pegel und die Stereoposition beider Samples fest. Zweites Sample auswählen und anwenden wählt die zweite Datei und erstellt die Kombination. Spätere Änderungen übernimmst du mit Bearbeitungen anwenden.

Für tonale Pads öffne Tonale Pads. Mit Use deck A key oder Use deck B key übernimmst du die Tonart als Vorschlag für die Bank. Prüfe die Zuordnung und höre sie über Audition · PFL an. Bank bestätigen aktiviert sie. Normale Pads schaltet auf die normale Spielweise zurück.

![Die beiden Layer haben je eine eigene Verzögerung, Lautstärke und Panoramaposition.](bilder/pad-layer.png)

*Die beiden Layer haben je eine eigene Verzögerung, Lautstärke und Panoramaposition.*

### Kick und Klick ausrichten

Nimm einen tiefen Impuls und einen kurzen hellen Klick. Beginne mit beiden in der Mitte und ohne Verzögerung. Versetze nur den Klick um wenige Millisekunden. Wird aus dem gemeinsamen Anschlag ein hörbarer Doppelschlag, gehe zum vorherigen Wert zurück. Für eine melodische Bank prüfst du vorher den Grundton eines einzelnen Pads am Referenzton.

![MIDI-Note 69 entspricht A4. Bei einer Referenz von 440 Hz kannst du diesen Ton mit einem gestimmten Sample vergleichen.](bilder/pad-stimmung.png)

*MIDI-Note 69 entspricht A4. Bei einer Referenz von 440 Hz kannst du diesen Ton mit einem gestimmten Sample vergleichen.*

## Eine Pad-Phrase aufnehmen und ein Fill einspielen

1. Öffne im Sampler Patterns / Fill. Wähle Base · 4 bars für das Grundmuster oder Fill · 1 bar für die Variation. Stelle die BPM ein.
2. Drücke Record und spiele die geladenen Pads 1 bis 4 im gewünschten Rhythmus. Ende des Takes beendet die Aufnahme. Mit Take hören kannst du den Entwurf über einen separaten Kopfhörerausgang prüfen.
3. Ziel ersetzen ersetzt das gewählte Muster durch die Aufnahme. Discard verwirft den Entwurf. Nimm auf dieselbe Weise ein Fill auf.
4. Starte das Grundmuster mit Basis abspielen. Warteschlückenfüllung merkt das gespeicherte Fill vor. Mit Füllen abbrechen nimmst du die Vormerkung zurück. Muster stoppen beendet das laufende Muster.

![Im Patternfenster wählst du den viertaktigen Basisteil oder den eintaktigen Fill und stellst das Tempo ein.](bilder/pattern.png)

*Im Patternfenster wählst du den viertaktigen Basisteil oder den eintaktigen Fill und stellst das Tempo ein.*

### Vier Takte, eine Antwort

Nimm eine sparsame viertaktige Basis auf. Spiele für das eintaktige Fill nur die letzten beiden Schläge dichter. Merke es bei laufender Basis vor und zähle die Takte mit. Prüfe, ob die Rückkehr zur Basis rhythmisch wie eine neue Eins wirkt.

## Performance-Praxis · Den Mixer ohne Maus bedienen

Lade zwei Clips und stelle beide Decks zunächst auf Pause. Gehe mit Tab zum Crossfader. Drücke Pos1, dann mehrmals Pfeil rechts. Springe mit Ende nach B. Fokussiere anschließend einen Kanalfader und probiere Pfeil hoch und Pfeil runter.

![Blau gehört zu A, Orange zu B. PFL liegt neben dem jeweiligen Kanalfader.](bilder/performance-03.png)

*Blau gehört zu A, Orange zu B. PFL liegt neben dem jeweiligen Kanalfader.*

**Prüfpunkt.** Am Crossfader wandert der Knopf waagerecht, am Kanalfader senkrecht. Starte zum Hörvergleich nur A bei leisem Pegel und prüfe, welche Stellung sein Signal ausblendet.

---

[Inhaltsverzeichnis](README.md) · [Zurück · Decks, Beatgrid und Synchronisation](02-decks-und-beatgrid.md) · [Weiter · Einsätze üben und Harmonien vergleichen](04-einsaetze-und-harmonie.md)
