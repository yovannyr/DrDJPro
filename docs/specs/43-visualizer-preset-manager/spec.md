# Spec 43 – Visualizer-Preset-Manager

**Status** Implementiert · Native Abnahme offen · Erweiterung von [Spec 42](../42-external-display-projectm/spec.md)

Als DJ möchte ich meine MilkDrop-Sammlung vorbereiten, ein Preset unbemerkt
ausprobieren und es zum passenden Beat auf den Beamer bringen. Während des
Sets soll eine automatische Auswahl aus meinen Favoriten weiterlaufen können.

## Vom ersten Ordner zur laufenden Show

1. Im Hauptfenster **Ansicht → Visualizer-Preset-Manager** (Alt+Umschalt+V) öffnen. Alternativ
   führt die Leiste **Externe Anzeige** über **Presets verwalten…** dorthin.
   Der Manager lässt sich auch bei geschlossenem externem Fenster benutzen.
2. **Ordner hinzufügen…** wählen, etwa den entpackten Ordner „Cream of the
   Crop“. Der Katalog zeigt Fortschritt, Anzahl nutzbarer Kandidaten und
   Fehler. Nach „Tunnel“ suchen und passende Einträge mit ★ markieren.
3. **Favoriten** als Quelle wählen. Ein Klick auf eine Zeile wählt ein Preset
   aus. **Vorschau** spielt es nur im Hauptfenster. **Live** und **Vorschau**
   zeigen getrennt den jeweiligen Namen und das Bild.
4. Über **Externes Display öffnen** (Alt+Umschalt+D) und **Visualizer
   (projectM)** die Publikumsausgabe aktivieren. Wie in Spec 42 startet eine
   neue Displaysitzung in Deck A. Vor einer Projektion das Publikumssignal
   deshalb erst nach der Moduswahl freigeben. **Live übernehmen** übernimmt
   die Auswahl. **Vorheriger**, **Weiter** und **Standard-Preset** bleiben
   direkt in der Leiste erreichbar (Strg+Umschalt+D).
5. Zum Beispiel **30 s**, **Shuffle**, **Auf nächsten Beat** und **Weich**
   wählen, dann **Automatik starten**. Das Hauptfenster zeigt die aktive
   Quelle, das nächste Preset, die Restzeit oder den wartenden Beat und den
   aktuellen Übergang. **Automatik stoppen** lässt das Live-Bild stehen.

Beim ersten Aktivieren des Visualizers in einer neuen Displaysitzung startet
**DrDJ – Orbit**, auch bei gespeicherter Quelle. Die Quelle bestimmt erst
die Navigation und die Automatik. Bei der Rückkehr aus einer Deckansicht
innerhalb derselben Sitzung wird das zuletzt erfolgreich live gezeigte
Preset erneut geladen. Ist es nicht mehr verfügbar, bleibt die Anzeige
schwarz mit **Erneut versuchen** und **Standard-Preset** im Hauptfenster.
Eine private Auswahl wird in keinem dieser Fälle automatisch übernommen.

Alle Bedienelemente sind mit Tastatur erreichbar, haben zugängliche Namen
und deutsche, englische und spanische Texte. Auswahl, Favorit, Vorschau,
Live-Status und Fehler müssen auch ohne Farberkennung unterscheidbar sein.
Die Bedienung bleibt in Classic, Modern, Performance und Fluid bei zwei und
vier Slots verfügbar. Die externe Fläche zeigt ausschließlich die freigegebene
Animation. Ordnerpfade, Vorschau, Meldungen, Deckdaten und Cursor im
Vollbild bleiben dort verborgen.

## 1 · Rekursive Suche und 2 · dauerhaft gespeicherte Ordner

- Mehrere lokale Wurzelordner hinzufügen, umbenennen (nur Anzeigename),
  neu einlesen, neu zuordnen und aus dem Katalog entfernen. Alle Unterordner
  automatisch durchsuchen. Reguläre Dateien mit Endung `.milk` unabhängig
  von Großschreibung berücksichtigen. Keine Symlinks, Junctions oder
  Verzeichnisverweise verfolgen. Überlappende Wurzeln und identische
  Dateipfade nur einmal anzeigen. Gleiche Dateinamen in verschiedenen
  Unterordnern bleiben über ihren relativen Pfad unterscheidbar.
