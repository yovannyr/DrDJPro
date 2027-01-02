# Visualizer in DRDJ Pro testen

## Sammlung und Show

1. **Alt+Umschalt+V** öffnet den Manager. Über **Ordner hinzufügen…** einen entpackten, vertrauenswürdigen Ordner mit MilkDrop-Dateien auswählen. Die Suche erfasst Unterordner. Die Originaldateien bleiben unverändert.
2. Links oben bestimmt die **Preset-Quelle** die Show. Der zweite Auswahlkasten und die Suche filtern die sichtbare Liste unabhängig davon. Für einen vertraulichen Test zuerst die Show auf einen anderen Ordner oder auf Favoriten beschränken.
3. Eine Zeile auswählen und **Vorschau starten**. Das Bild erscheint im Manager. Die Vorschau kann beim Vorladen oder bei hoher Last pausieren.
4. Über **Display öffnen** und anschließend **Visualizer (projectM)** die Live-Ausgabe starten. Das lokale externe Fenster beginnt mit Deck A. Vor dem Anschließen einer Projektion in den Visualizer wechseln. Die Animation beginnt mit Orbit.
5. Mit **Live übernehmen** die Auswahl laden. Unter **Show-Steuerung** Intervall, Shuffle, Beatquelle und Blende wählen. **Sofort** überspringt das Warten für einen manuellen Wechsel. **Automatik starten** beginnt die Show. Die Automatik läuft bei geschlossenem Manager weiter.
6. Unter **Ordner** lassen sich Ordner neu zuordnen und umbenennen. Entfernen ändert nur den Katalog. Unter Windows liegt das Profil in `%LOCALAPPDATA%\DrDJPro\visualizer.json`.

## Direkt an einen Fernseher oder Beamer senden

1. Rechner und Empfänger mit demselben vertrauenswürdigen privaten Netz verbinden. Am TV die Medienwiedergabe über das Netzwerk zulassen.
2. Bei laufendem Visualizer im Manager **Anzeige** öffnen. Die Suche startet automatisch. Bei Bedarf **Displays suchen** anklicken und auf das Ende der Suche warten.
3. Unter Windows zuerst **Windows · Gerätename · DLNA** wählen. Für die direkte Verbindung alternativ den Eintrag ohne Windows-Präfix auswählen und **Live senden** drücken. Eine Anfrage auf dem Fernseher gegebenenfalls bestätigen. **Browser-Link** ist nur für die Browseransicht nötig.
4. Preset wechseln und das Bild prüfen. **Trennen** beendet den Stream. Der Fernseher kann gepufferte Bilder noch einige Sekunden zeigen. Vor dem Wechsel in ein anderes Netz die Verbindung trennen.

Als Sender benötigt DRDJ Pro unter Windows oder Linux einen aktiven projectM-Renderer und FFmpeg mit libx264. DRDJ Pro sucht zuerst im `PATH`. Unter Windows prüft der Visualizer zusätzlich `%LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe`. Damit funktioniert eine WinGet-Installation im Benutzerkonto auch bei gekürztem `PATH`. Auf macOS ist der projectM-Renderer derzeit deaktiviert. Gesendet wird nur das Live-Bild in 720p mit 25 Bildern/s ohne Ton. Das Netzwerkvideo ist zeitversetzt und läuft über unverschlüsseltes HTTP. DRDJ Pro öffnet keine Firewallregeln. Bei fehlendem Bild die Erreichbarkeit im privaten Netz und die Unterstützung für H.264 in MPEG-TS prüfen.

