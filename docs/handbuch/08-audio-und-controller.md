# Audio, Controller und externes Display

Am Pult begegnen dir zwei unabhängige Verbindungen. MIDI überträgt Bewegungen und Tasten, das Audiogerät transportiert Musik. Eine leuchtende Taste kann daher auch dann korrekt arbeiten, wenn das gewählte Ausgangspaar noch zu keinem Lautsprecher führt. Prüfe beide Wege nacheinander.

## Lautsprecher und Audioausgang einrichten

1. Schließe Lautsprecher oder Verstärker an den Master-Ausgang deines Interfaces an. Beginne mit niedriger Lautstärke. Öffne Einstellungen → Audioausgang… und klicke auf AKTUALISIEREN, damit die App die verfügbaren Geräte anzeigt.
2. Wähle das Gerät, pausiere beide Decks und drücke JETZT ANWENDEN. Unter AKTUELL siehst du, welches Gerät geöffnet ist. FÜR NÄCHSTEN START SPEICHERN merkt das Gerät für den nächsten Start vor.
3. Stelle den Master-Ausgang auf das Kanalpaar, an dem die Lautsprecher hängen. Für ein Interface mit vier Kanälen und getrenntem Vorhören wähle OUT 1/2 für den Master. Das Vorhörsignal liegt auf OUT 3/4. Maßgeblich sind die Kanäle, die dasselbe Gerät der App anbietet.

Die App merkt sich Ausgangspaar und Monitoreinstellungen pro Audiogerät, wenn das Profil gespeichert werden kann. Nur Sitzung kennzeichnet Einstellungen, die nur bis zum Beenden gelten. Ist das Interface während des Betriebs abgezogen worden, verbinde es wieder und wähle AKTUELLES NEU ÖFFNEN.

![Unter CURRENT stehen der tatsächlich geöffnete Ausgang und seine Kanalzahl.](bilder/audio.png)

*Unter CURRENT stehen der tatsächlich geöffnete Ausgang und seine Kanalzahl.*

### Vom stillen Start zum ersten Pegel

Lass die Lautsprecher zunächst leise und prüfe den Gerätenamen. Starte erst dann einen bekannten Titel und öffne seinen Kanalfader. Beobachte den Buspegel, während du am Gerät den Master langsam anhebst. So kannst du die Anzeige und den hörbaren Ausgang einander zuordnen.

## Titel unabhängig vom Master vorhören

1. Starte Titel A auf dem Master. Ziehe den Kanalfader von B herunter und starte dort einen zweiten Titel. Verwende für diesen Test Mono- oder Stereotitel, damit die zusätzlichen Ausgänge für den Kopfhörer frei bleiben.
2. Öffne Einstellungen → Kopfhörer und Vorhören… oder MON in der Mixerleiste und aktiviere CUE B (pre-fader). Drehe HEADPHONE LEVEL vorsichtig auf und schiebe den Mix-Regler in Richtung CUE. Jetzt kannst du B vorhören, während auf der Anlage A läuft.
3. Schiebe den Regler in Richtung MASTER, um den laufenden Mix dazuzuhören. Mit CUE TEILEN hörst du das Vorhörsignal links und den Master rechts, jeweils in Mono. In Mittelstellung hörst du beide Seiten. HEADPHONE LEVEL regelt die Gesamtlautstärke.

Über Quellen-Monitor kannst du die laufende Analyse für Deck A, Deck B oder Master ansehen. Die Decks werden vor dem Kanalfader ausgewertet. Bei Stille zeigt das Fenster unbekannte Werte an.

![Beispiel für ein Vierkanalgerät mit Master auf 1/2 und Kopfhörer auf 3/4. Der Sampler erreicht den Master unabhängig vom Crossfader.](bilder/signalwege.png)

*Beispiel für ein Vierkanalgerät mit Master auf 1/2 und Kopfhörer auf 3/4. Der Sampler erreicht den Master unabhängig vom Crossfader.*