- Stabile eigene Ordner-ID und relativer Pfad identifizieren einen Eintrag.
  Für überlappende Wurzeln hat die zuerst hinzugefügte Vorrang. Beim Entfernen
  dieser Wurzel erhalten weiterhin erreichbare Dateien ihre Favoriten und
  Referenzen über die verbleibende Wurzel. Die Dateisystemregeln des
  jeweiligen Datenträgers beachten. Eine explizite Neuzuordnung erhält die
  Ordner-ID. Nie allein anhand des Dateinamens neu verbinden.
- Hintergrundscan mit Abbruch, Fortschritt, Fehlerliste und versionsgebundenen
  Ergebnissen. Ein neuer Scan ersetzt ältere Aufträge. Den letzten vollständigen
  Katalog bis zum erfolgreichen Austausch weiterverwenden. Bei unzugänglichen
  Teilbäumen den Pfad melden, erreichbare Teile übernehmen und fehlende
  Referenzen als offline behalten. Keine vollständige Suche pro Wechsel.
  Große Listen virtualisieren. Nach Name und relativem Pfad filtern.
- Ordner, Reihenfolge, Favoriten, gewählte Quelle, Intervall, Shuffle,
  Beat- und Übergangseinstellungen versioniert im Benutzerprofil speichern.
  Atomar aktualisieren, Schreibfehler melden und die letzte gültige Fassung
  erhalten. Nach Neustart den Katalog im Hintergrund abgleichen. Fehlende
  Laufwerke sind **Offline** und lassen sich erneut prüfen. Beschädigte Daten
  sichern und mit sicheren Vorgaben starten. Keine Quelldatei ändern oder
  löschen. Die einmalige Ordnerwahl aus Spec 42 hat keinen Altbestand.
- **Preset-Ordner…** öffnet künftig dieselbe Ordnerverwaltung und aktiviert
  nach erfolgreicher Auswahl die Quelle. Schließen des Displays behält die
  Bibliothek. Automatik, Vorschau, öffentliche Ausgabe und MC4000-Belegung
  starten nach einem Programmneustart immer inaktiv.
- Presets erst beim Vorbereiten prüfen. Die Grenze von 1 MiB und die
  Formatprüfung aus Spec 42 gelten weiter. Als Texturpfad den tatsächlichen
  Elternordner des Presets übergeben. Ablehnung, fehlende Datei und
  Rendererfehler getrennt melden. Nur vertrauenswürdige lokale Inhalte
  verwenden. Keine Downloads, ZIP-Extraktion oder automatische Ausführung
  aller gefundenen Presets beim Scan.

## 3 · Intervall, 4 · Shuffle und 5 · Favoriten

| Einstellung | Verhalten |
| --- | --- |
| Quelle | Alle verfügbaren Presets, ein Ordner einschließlich Unterordnern oder alle Favoriten. Die Suchzeile filtert nur die Ansicht. |
| Intervall | 15, 30 oder 60 Sekunden. Vorgabe 30 Sekunden, Automatik aus. |
| Reihenfolge | Standardmäßig stabil nach Ordnerreihenfolge und relativem Pfad. Vorwärts und rückwärts zyklisch. |
| Shuffle | Ausstehende IDs einmal mischen und ohne Wiederholung abarbeiten. Bei mindestens zwei Kandidaten keine direkte Wiederholung am Rundenwechsel. **Vorheriger** geht durch die tatsächlich gespielte Historie. **Weiter** kehrt zuerst durch diese Historie zurück. |
| Favoriten | ★ an der Auswahl oder am Live-Preset schaltet die Markierung um. Offline-Favoriten bleiben sichtbar und werden beim Abspielen übersprungen. Orbit ist als eingebautes Preset unabhängig von der Quelle erreichbar. |

Die aktive Quelle wird für den nächsten Wechsel ausgewertet. Änderungen
der Suche, Entfavorisieren, Neuordnung und erneute Scans unterbrechen kein
laufendes Bild. Entfernte IDs aus der Warteschlange nehmen, neue IDs einmal
in die verbleibende Runde aufnehmen. Bei Quellenwechsel die Runde neu bilden.
Ein erfolgreich manuell gespieltes Preset zählt in der laufenden Runde als
gespielt. Ein leerer Pool stoppt die Automatik mit Hinweis. Bei einem
einzigen nutzbaren Eintrag diesen höchstens einmal übernehmen, dann halten.
Kein automatischer Wechsel zu Orbit oder einer anderen Quelle.

