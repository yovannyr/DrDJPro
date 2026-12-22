# Visualizer in DRDJ Pro testen

## Sammlung und Show

1. **Alt+Umschalt+V** öffnet den Manager. Über **Ordner hinzufügen…** einen entpackten, vertrauenswürdigen Ordner mit MilkDrop-Dateien auswählen. Die Suche erfasst Unterordner. Die Originaldateien bleiben unverändert.
2. Links oben bestimmt die **Preset-Quelle** die Show. Der zweite Auswahlkasten und die Suche filtern die sichtbare Liste unabhängig davon. Für einen vertraulichen Test zuerst die Show auf einen anderen Ordner oder auf Favoriten beschränken.
3. Eine Zeile auswählen und **Vorschau starten**. Das Bild erscheint im Manager. Die Vorschau kann beim Vorladen oder bei hoher Last pausieren.
4. Über **Display öffnen** und anschließend **Visualizer (projectM)** die Live-Ausgabe starten. Das lokale externe Fenster beginnt mit Deck A. Vor dem Anschließen einer Projektion in den Visualizer wechseln. Die Animation beginnt mit Orbit.
5. Mit **Live übernehmen** die Auswahl laden. Unter **Show-Steuerung** Intervall, Shuffle, Beatquelle und Blende wählen. **Sofort** überspringt das Warten für einen manuellen Wechsel. **Automatik starten** beginnt die Show. Die Automatik läuft bei geschlossenem Manager weiter.
6. Unter **Ordner** lassen sich Ordner neu zuordnen und umbenennen. Entfernen ändert nur den Katalog. Unter Windows liegt das Profil in `%LOCALAPPDATA%\DrDJPro\visualizer.json`.

## Fernseher oder Beamer

Für HDMI, DisplayPort und bereits gekoppelte drahtlose Bildschirme in Windows den Desktop **erweitern**. Beim Duplizieren zeigt das Betriebssystem auch die DJ-Oberfläche. Im Manager **Anzeige** öffnen, **Displays suchen**, das Ziel anhand von Name, Position und Auflösung auswählen und **Live senden** drücken. Escape im Vollbild oder **Trennen** beendet die Projektion.

## Browser im lokalen Netz

Nur in einem vertrauenswürdigen privaten Netz verwenden. Die Übertragung über HTTP ist unverschlüsselt. Gastnetze, VPN, Firewall oder Client-Isolation können die Verbindung verhindern. DRDJ Pro ändert keine Firewall- oder Routerregeln.

1. Im Visualizer unter **Anzeige** auf **LAN starten** klicken.
2. Die angezeigte Adresse einschließlich Port im Browser des Fernsehers, Projektors oder eines angeschlossenen Rechners öffnen. Ein Klick in die Webseite fordert Vollbild an.
3. Den sechsstelligen Code am Gerät mit dem Eintrag im Zielmenü vergleichen und genau dieses Gerät über **Live senden** auswählen. Ein neuer Empfänger löst den bisherigen ab.
4. **Trennen** widerruft die Bildfreigabe. **LAN stoppen** beendet zusätzlich den lokalen Server. Bei einem Verbindungsabbruch die Seite erneut öffnen und den neuen Code auswählen.

Nur fertige Live-Bilder werden als JPEG mit 1280 × 720 und höchstens 20 Bildern/s verschickt. Ton und Vorschaubilder bleiben lokal. Für Beatgenauigkeit die direkte Monitorverbindung bevorzugen. Netzwerk, Bilddekodierung und TV-Bildverbesserung erhöhen die Verzögerung. Geräte ohne Browser benötigen eine vom Betriebssystem unterstützte Displayverbindung.

## MC4000

Bei verbundenem Gerät im Manager **MC4000 für Visualizer** aktivieren. Der Browserregler bewegt die Auswahl. Die Browsernoten 31, 7, 16, 17 und 27 steuern Vorschau, Live-Übernahme, Zurück, Weiter und Automatik. Beim Verlassen des Managers, Fokusverlust oder Trennen des Geräts endet die Belegung. Die Beschriftungen am physischen Gerät sowie die Langzeit-, Hör- und Displayabnahme bleiben separat zu prüfen.

## Plattformen

Windows verwendet zwei isolierte projectM-Hilfsprozesse. Im Einzelbetrieb auf anderen Plattformen ist die Vorschau bei aktiver Live-Ausgabe gesperrt. Es gibt dort nur Schnitte ohne Vorladen. Der Katalog funktioniert auch in Builds ohne projectM.