### Zwei unterschiedliche Rhythmen

Spiele A am Master und B bei geschlossenem Kanal im Kopfhörer. Drehe den Kopfhörermix langsam vom Cue zum Master. Mit Split Cue kannst du in Mittelstellung die beiden Monosignale links und rechts auseinanderhalten. Prüfe dabei, dass sich draußen nur A hören lässt.

## Denon DJ MC4000 verbinden

Schließe den Controller per USB an und starte die App im Audiobetrieb. Bewege einen Kanalfader und beobachte den Regler am Bildschirm. Unter Einstellungen → MIDI-Controller… zeigt MC4000 input + LEDs connected an, dass MIDI-Eingang und LED-Rückmeldung verbunden sind. Meldet die App LEDs unavailable, kann der Eingang bereits funktionieren.

Wähle bei Verbindungsproblemen MIDI NEU VERBINDEN. Meldet die App mehrere gleichnamige Ports, prüfe, ob das Betriebssystem den MIDI-Eingang MC4000 eindeutig bereitstellt. Für die Tonwiedergabe wählst du das Audiogerät gesondert im Reiter Audio.

Nach einer erkannten MIDI-Trennung bietet auch die Live-Ansicht die Wiederverbindung an. Bei verfügbarer Eingabe und fehlenden LEDs sucht die Anwendung weiter nach dem Rückkanal.

![Die Statuszeile meldet die Verbindung zum MC4000. Die Audioauswahl erreichst du über einen eigenen Reiter.](bilder/controller.png)

*Die Statuszeile meldet die Verbindung zum MC4000. Die Audioauswahl erreichst du über einen eigenen Reiter.*

### MIDI und Audio getrennt prüfen

Bewege bei pausierten Decks einen Kanalfader am Controller. Kontrolliere am Bildschirm die Bewegung. Prüfe im zweiten Schritt bei leiser Wiedergabe das Audiogerät. Die erste Prüfung erklärt, ob Steuerdaten ankommen, die zweite, wo der Ton ausgegeben wird.

## Den MC4000 im Set bedienen

- **Musikauswahl.** Drehe den Browse-Encoder für die Titelauswahl oder halte SHIFT für Zehnerschritte. Ein Druck auf den Encoder wechselt zwischen Tracks und Crates. ZURÜCK zeigt die Crates. LOAD lädt den Titel auf das gewählte pausierte Deck. Mit LOAD PREP merkst du den Titel vor, mit SHIFT+LOAD PREP öffnest du die Vorbereitungsliste.
- **Instant Doubles.** Drücke LOAD am selben pausierten Zieldeck zweimal innerhalb von 350 Millisekunden. Beim ersten Druck beginnt das normale Laden. Bei erfolgreichem Doppeldruck übernimmt das Ziel Titel, Position, Tempo und Spielzustand des anderen Decks. Damit kannst du auf dem bisherigen Deck Platz für den nächsten Titel schaffen.
- **Transport und Jogwheel.** Im pausierten Deck setzt CUE einen temporären Einstieg und hört ihn beim Halten vor. SHIFT+CUE springt zum Titelanfang, SHIFT+PLAY startet am temporären Cue. Mit VINYL kannst du die berührte Scheibe zum Scratchen drehen. SHIFT und Drehen suchen schneller. Halte SHIFT+VINYL während der Wiedergabe für den Rückwärtseffekt. Beim Loslassen hörst du wieder die inzwischen erreichte normale Spielposition.
- **Tempo.** Nach einer Änderung am Bildschirm bewegst du den Pitch-Fader bis zum aktuellen Wert. Ab dort übernimmt der Hardwarefader. SHIFT+KEYLOCK wechselt den Regelbereich. Mit PITCH BEND + oder − korrigierst du das Tempo, solange du die Taste hältst. SYNC lässt ein Deck dem anderen folgen, SHIFT+SYNC löst die Bindung.
- **Loops.** AUTO schaltet den Auto-Loop. Mit den Tasten zum Halbieren und Verdoppeln änderst du seine Länge. SHIFT+AUTO setzt vier Takte. Für einen manuellen Loop setzt du mit SHIFT und der Halbieren-Taste den Anfang, mit SHIFT und der Verdoppeln-Taste das Ende. Bei aktivem Loop kannst du mit IN oder OUT die Grenze für die Feinkorrektur am Jogwheel wählen.
- **Pads.** In Classic zeigt die Schaltfläche MC: HOT CUES oder MC: SAMPLER den Modus der vier Hardware-Pads für jedes Deck. Drücke sie, um zu wechseln. Im Hot-Cue-Modus setzen oder spielen die Pads die Cues 1 bis 4. Mit SHIFT löschst du den jeweiligen Punkt. Im Sampler-Modus starten die Pads die vier Samples der gemeinsamen Bank. Mit SHIFT stoppst du den betreffenden Clip.
- **Effekte.** Die drei FX-Tasten schalten die Effektplätze des Decks. Solange in FX die Option Legacy knobs: Wet / Feedback / Time aktiv ist, regeln die drei Knöpfe die Delay-Parameter des ersten Platzes. Schalte die Option aus, damit jeder Regler die Intensität seines eigenen Effektplatzes ändert.