Die Zeit läuft ab Abschluss der Überblendung bzw. ab dem ersten live
gezeigten Bild. Beim Start mit laufendem Bild oder Intervallwechsel beginnt
eine volle Frist. Eine monotone Uhr verwenden. Pro Fälligkeit höchstens
einen Wechsel auslösen. Nach Standby keine verpassten Wechsel nachholen.
Ein manueller Auftrag hat Vorrang, verwirft wartende Automatikaufträge und
startet nach erfolgreicher Ausgabe die Frist neu. **Stopp** verwirft
vorbereitete automatische Wechsel, eine sichtbare Blende darf fertiglaufen.
Beim Verlassen des Visualizers oder Schließen der Sitzung Automatik beenden,
ausstehende Live-Aufträge verwerfen und Ressourcen freigeben. Das Schließen
nur des Managers beendet die private Vorschau und Controllerbelegung, eine
gestartete Show läuft weiter.

## 6 · Weiche Übergänge und 7 · Wechsel im Takt

**Schnitt** bleibt die Vorgabe. Bei **Weich** mischt der Renderer das alte
und das neue bewegte Bild über 0,5, 1 oder 2 Sekunden (Vorgabe 1 s).
Den Fortschritt aus der verstrichenen Zeit bestimmen. Das erste Bild zeigt
die Quelle, das letzte ausschließlich das Ziel. Das Ziel vor dem Wechsel
laden und einen gültigen Frame abwarten. Reicht die Leistung für das
Überblenden zweier vorbereiteter Bilder nicht, folgt ein Schnitt mit Hinweis.
Für Systeme mit nur einer sicheren Renderinstanz gilt die Ausnahme unten.
Kein schwarzes Zwischenbild bei erfolgreichem Wechsel. Keine dritte laufende
Blende starten. Während einer Blende bleibt nur der letzte weitere manuelle
Wunsch vorgemerkt.

**Auf nächsten Beat** ist optional und standardmäßig aus. Das gewählte
Sekundenintervall bestimmt die früheste Fälligkeit. Der erste verlässlich
vorhergesagte Beat ab Fälligkeit bestimmt den Start des Schnitts oder der
Blende. Beispiel bei 120 BPM und Beats auf vollen und halben Sekunden:
Wird ein Wechsel bei 30,2 s fällig, beginnt er bei 30,5 s. Das nächste
Intervall beginnt nach Abschluss. **Live übernehmen**, **Weiter** und
**Vorheriger** beachten dieselbe Quantisierung. **Sofort** übergeht sie
für den aktuellen manuellen Auftrag.

- **Beatquelle** bietet Automatisch, Deck A und Deck B. Automatisch hat
  ein laufendes, im Master hörbares Sync-Leitdeck mit gültigem Grid Vorrang.
  Andernfalls das im Master stärkere laufende Deck mit gültigem Grid wählen.
  Bei Gleichstand die bisherige Quelle halten, initial A. Reines Cue zählt
  nicht. Die Quelle im Hauptfenster anzeigen. Die Auswahl verändert kein
  Tempo, Beatgrid, Sync-Routing oder Transportverhalten.
- Zeitstempel, aktuelle Abspielposition, effektives Tempo, Grid-Anker und
  bekannte Ausgabelatenz aus der Wiedergabe verwenden. Ein BPM-Wert allein
  liefert keine Phase. Beatzeit und Render-Vorlauf auf eine monotone Uhr
  beziehen. Bei Seek, Loop-Sprung, Tempowechsel oder Quellenverlust alte
  Vorhersage verwerfen und neu planen. Bei unzuverlässiger Phase, Pause
  oder Stille nach Zeit wechseln und **Kein Beat – Zeitmodus** anzeigen.
- Ist das Ziel verspätet bereit, höchstens bis zum nächsten gültigen Beat
  warten. Die zusätzliche Wartezeit für Quantisierung endet spätestens
  zwei Sekunden nach Fälligkeit. Danach das erste gültige Zielbild sofort
  übernehmen. Keine Folgewechsel auf einem einzelnen Beat.

## 8 · Private Vorschau

