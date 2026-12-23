# Einstellungen, Hilfe und Fehlerdiagnose

Wenn beim Soundcheck etwas fehlt, ist die nächste Beobachtung wertvoller als das gleichzeitige Verstellen mehrerer Regler. Prüfe nacheinander die Auswahl, die laufende Audioquelle, den Bus und das Gerät. Beim Katalog folgst du demselben Prinzip vom Eintrag zur Datei.

## Decks und Bibliothek anpassen

Öffne Einstellungen → Alle Einstellungen…. Über die Reiter Decks, Audio, Mixer, Bibliothek & Ansicht, Controller und KI erreichst du die einzelnen Bereiche. Mit Esc oder Zurück zu den Decks gelangst du zur Arbeitsfläche.

- **Decks.** Bei verbundenem MC4000 kannst du unter Ansicht zwischen Training und Virtuelle Decks wechseln. Für das Quantisierungsraster lädst du zuerst einen Titel und aktivierst QUANTIZE rechts in der Kopfzeile. Wähle die Rasterweite für A oder B. Bei aktivem Beatgrid lässt Cues einrasten neu gesetzte Cues auf dem Raster landen. Cue am Raster starten steuert den Zeitpunkt des Cue-Sprungs. Loops einrasten richtet Auto-Loops am Raster aus.
- **Bibliothek & Ansicht.** Dr. DJ Pro startet standardmäßig in Fluid. Mit Layout wechselst du sofort die Ansicht. Mit Startansicht wählst du Klassisch, Modern, Performance oder Fluid für den nächsten Start. Ein Wechsel über das Menü Ansicht lässt diese Wahl unverändert. Über die Kontrollkästchen blendest du die gewünschten Tabellenspalten ein. Show key and energy on covers zeigt Tonart und Energie direkt auf den Covern an, wenn die Daten vorliegen. REMOTE öffnet das separate Anzeigefenster.

![Die gemeinsamen Einstellungen trennen Decks, Audio, Mixer, Bibliothek, Controller und KI.](bilder/decks-einrichten.png)

*Die gemeinsamen Einstellungen trennen Decks, Audio, Mixer, Bibliothek, Controller und KI.*

### Zwei Decks unterschiedlich vorbereiten

Wähle für A und B unterschiedliche Rasterweiten und kontrolliere sie nach dem Wechsel zurück zu den Decks. Für einen fein gesetzten Vocal-Cue benötigst du oft eine andere Auflösung als für einen viertaktigen Loop.

## Handbuch, Tastenkürzel und Versionsnummer

Mit F1 oder Hilfe → Handbuch öffnen liest du das mitgelieferte Handbuch offline. Hilfe → Tastenkürzel anzeigen öffnet die Liste der Menübefehle nach Menü gruppiert. Unter Windows und Linux erreichst du die Liste mit Strg+F1, auf dem Mac mit Befehl+F1. Die Kürzel stehen auch direkt neben den Menüeinträgen.

Unter Windows importierst du mit Strg+O Musikdateien. Um einen Titel aus der Bibliothek zu laden, markiere ihn und drücke Umschalt+← für Deck A oder Umschalt+→ für Deck B. Das Zieldeck muss pausiert sein. Hilfe → Über DrDJ Pro zeigt dir die installierte Version, etwa für eine Fehlermeldung.

![Das Hilfemenü zeigt F1 für das Handbuch, Strg+F1 für die Tastenkürzel und Umschalt+F1 für die Versionsangabe.](bilder/hilfe.png)

*Das Hilfemenü zeigt F1 für das Handbuch, Strg+F1 für die Tastenkürzel und Umschalt+F1 für die Versionsangabe.*

### Ein Kürzel nachschlagen

Suche in der Kürzelübersicht das Laden nach Deck B. Markiere eine Übungsaufnahme in der Bibliothek, pausiere B und führe den Befehl aus. Lies den neuen Titel am Zieldeck. Notiere für eine spätere Fehlermeldung die Versionsangabe aus dem Menü Hilfe.

## Webbrowser unter Windows