![Die Modustaste MC: HOT CUES am Deck bestimmt, was die vier physischen Pads auslösen.](bilder/deck.png)

*Die Modustaste MC: HOT CUES am Deck bestimmt, was die vier physischen Pads auslösen.*

### Ein Pad, zwei Rollen

Setze am Übungstitel den ersten Hot Cue und lade einen kurzen Klang in den Sampler. Spiele dasselbe Hardware-Pad einmal in jedem Modus. Beobachte die Abspielposition des Decks. Beim Sampler-Einsatz spielt der Track weiter, beim Sprung zum Hot Cue verändert sich seine Position.

## Vorbereitete Stems auf Deck A und B steuern

Lade einen Titel mit [geprüftem Paket](06-vorbereitung.md#vorbereitete-stems-auf-dem-intel-mac-nutzen). Die Stem-Leiste zeigt für jedes Deck den Zustand. Deck C und D spielen bei vier Decks reguläres Audio. Zum Üben beginnst du mit einem leisen Kopfhörersignal und heruntergeregelter PA.

| Spur | Deck A | Deck B | Denon im Stem-Modus |
|---|---|---|---|
| Gesang | F5 | Umschalt+F5 | Pad 1 |
| Schlagzeug | F6 | Umschalt+F6 | Pad 2 |
| Bass | F7 | Umschalt+F7 | Pad 3 |
| Übrige | F8 | Umschalt+F8 | Pad 4 |
| Original | F9 | Umschalt+F9 | **Original** am Bildschirm |

Außerhalb des Mixerdialogs schaltest du mit der jeweiligen Taste eine Spur stumm oder wieder zu. Bei aktivem Solo änderst du damit die Solo-Gruppe. Im **Stem-Mixer** wählst du Deck A oder B, regelst die Lautstärke der einzelnen Spuren und kannst **Solo**, **A cappella** oder **Instrumental** wählen. Über **Original** hörst du wieder die normale Aufnahme. Zum Vorhören einer einzelnen Spur aktivierst du **Stems verwenden** und den Kopfhörer der Spur. Kontrolliere den Kopfhörerweg getrennt vom Master.

Beim verbundenen DN-MC4000 lässt du alle Pads los und wählst **MC** in der Stem-Leiste des gewünschten Decks. **MC ✓** zeigt die aktive Belegung an. Drücke die vier Pads ohne SHIFT. Über **MC ✓** kehrst du zur vorherigen Belegung zurück. Eine neue Umschaltgeste am Controller ist noch nicht bestätigt. Prüfe vor dem Auftritt beide Decks, LEDs, SHIFT, Wiederverbindung und die getrennten Ausgänge am realen Gerät. Die physische Abnahme steht aus.

**Automatisch** bevorzugt vorhandene Pakete. **Beim Laden** und **Auf Knopfdruck** benötigen eine gesonderte Freigabe für das konkrete Gerät und Audiosetup. Die Auswahl im Menü und **Gerät testen** allein schalten diese Modi nicht frei. Derzeit liegt keine solche Freigabe vor. Nutze bei ungeklärter Leistung **Nur vorbereitet** oder **Stems aus**.

## USB-Gerät identifizieren und HID-Profil laden

Öffne Einstellungen → MIDI-Controller…. Drücke im USB-GERÄTEFINDER auf AKTUALISIEREN und suche das Gerät anhand der Hersteller- und Produktkennung sowie der Busadresse. GERÄTEZEICHEN KLEINLESEN fragt zusätzliche Angaben ab. Damit kannst du etwa zwei ähnlich benannte Geräte unterscheiden.

Für ein HID-Bediengerät wählst du HID, den passenden Geräteeintrag und LOAD MAPPING. Öffne das zu diesem Gerät gehörende JSON-Profil. Prüfe die Bezeichnung unter PROFILE und drücke AKTIVIEREN. Lasse die Tasten einmal los, bevor du eine zugeordnete Aktion auslöst. Die App akzeptiert ein aktives HID-Gerät und sperrt Systemtastaturen und Mäuse in dieser Auswahl. STOP beendet die Steuerung. USB-LISTE führt zur Geräteliste zurück.

![Im HID-Bereich wählst du Gerät und Mapping. Die Aktivierung erfolgt nach der Profilwahl.](bilder/hid.png)

*Im HID-Bereich wählst du Gerät und Mapping. Die Aktivierung erfolgt nach der Profilwahl.*

### Zwei Geräte auseinanderhalten

Vergleiche bei ähnlich benannten Geräten Herstellerkennung, Produktkennung und Busadresse. Lies nach dem Laden den Profilnamen. Löse die erste zugewiesene Aktion mit pausiertem Übungsdeck aus. Meldet sich ein anderes Element als erwartet, kontrolliere Gerät und Profil erneut.

## Mit Timecode auflegen

Die Schaltfläche DVS AUDIO im USB-GERÄTEFINDER erscheint in Ausgaben mit DVS-Unterstützung. Für die Steuerung per Timecode schließt du den Zuspieler an den Stereo-Eingang 1/2 an und lädst einen Titel auf das Zieldeck.

1. Öffne DVS AUDIO und wähle den Audioeingang und die passende Timecode-Edition. Bei einem schwachen Phonosignal wähle Low-level phono signal. OFFSET ms korrigiert einen bekannten Zeitversatz.
2. Drücke SPUR A ARM oder SPUR B ARM, starte den Zuspieler und beobachte den Status beim jeweiligen Deck. Nach Signalverlust oder manuellem Transporteingriff musst du die Steuerung erneut mit ARM aktivieren. Geänderte Phono-, Editions- und Versatzeinstellungen wirken beim nächsten ARM.
3. STOP A oder B STOPPEN beendet die Timecode-Steuerung für das betreffende Deck. Der xwax-Lizenzknopf zeigt Lizenz und Herkunft der DVS-Komponente.

![Das Timecode-Signal gelangt über einen Stereoeingang zum Decoder. Erst das scharfgeschaltete Deck folgt der Quelle.](bilder/timecode.png)

*Das Timecode-Signal gelangt über einen Stereoeingang zum Decoder. Erst das scharfgeschaltete Deck folgt der Quelle.*

### Nach einem Signalverlust wieder einsteigen

Nutze eine DVS-fähige Ausgabe und arbeite mit einem Übungstitel bei niedriger Lautstärke. Beobachte beim Start den Status des gewählten Decks. Nach einer Unterbrechung prüfst du zuerst das Eingangssignal, dann ARM. So erkennst du, an welchem Schritt die Steuerung wieder einsetzt.

## Zweites Display und zusätzliche MIDI-Pads

Öffne über Ansicht → Externes Display öffnen (Alt+Umschalt+D) ein zweites Fenster. Wähle Deck A, Deck B oder Beide Decks. Bei geöffnetem Fenster blendet Strg+Umschalt+D die Steuerleiste ein oder aus. Du kannst sie auch über denselben Menüpunkt wieder einblenden.

Öffne den Visualizer-Preset-Manager mit Alt+Umschalt+V. Wähle bei Bedarf Display öffnen, dann Visualizer (projectM). Wähle ein Preset und drücke Live übernehmen. Für einen Fernseher im selben privaten Netz wählst du unter Windows Anzeige → Windows · Gerätename · DLNA → Live senden. Trennen beendet die Übertragung. Der Fernseher erhält nur das Bild. Der Ton bleibt am Audioausgang des Rechners.

Ziehe das lokale Fenster auf deinen zweiten Bildschirm. Mit Track, Loop, Cues, Levels, EQ oder Crossfader stellst du die Anzeige für deinen Platz am Pult zusammen. Bei 128 x 32 schaltet Transport page (32px) auf die Transportseite um. 128 x 64 bietet mehr Platz. SCHLIESSEN schließt die Anzeige, die Decks spielen weiter.

Für einen zusätzlichen MIDI-Padcontroller drückst du im Displayfenster AKTUALISIEREN und wählst den Eingangsport, Channel, Erster Ton und die Anschlagkurve. PADS ÖFFNEN verbindet 16 aufeinanderfolgende Noten mit den Hot Cues. Beginnt die Zählung bei 36, lösen die Noten 36 bis 43 die acht Cues auf A aus und 44 bis 51 die auf B. Prüfe die Anschlagstärke in der Statusanzeige. Nach Änderungen öffnest du den Eingang erneut mit PADS ÖFFNEN. PADS STOPPEN gibt den Port frei.

![Das externe Fenster kann auch ohne geladenen Track geöffnet werden. Unten stehen Eingangsport, MIDI-Kanal und erste Note.](bilder/remote.png)

*Das externe Fenster kann auch ohne geladenen Track geöffnet werden. Unten stehen Eingangsport, MIDI-Kanal und erste Note.*

### Die Grenze zwischen A und B finden

Wähle für einen zusätzlichen Padcontroller Kanal 1 und Startnote 36. Löse die Noten 43 und 44 aus. Die erste gehört zum achten Cue auf A, die zweite zum ersten Cue auf B. Prüfe die Eingangsreaktion im Fenster, bevor du mit hinterlegten Cues in eine laufende Wiedergabe springst.

## Performance-Praxis · Den Kopfhörerweg vor dem Set prüfen

Öffne MON unter den Decks. Prüfe, ob CUE B (pre-fader) wählbar ist. Mit eingerichtetem separatem Ausgangspaar kannst du B bei geschlossenem Kanalfader im Kopfhörer prüfen. Stelle den Kopfhörerpegel vor dem Start niedrig ein.

![Im Monitorfenster sind der Kopfhörerpegel und der Cue/Master-Mix getrennt einstellbar. Die Aufnahme zeigt deaktivierte Cue-Felder.](bilder/performance-08.png)

*Im Monitorfenster sind der Kopfhörerpegel und der Cue/Master-Mix getrennt einstellbar. Die Aufnahme zeigt deaktivierte Cue-Felder.*

**Prüfpunkt.** Bei getrenntem Routing kannst du B vorhören, während A am Master bleibt. Sind die Cue-Felder wie im Bild grau, prüfe zuerst Audiogerät und Kanalzuordnung in den Audioeinstellungen.

---

[Inhaltsverzeichnis](README.md) · [Zurück · MIDI-Szenen und Begleitung](07a-midi-szenen.md) · [Weiter · KI-Anbieter und Vorschläge](09-ki-anbieter.md)