**Vorschau starten** rendert die Auswahl im Hauptfenster auch ohne
geöffnetes externes Display. Sie reagiert auf denselben Stereo-Master wie
die Live-Ausgabe. Bei Stille folgen die Visuals dem Verhalten von Spec 42.
**Vorschau stoppen** gibt die Vorschauressourcen frei. Beim Wechsel der
Auswahl wird nur eine bereits aktive Vorschau aktualisiert. Veraltete
Antworten anhand von Sitzungs-, Ziel- und Anforderungs-ID verwerfen.

Vorschau und Live-Ausgabe haben getrennten Renderzustand. Die Vorschau
verändert weder die Live-Animation noch Timer, Favoriten, Verlauf oder
Shuffle-Runde. **Live übernehmen** lädt das gewählte Preset für die
Publikumsausgabe neu. Ohne aktive Visualizer-Ausgabe ist die Übernahme
deaktiviert. Die Automatik darf dieselbe Preset-ID unabhängig auswählen,
auch wenn sie bereits vorgemerkt oder der einzige Kandidat ist. Dabei
verwendet sie ausschließlich ihren eigenen Renderzustand. Die Vorschau
sperrt keine IDs. Für einen vertraulichen Test ein Preset außerhalb der
aktiven Show-Quelle wählen. Die Vorschau zeigt **Auch in der Show-Quelle**,
wenn sich beide Auswahlen überschneiden.

Die Vorschau zunächst auf 480 × 270 und höchstens 15 Bilder/s begrenzen.
Bei Last zuerst die Vorschau drosseln oder mit Hinweis pausieren, dann
auf einen vorbereiteten Schnitt zurückfallen. Die Live-Auflösung bleibt
erhalten. Ohne projectM sind Bibliothek und Favoriten verfügbar, Rendering
und Show-Steuerung sind mit erklärtem Grund deaktiviert.

## 9 · Denon DJ MC4000

Eine explizite Schaltfläche **MC4000 für Visualizer** aktiviert bei
verbundenem Gerät und geöffnetem Manager die klar gekennzeichnete
Belegung. Sie bleibt bis zum Ausschalten, Schließen des Managers, Verlust
des Anwendungsfokus oder Trennen des Geräts aktiv. Ein Wiederanschluss
aktiviert sie nicht automatisch. Während eines offenen Editors, einer
Bibliothekssuche oder einer gehaltenen Browseraktion den Wechsel der Belegung
ablehnen und den Grund anzeigen. Die Belegung ist ein Vorschlag für die
Hardwareabnahme. Die physischen Beschriftungen am Gerät verifizieren.

| Bestehender Befehl aus [mc4000.rs](../../../src/mc4000.rs) | Aktion im Visualizer-Modus |
| --- | --- |
| `Command::Browse(delta)` | Auswahl im gefilterten Katalog bewegen. Die vorhandene Schrittweite einschließlich beschleunigtem Blättern respektieren. |
| `Command::BrowserAction(31)` | Private Vorschau starten oder stoppen. |
| `Command::BrowserAction(7)` | Auswahl live übernehmen. |
| `Command::BrowserAction(16)` / `(17)` | Vorheriges / nächstes Live-Preset. |
| `Command::BrowserAction(27)` | Automatik starten oder stoppen. |

Nur Eingaben vom verbundenen physischen MC4000 im aktiven Modus genau einmal
vor der Bibliotheksnavigation abfangen. Die Geräteherkunft bis zur Verteilung
erhalten. Gleichnamige Befehle aus dem
[allgemeinen MIDI-Mapping](../../../src/controller/midi_mapping/dispatch.rs)
behalten ihr Ziel. Für die genannten Browsernoten den Tastenzustand bereits
vor dem bisherigen Filter für Tastendrücke erfassen. Note-Off und Note-On mit
Velocity null beenden den gehaltenen Zustand. Bei deaktivierter Aktion nur
einen Hinweis zeigen. Keine
Doppelauslösung, auch bei schnellen Tastendrücken oder beim Umschalten
mit gehaltener Taste. Ausstehende Encoderbewegungen vor dem Wechsel
abschließen oder verwerfen. Release-Ereignisse an den ursprünglichen
Empfänger führen. Load, Cue, Play, Jog, Sync, Pads, Fader, Kopfhörer und
Mixer behalten ihre Funktion. Die bisherigen Zuordnungen außerhalb des
Modus und die Freigabe bei Disconnect bleiben erhalten. Alle Aktionen sind
auch ohne Controller erreichbar.