Über Ansicht → Webbrowser öffnen kannst du während der Vorbereitung auf Webseiten recherchieren. Dazu benötigt Windows WebView2 ab Version 102. Gib eine HTTPS-Adresse ein und bestätige mit GO oder der Eingabetaste. ZURÜCK und NÄCHSTE führen durch den Verlauf, NEU LADEN aktualisiert die Seite, STARTSEITE öffnet wieder die Beatport-Startseite und SCHLIESSEN schließt das Fenster.

Webseitenton wird außerhalb des DJ-Mixers wiedergegeben. Ein Login auf einer Musikseite lädt keine Tracks in die Decks. Verwende für Deck A und B lokale Audiodateien.

Der eingebettete Webbrowser steht unter Windows zur Verfügung. Die Offline-Hilfe öffnet sich auf macOS und Linux als native Leseansicht mit Kapitelauswahl.

![Im Menü Ansicht findest du Webbrowser öffnen.](bilder/ansicht.png)

*Im Menü Ansicht findest du Webbrowser öffnen.*

### Vom Fund zum spielbaren Track

Höre eine Webseite und beobachte den Master-Bus bei pausierten Decks. Für den Auftritt brauchst du eine unterstützte lokale Aufnahme, die sich importieren und vorhören lässt. Prüfe vor dem Set ihren tatsächlichen Bibliothekseintrag.

## Wenn ein Deck läuft, aber nichts zu hören ist

1. Prüfe, ob die Zeitanzeige läuft. Hebe den Kanalfader des Decks an und stelle den Crossfader für die Prüfung in die Mitte. Prüfe am Gerät die Lautstärke.
2. Öffne Einstellungen → Audioausgang…. AKTUELL zeigt das aktive Interface. Fehlt das gewünschte Gerät, schließe es an und drücke AKTUALISIEREN.
3. Pausiere beide Decks, wähle das Gerät und klicke JETZT ANWENDEN. Prüfe, ob der Master-Ausgang zu den angeschlossenen Lautsprechern passt. FÜR NÄCHSTEN START SPEICHERN speichert die Wahl für den nächsten Start.

![Deckpegel und BUS PEAK helfen, die Stelle einzugrenzen, an der der Signalweg abreißt.](bilder/signal.png)

*Deckpegel und BUS PEAK helfen, die Stelle einzugrenzen, an der der Signalweg abreißt.*

### Ein stummes Deck systematisch verfolgen

Lass nur A spielen. Zählt seine Zeit hoch, beobachte PRE, öffne den Kanalfader und stelle den Crossfader auf A. Ist anschließend BUS PEAK aktiv, folge dem Signal vom gewählten Ausgangspaar über das Kabel zum Lautsprecher. Ändere einen Punkt und prüfe erneut.

## Fehlende Dateien und Speicherfehler

Steht bei einem Titel MISSING, schließe zuerst das Laufwerk mit der Musik an. Hast du die Datei verschoben, wirf sie gegebenenfalls mit AUSWERFEN aus einem Deck aus. Markiere den fehlenden Eintrag, wähle Bibliothek → Fehlende Datei suchen… und öffne dieselbe Musikdatei am neuen Ort. Dadurch bleiben Crates, Hot Cues und gespeicherte Loops dem Titel zugeordnet.

Meldet die Bibliothek einen Speicherfehler, prüfe den freien Speicherplatz und die Schreibrechte im Bibliotheksordner. Klicke auf Speicherung erneut versuchen, sobald der Ordner wieder beschreibbar ist, und lies die Statusmeldung. Bei session only können die Änderungen beim Beenden verloren gehen. Meldet der Start SQLite library recovered from backup, hat die App eine verfügbare Sicherung geladen. Prüfe die zuletzt bearbeiteten Crates und Cues.

![Dateipfad und Katalogeintrag haben unterschiedliche Aufgaben. Der Eintrag bewahrt deine Arbeit am Track.](bilder/dateiwege.png)

*Dateipfad und Katalogeintrag haben unterschiedliche Aufgaben. Der Eintrag bewahrt deine Arbeit am Track.*