Google Cast benötigt zusätzlich ein aktuelles [catt](https://github.com/skorokithakis/catt) im PATH. Direkte AirPlay-Wiedergabe setzt einen Empfänger voraus, der Video über das ältere HTTP-Verfahren akzeptiert. Diese beiden Übertragungswege sind experimentell. Bei erforderlicher Kopplung ein vom Betriebssystem bereitgestelltes erweitertes Display verwenden, etwa Miracast unter Windows.

### Windows und „Wiedergabe auf Gerät“

Das MSI enthält ab 0.5.0 den Helfer `DrDJCast.exe`. Der Windows-Eintrag nutzt den bereits eingerichteten Windows-Streamingdienst. DRDJ Pro verlangt keine Administratorrechte und ändert keine Firewallregeln. Das Gerät muss unter Windows erreichbar sein. Bei Problemen zuerst mit „Wiedergabe auf Gerät“ im Explorer eine Videodatei testen. Wenn die Windows-Komponenten fehlen oder durch Richtlinien gesperrt sind, kann die App die Übertragung nicht erzwingen.

Die Übertragung benötigt etwa 7,5 Mbit/s. Die Zeitanzeige des Fernsehers kann bei Live-Video auf wenigen Sekunden stehen bleiben. Spulen und Pause am Fernseher sind nicht vorgesehen. Vor einer durchgehenden Show von sieben Stunden oder mehr die Ausgabe in einer Pause neu starten. **Disconnect** trennt die Verbindung.

Der Eintrag ohne Windows-Präfix nutzt einen HTTP-Server in DRDJ Pro. DLNA-Fehler 716 bedeutet, dass der Fernseher die angegebene Videoquelle nicht abrufen konnte. Ob die Firewall die Ursache ist, lässt sich daraus allein nicht ableiten.

### Mac oder Linux-Rechner als Empfänger

Auf dem Zielrechner beispielsweise in Kodi unter **Einstellungen → Dienste → UPnP/DLNA** die UPnP-Unterstützung und die Fernsteuerung über UPnP einschalten. Das nur im vertrauten Netz tun. Kodi geöffnet lassen und in DRDJ Pro **Displays suchen** wählen. Das Ziel muss als MediaRenderer Videowiedergabe anbieten. Ein Dateiserver, eine freigegebene Mediathek oder ein reiner Musikempfänger genügt dafür nicht. Falls der Empfänger kein kompatibles Videoformat meldet, steht die Browseransicht zur Verfügung.

## Angeschlossene und gekoppelte Bildschirme

Für HDMI, DisplayPort und bereits gekoppelte drahtlose Bildschirme in Windows den Desktop **erweitern**. Beim Duplizieren zeigt das Betriebssystem auch die DJ-Oberfläche. Im Manager **Anzeige** öffnen, **Displays suchen**, das Ziel anhand von Name, Position und Auflösung auswählen und **Live senden** drücken. Escape im Vollbild oder **Trennen** beendet die Projektion.

## Browser im lokalen Netz

Nur in einem vertrauenswürdigen privaten Netz verwenden. Die Übertragung über HTTP ist unverschlüsselt. Gastnetze, VPN, Firewall oder Client-Isolation können die Verbindung verhindern. DRDJ Pro ändert keine Firewall- oder Routerregeln.

1. Im Visualizer unter **Anzeige** auf **Browser-Link** klicken.
2. Die angezeigte Adresse einschließlich Port im Browser des Fernsehers, Projektors oder eines angeschlossenen Rechners öffnen. Ein Klick in die Webseite fordert Vollbild an.
3. Den sechsstelligen Code am Gerät mit dem Eintrag im Zielmenü vergleichen und genau dieses Gerät über **Live senden** auswählen. Ein neuer Empfänger löst den bisherigen ab.
4. **Trennen** widerruft die Bildfreigabe. **LAN stoppen** beendet zusätzlich den lokalen Server. Bei einem Verbindungsabbruch die Seite erneut öffnen und den neuen Code auswählen.

Nur fertige Live-Bilder werden als JPEG mit 1280 × 720 und höchstens 20 Bildern/s verschickt. Ton und Vorschaubilder bleiben lokal. Für Beatgenauigkeit die direkte Monitorverbindung bevorzugen. Netzwerk, Bilddekodierung und TV-Bildverbesserung erhöhen die Verzögerung. Für Geräte ohne Browser zuerst die direkte Übertragung oder einen erweiterten Bildschirm prüfen.

## MC4000

Bei verbundenem Gerät im Manager **MC4000 für Visualizer** aktivieren. Der Browserregler bewegt die Auswahl. Die Browsernoten 31, 7, 16, 17 und 27 steuern Vorschau, Live-Übernahme, Zurück, Weiter und Automatik. Beim Verlassen des Managers, Fokusverlust oder Trennen des Geräts endet die Belegung. Die Beschriftungen am physischen Gerät sowie die Langzeit-, Hör- und Displayabnahme bleiben separat zu prüfen.

## Plattformen

Windows verwendet zwei isolierte projectM-Hilfsprozesse. Im Einzelbetrieb auf anderen Plattformen ist die Vorschau bei aktiver Live-Ausgabe gesperrt. Es gibt dort nur Schnitte ohne Vorladen. Der Katalog funktioniert auch in Builds ohne projectM.