## 10 · Zielbildschirm

Unter **Anzeige** die vom Betriebssystem bereitgestellten Monitore, Fernseher
und Projektoren mit Auflösung und Position auflisten. Erst **Live senden**
öffnet ein eigenes Vollbildfenster für die Animation. Das lokale Fenster
bleibt zur Kontrolle geöffnet. Escape im Projektionsfenster beendet die Projektion. Bei Verlust des Ziels die Ausgabe
beenden. Deckdaten dürfen beim Moduswechsel nicht auf dem Ziel erscheinen.
Gekoppelte drahtlose Bildschirme werden wie lokale Monitore behandelt.

### Direkte Netzwerkziele

Beim Öffnen von **Anzeige** und über **Displays suchen** asynchron im privaten IPv4-Netz suchen. DLNA-Renderer über SSDP und GetProtocolInfo auf MPEG-TS-Videofähigkeit prüfen. Über mDNS zusätzlich Google Cast mit Videofunktion und AirPlay mit angekündigter Videowiedergabe anbieten. Geräteauswahl vor dem Senden erneut validieren. Die Suche darf keine Wiedergabe starten.

**Live senden** startet FFmpeg mit libx264 im Hintergrund. Nur fertig gerenderte Live-Bilder in 1280 × 720 bei 25 Bildern/s ohne Ton verwenden. Bei Rückstau nur das jüngste Bild behalten. DLNA erhält MPEG-TS über AVTransport. Google Cast über das optionale Programm `catt` und ältere AirPlay-Empfänger über HTTP `/play` erhalten HLS. Keine Umgehung von Kopplung oder PIN. Vom Betriebssystem als Monitor eingebundene Bildschirme werden über die Monitorauswahl bedient. Mac- und Linux-Rechner können als kompatible MediaRenderer empfangen. Als Sender benötigt die Anwendung den aktiven projectM-Renderer, derzeit unter Windows und Linux verfügbar.

Der Windows-Installer bietet für Renderer mit UPnP-UUID einen eigenen Windows-Eintrag vor der direkten Verbindung. Nur bei expliziter Auswahl den Windows-Helfer als separaten STA-Prozess starten. Vorher die Gerätebeschreibung erneut lesen. Im Helfer UPnP-Endpunkt, Container-ID und IPv4-Adresse abgleichen. Nur den über die anonyme Pipe empfangenen MPEG-TS-Strom über MediaPlayer und CastingConnection an Windows übergeben. Kein eigener TCP-Listener, keine Firewalländerungen und kein automatischer Wechsel zu einer anderen Route. Windows verwaltet die Freigabe und den HTTP-Transport. Nur im vertrauenswürdigen Netz einsetzen.

Für die Windows-Quelle 40 MiB als Ringpuffer verwenden. Die Windows-Formatprüfung liest Anfang und Ende einer endlichen Quelle. Für die Endprobe die neuesten vollständigen TS-Pakete liefern. Eine Positionsanzeige für den Livestream ist nicht verlässlich. Begrenzung auf 25.232.932.864 Byte abzüglich der Prüfreserve. „Live“ erfordert Rendering und Fortschritt beim Lesen. Beim Trennen Encoder stoppen, damit der Helfer die Verbindung bei Pipe-Ende schließen kann. Bei Stillstand oder Hängern zeitlich begrenzt abbrechen.