### Missing oder session only?

Bei Missing suche zuerst die Audiodatei. Bei session only prüfe den Speicherstatus der Bibliothek. Ein Track kann abspielbar sein, obwohl neue Cues nach dem Beenden verloren gehen würden. Beobachte die Speicherbestätigung, bevor du die Sitzung beendest.

## Vor einem Update die Bibliothek sichern

1. Beende die App regulär und kopiere den gesamten Bibliotheksordner an einen anderen Speicherort, einschließlich der Datenbank library.sqlite3 und ihrer Begleitdateien. Sichere die Musikordner separat. Die Bibliothek verweist auf die Originaldateien.
2. Unter Windows findest du den Standardordner im Explorer über %LOCALAPPDATA%\DrDJPro. Auf dem Mac lautet er ~/Library/Application Support/DrDJPro, unter Linux normalerweise ~/.local/share/DrDJPro. Hast du einen eigenen Speicherort konfiguriert, sichere diesen.
3. Wähle in den Veröffentlichungen des Projekts das Paket für dein System. Öffne unter Windows die MSI-Datei, ersetze auf dem Mac die App in Programme oder installiere unter Ubuntu das neue DEB-Paket. Starte die App und lade einen bekannten Titel. An seinen Cues und seinem Crate-Eintrag kannst du prüfen, ob deine Vorbereitung erhalten blieb.

![Die Datenbank verweist auf Aufnahmen auf dem Musiklaufwerk. Beides gehört zur Sicherung für einen Rechnerwechsel.](bilder/dateiwege.png)

*Die Datenbank verweist auf Aufnahmen auf dem Musiklaufwerk. Beides gehört zur Sicherung für einen Rechnerwechsel.*

### Eine Sicherung an einem Titel prüfen

Wähle vor dem Update einen Titel mit benannter Crate und markantem Hot Cue. Notiere beides. Lade denselben Eintrag nach dem Update und rufe den Cue ab. Damit prüfst du den Zugriff auf die Musik und die gespeicherte Vorbereitung gemeinsam.

## Absturzberichte prüfen und teilen

Öffne Hilfe → Fehlerberichte… und wähle den Bericht mit der passenden Uhrzeit. Die Detailansicht zeigt unter anderem die App-Version und den bereinigten Aufrufstapel. Mit AKTUALISIEREN aktualisierst du die Liste. SCHLIESSEN lässt eine ausstehende Entscheidung offen.

- LOKAL BEHALTEN behält den Bericht auf deinem Rechner und stoppt weitere Sendeversuche. LOKAL LÖSCHEN löscht den ausgewählten Bericht und das zugehörige Speicherabbild auf diesem Rechner.
- Für die Freigabe trägst du die Adresse eines kompatiblen Empfängers unter HTTPS destination ein und klickst EINSTELLUNGEN SPEICHERN. TEXT SENDEN sendet den bereinigten Text des ausgewählten Berichts. Speicherabbilder bleiben lokal. Server confirmed bestätigt den Empfang.
- Nach einer Verbindungsunterbrechung versucht PROZESSWARTESCHLANGE, bereits freigegebene Berichte erneut zuzustellen. Mit Automatically send pending and future text crash reports und EINSTELLUNGEN SPEICHERN erlaubst du auch das automatische Teilen ausstehender und künftiger Textberichte. Bereits eingereihte Berichte behalten ihre Freigabe, wenn du diese Option ausschaltest.

Wenn du einen Fehler selbst meldest, nenne die Version aus Hilfe → Über DrDJ Pro, Betriebssystem, Audio- oder Controller-Modell und die Schritte bis zum Fehler. Beschreibe, was du hören oder sehen wolltest und was tatsächlich passiert ist.

Automatisches Teilen ist anfangs ausgeschaltet. Ist ein Bericht bereits unterwegs, lässt sich eine laufende Übertragung nicht zurückrufen. Für eine eigene Meldung findest du die [öffentliche Fehlerliste des Projekts](https://github.com/yovannyr/DrDJPro/issues). Entferne persönliche Pfade aus einer Aufnahme, bevor du sie dort veröffentlichst.

![Im Berichtsfenster sind Entscheidung für einen einzelnen Bericht, Empfänger und automatische Freigabe getrennt.](bilder/berichte.png)

*Im Berichtsfenster sind Entscheidung für einen einzelnen Bericht, Empfänger und automatische Freigabe getrennt.*

### Eine Meldung zeitlich zuordnen

Vergleiche die Uhrzeit des Problems mit dem ausgewählten Bericht. Lies vor einer Freigabe den bereinigten Text und das Ziel. Wenn du einen Fehler selbst beschreibst, helfen die kürzeste Folge von Bedienschritten und die genaue Meldung meist mehr als ein unbeschnittener Desktop-Screenshot.

## Audioprobe und Start per Kommandozeile

Für eine schnelle Hörprobe kannst du eine Datei direkt über den Standard-Audioausgang abspielen. Öffne unter Windows PowerShell im Installationsordner, ersetze den Beispielpfad durch deine Datei und führe den folgenden Befehl aus.

```powershell
& ".\Dr. DJ Pro.exe" --play "D:\Musik\Titel A.wav"
```

- Mit --analyze und einem Dateipfad prüfst du ohne Wiedergabe, ob der Titel lesbar ist. Die Ausgabe nennt Abtastrate, Kanäle, Dauer sowie Spitzen- und Effektivpegel. Hänge in PowerShell bei Bedarf | Out-Host an, um die Messwerte im Terminal zu sehen.
- Mit --mix und zwei Dateipfaden spielst du beide Titel gleichzeitig über den Standard-Audioausgang ab. Setze jeden Pfad mit Leerzeichen in eigene Anführungszeichen.
- Mit --gui öffnest du die Bedienoberfläche. Gibst du danach genau zwei Dateipfade an, lädt die App den ersten Titel auf A und den zweiten auf B. Mit --demo kannst du die simulierte Oberfläche ohne echte Audioausgabe ausprobieren.

**Messbeispiel.** Für die Übungsdatei *Studio A – Puls* lieferte der Decoder 44.100 Hz, einen Kanal, 705.600 Frames und 16,000 Sekunden Dauer. Der Spitzenwert betrug 0,3545, der Effektivwert 0,0516. Teile die Framezahl durch die Abtastrate, um die Dauer selbst nachzurechnen.

![Die Geräteanzeige im Programm hilft beim Vergleich mit einer Hörprobe über den Standardausgang.](bilder/audio.png)

*Die Geräteanzeige im Programm hilft beim Vergleich mit einer Hörprobe über den Standardausgang.*

### Dateifehler oder Routing?

Prüfe bei einer verdächtigen Übungsdatei zuerst mit --analyze, ob der Decoder Dauer und Pegel liefert. Spiele dann dieselbe Datei allein über --play. Vergleiche mit der Ausgabe am Deck und beachte, dass der im Programm gewählte Ausgang vom Systemstandard abweichen kann.

## Performance-Praxis · Eine fehlende Spalte zurückholen

Öffne Einstellungen → Bibliothek & Ansicht. Prüfe, ob im Feld Layout Performance steht. Blende für diese Übung bei Key das Häkchen aus, gehe zurück zur Library und kontrolliere die Kopfzeile. Aktiviere die Spalte anschließend wieder.

![Im gekürzten Einstellungsbereich sind Layout, Cover-Option und die ersten Spalten der Titeltabelle sichtbar.](bilder/performance-10.png)

*Im gekürzten Einstellungsbereich sind Layout, Cover-Option und die ersten Spalten der Titeltabelle sichtbar.*

**Prüfpunkt.** Die Tonartspalte verschwindet und kehrt zurück. Die Layoutauswahl bleibt auf Performance und dein geladenes Deck behält seinen Titel.

---

[Inhaltsverzeichnis](README.md) · [Zurück · KI-Anbieter und Vorschläge](09-ki-anbieter.md) · [Weiter · Dr. DJ Pro vorstellen](11-projektvorstellung.md)