Referenzen: [UPnP AV Architecture 2, Abschnitt 6.2](https://openconnectivity.org/wp-content/uploads/2015/11/UPnP-av-AVArchitecture-v2.pdf), [AVTransport 3, Fehler 716 und Anhang A](https://openconnectivity.org/wp-content/uploads/2015/11/UPnP-av-AVTransport-v3-Service.pdf), [Microsoft Media Casting](https://learn.microsoft.com/en-us/windows/apps/develop/media-playback/media-casting).

Für die direkte Route den temporären HTTP-Server an die ausgewählte lokale Adresse binden, zufälligen Sitzungspfad verwenden und Zugriff auf den Zielhost sowie für Cast auf lokale Prüfabrufe beschränken. Nur ausgelieferte Videodaten an den Empfänger als Live-Verbindung werten. Bei Trennung die Auslieferung stoppen und DLNA-Stop nur für die eigene Medienadresse senden. Geräte können bereits gepufferte Bilder weiter anzeigen. Keine Firewallregeln ändern. Die Übertragung ist unverschlüsselt und nur für vertrauenswürdige Netze vorgesehen.

### Browser als Alternative

Für Geräte mit Browser im privaten IPv4-Netz **Browser-Link**, die angezeigte
Adresse auf dem Ziel öffnen, den dort angezeigten Code vergleichen und
genau einen Empfänger mit **Live senden** bestätigen. HTTP ist unverschlüsselt,
deshalb nur im vertrauten Netz verwenden. Keine automatische Router- oder
Firewallfreigabe. Ausschließlich das fertige Live-Bild übertragen, ohne Ton,
Pfade, Vorschau oder Steuerbefehle. Bei Trennung, Stillstand, Moduswechsel
oder Sitzungsende das Bild ausblenden. Freigaben nie speichern.
Auswahl, widerrufene und fremde Empfänger sowie Abbruch im Loopback-Test
prüfen. Echte TV-, Projektor- und WLAN-Abnahme separat dokumentieren.

## Technische Grenzen und Fehlerverhalten

- [RemoteControls](../../../ui/remote-controls.slint) und der Manager
  verwenden denselben Live-Zustand. Katalog, Auswahlregeln und Zeitplanung
  von Slint, Dateisystem und nativer Grafik trennen. Die bisherige
  [Selection::load](../../../src/remote_display/visualizer.rs) durch Auswahl
  aus einem stabilen Katalogstand ergänzen. Für jeden Wechsel jeden Kandidaten
  höchstens einmal versuchen. Eine ausdrücklich gewählte fehlerhafte Datei
  melden, ohne eine andere Datei ungefragt live zu schalten.
- Das letzte funktionierende Live-Preset bei Fehlern im Katalog, in der
  Vorschau oder beim Vorladen weiterlaufen lassen. Sind alle Kandidaten
  unbrauchbar, Automatik stoppen und Fehler mit **Erneut versuchen** melden.
  Ist keine gültige Live-Ausgabe mehr vorhanden, schwarz bleiben. Niemals
  selbstständig auf Deckdaten wechseln. Orbit bleibt eine manuelle Wahl.
- [VisualizerCapture](../../../src/playback/visualizer.rs) bleibt der einzige
  Leser des vorhandenen Master-Puffers. Erst außerhalb des Audiothreads
  frische PCM-Blöcke für Live, Wechselziel und Vorschau verteilen. Keinen
  zweiten Consumer am SPSC-Puffer oder ein weiteres Audiogerät öffnen.
  Nur bei Bedarf erfassen, Rückstände über 100 ms verwerfen. Kein zusätzlicher
  Lock, keine Allokation, Dateioperation, Grafik oder Wartezeit im Callback.
- Die Prozessgrenze aus [Spec 42](../42-external-display-projectm/PROJECTM.md)
  erhalten. Der Renderer erlaubt nur einen nativen Besitzer je Prozess.
  Keine parallele Initialisierung im selben Prozess erzwingen. Für Windows
  getrennte, überwachte Instanzen mit begrenzter Lebensdauer nutzen.
  Höchstens zwei native Renderinstanzen gleichzeitig vorsehen. Während der
  Vorbereitung eines Schnitts oder einer Blende darf die Vorschau pausieren.
  Nach Freigabe des zweiten Renderers eine weiterhin angeforderte Vorschau
  mit der aktuellen Auswahl fortsetzen. Für Linux vor der
  Freigabe die Isolation mehrerer Instanzen nachweisen. Falls nur eine
  Instanz sicher ist, parallele Vorschau und Blende transparent deaktivieren.
  Im Einzelbetrieb die private Vorschau vor Aktivierung der Live-Ausgabe
  stoppen. **Schnitt ohne Vorladen** anzeigen und zum Wechselzeitpunkt
  den letzten gültigen Live-Frame halten, während das neue Preset lädt.
  Hier gilt die Beatvorgabe für den Ladebeginn. Bei Fehlschlag einmal das
  vorige Live-Preset neu laden. Nach insgesamt spätestens zehn Sekunden
  ohne gültigen neuen oder wiederhergestellten Frame auf Schwarz wechseln,
  Wechselauftrag entwerten und **Erneut versuchen** anbieten.
- Native Abstürze, Zeitüberschreitungen, Abbruch, Resize und Gerätewechsel
  pro Ziel behandeln. Keine veralteten Bilder nach Moduswechsel, Schließen
  oder Neustart. Keine Änderungen an der Master-Ausgabe durch die Show.

## Umsetzung und Abnahme

| Schritt | Nachweis |
| --- | --- |
| 1 · Katalog und Profil | Mindestens 10.000 Testdateien mit Unterordnern, Unicode, gleichen Namen, überlappenden Wurzeln, Verweisschleifen, Lesefehlern und Dateien über 1 MiB. Abbruch, Neuscan, Offline-Laufwerk, Wiederanschluss, neue Zuordnung, Neustart und fehlerhafte Speicherung prüfen. Navigation bleibt bedienbar. |
| 2 · Show-Steuerung | Mit künstlicher Uhr alle drei Intervalle, Stopp, Standby, manuelles Übernehmen, Quellwechsel und leere, einzelne oder defekte Kandidaten prüfen. Mit festem Zufallsstartwert eine vollständige Shuffle-Runde ohne Wiederholung und den Verlauf belegen. |
| 3 · Beat und Übergänge | Bei 90, 120 und 150 BPM mit variabler Phase, Crossfader, Cue, Loop, Seek, Tempo- und Deckwechsel prüfen. Geplanten Beginn auf höchstens einen Live-Frame Abweichung im kontrollierten Test prüfen. Zwei Sekunden Wartegrenze, Blendenenden, Vorladefehler und Schnitt bei Last abdecken. |
| 4 · Vorschau und Fehler | Zwei unterscheidbare Testbilder und verspätete Antworten verwenden. Kein privater Frame auf dem externen Display, auch bei gleicher ID als vorgemerktes oder einziges Automatikziel. Vorschau ohne Display, Orbit bei frischem und gespeichertem Profil, Wiederaufnahme innerhalb der Sitzung, fehlendes Live-Preset, Schließen und Prozessabbruch prüfen. Gleiches Master-Audio mit und ohne Vorschau und keine zusätzlichen Callback-Allokationen nachweisen. |
| 5 · Bedienung und MC4000 | Automatisiert alle Befehle, einen parallelen Fremdcontroller mit identischem Befehl, gehaltene Tasten, beide Release-Varianten, Fokuswechsel und Disconnect prüfen. Alle 24 Kombinationen aus drei Sprachen, vier Layouts und zwei Slot-Konfigurationen prüfen. |
| 6 · Native Abnahme | Auf jeder freigegebenen Plattform 30 Minuten mit zwei sichtbaren Fenstern, echtem projectM, 1080p, zwei gemischten Tracks, Shuffle und Beatwechseln. Mindestens 100 Übergänge einschließlich manueller Wechsel. Im Mittel mindestens 30 neue Live-Bilder/s. Physisch am MC4000 testen. Keine zusätzlichen hörbaren Aussetzer, kein fortlaufender Ressourcenanstieg und keine unbeabsichtigte Veröffentlichung der Vorschau. |

Mit zwei Renderinstanzen die Vorschau beim Dauertest anfordern und das
Pausieren und Fortsetzen für Schnitte und Blenden prüfen. Im Einzelbetrieb
vorher separat die private Vorschau testen. Während der Show die gesperrte
Parallelvorschau, den Schnitt ohne Vorladen, die Wiederherstellung und das
Zeitlimit bei Ladefehlern prüfen. Die Freigabe als vollständiger Manager
setzt parallele Vorschau und weiche Übergänge auf der Windows-Referenzhardware
voraus. Eingeschränkte Plattformen ausdrücklich kennzeichnen.

Im Prüfprotokoll Hardware, Treiber, Audiopuffer, Presets, neue Live-Bilder/s,
Beatabweichung, Callback-Laufzeiten (p99 und Maximum), Aussetzer,
Speicherverlauf, Handles und beendete Hilfsprozesse mit und ohne Vorschau
dokumentieren. Automatisierte Befunde und persönliche Sicht-, Hör- und
Controllerabnahme getrennt ausweisen.
