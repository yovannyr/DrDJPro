# KI-Anbieter und Vorschläge

Du suchst eine Idee für den nächsten Titel. Ein Modell kann einen Vorschlag aus Titel und Interpret formulieren, während du die eigentliche Eignung am Deck hörst. Die drei Funktionen lassen sich einzeln einrichten. Für den ersten Versuch genügt eine einzige Zuordnung.

## Anbieter auswählen und verbinden

Öffne Anbieter. Wähle den Zugang, den du verwenden möchtest.

- **Lokaler Modellserver.** Starte den Server auf deinem Rechner und klicke auf Lokale KI erkennen. Wähle einen Treffer, prüfe Basis-URL und Modell und klicke auf Speichern. Läuft dein Server auf einem anderen Port, trage die Adresse unter Neuer Anbieter von Hand ein.
- **API-Schlüssel.** Klicke auf Neuer Anbieter, wähle die Vorlage und trage Modell und Schlüssel ein. Für einen externen Dienst schaltest du Nur lokale KI aus und bestätigst die externe Adresse, falls das Formular danach fragt. Speichern und testen sendet eine kleine Anfrage. Dabei können Kosten beim Anbieter entstehen.
- **ChatGPT-Abo.** Wähle unter Neuer Anbieter die OpenAI-Vorlage und ChatGPT-Abo. Speichere den Anbieter und starte Continue with ChatGPT. Schließe die Freigabe im Systembrowser ab. Modelle abrufen zeigt die für diesen Zugang verfügbaren Modelle. Welche nutzbar sind, hängt von deinem Konto ab.

![Dieses Anbieterformular zeigt die Modellfähigkeiten und ein leeres Schlüsselfeld. Wähle die Fähigkeiten passend zum tatsächlich verwendeten Modell.](bilder/anbieter.png)

*Dieses Anbieterformular zeigt die Modellfähigkeiten und ein leeres Schlüsselfeld. Wähle die Fähigkeiten passend zum tatsächlich verwendeten Modell.*

### Lokal anfangen

Starte deinen lokalen Modellserver und prüfe die Adresse vor dem Speichern. Frage seine Modelle ab. Fehlt das gewünschte Modell, kläre die Modellkennung am Server, bevor du an der Trackauswahl etwas änderst.

## Funktionen verstehen

- Assistent gibt dir einen kurzen Textvorschlag und kann Titel und Interpret über ein Lesewerkzeug abfragen. Wähle dafür ein Modell mit Chat und Tools.
- Erklärungen liefert einen Textvorschlag anhand derselben Metadaten. Dafür genügt ein Modell mit Chat. Welche Vorschläge du im Set ausprobierst, entscheidest du selbst.
- Embeddings wandelt Titel und Interpret in einen Zahlenvektor um. Mit einem für Embeddings eingerichteten Modell kannst du testen, wie viele Dimensionen es liefert. Die App zeigt dir diese Anzahl an.

![Assistent, Erklärungen und Embeddings liefern unterschiedliche Ergebnisse aus den freigegebenen Metadaten.](bilder/datenweg.png)

*Assistent, Erklärungen und Embeddings liefern unterschiedliche Ergebnisse aus den freigegebenen Metadaten.*

### Text oder Zahlenvektor?

Wähle Erklärungen, wenn du eine lesbare Anregung zu einem Track möchtest. Möchtest du den Embedding-Zugang prüfen, achte auf die ausgegebene Dimension. Eine Zahl wie die Vektordimension beschreibt weder die Energie noch die Tonart des Tracks.

## Vorschläge für den markierten Titel

1. Markiere einen Track in der Bibliothek.
2. Öffne Einstellungen → Analyse-Einstellungen… und wähle unter den Funktionen Assistent, Embeddings oder Erklärungen.
3. Wähle den Anbieter und das Modell. Bei einem Cloud-Anbieter zeigt die App die Datenklasse an und fragt nach deiner Freigabe für diese Zuordnung.
4. Klicke auf Zuordnen und anschließend auf Für gewählten Titel ausführen. Du erhältst einen Vorschlag zum ausgewählten Track oder die Dimension des erzeugten Vektors. Streaming-fähige Modelle können Text schon während der Antwort anzeigen.

Mit Abbrechen beendest du eine laufende Anfrage. Der lokale Library-Assistent, die Audioanalyse und die Wiedergabe funktionieren auch ohne Anbieter.

![Im Funktionsbereich ordnest du Anbieter und Modell zu. Die Ausführung bezieht sich auf den gewählten Bibliothekstitel.](bilder/ki-funktionen.png)

*Im Funktionsbereich ordnest du Anbieter und Modell zu. Die Ausführung bezieht sich auf den gewählten Bibliothekstitel.*

### Den Bezug zur Auswahl prüfen

Wähle zwei Titel mit deutlich unterschiedlichen Namen und führe dieselbe eingerichtete Textfunktion nacheinander aus. Achte darauf, auf welchen Titel die jeweilige Antwort Bezug nimmt. Ob zwei Passagen tatsächlich harmonieren, prüfst du mit den Aufnahmen im Kopfhörer.

## Zugangsdaten verwalten und Fehler beheben

- Nur lokale KI beschränkt Anfragen auf den eigenen Computer. Ein Server im WLAN zählt als extern. Die automatische Suche prüft ausschließlich drei lokale Standardports.
- Freigabe widerrufen beendet die Cloud-Freigabe für die Zuordnung. Mit Zuordnung lösen deaktivierst du die Funktion.
- Der Sitzungszähler zeigt Anfragen und die vom Anbieter gemeldeten Tokens. Das optionale Tokenlimit dient als Hinweis. Die verbindlichen Tarifgrenzen und Kosten siehst du beim Anbieter.
- Ein eingegebener Schlüssel lässt sich ersetzen oder löschen. Beim Duplizieren eines Anbieters gibst du dessen Zugang separat ein. Entfernst du den Anbieter, löscht die App auch seine Zugangsdaten und Zuordnungen.
- Windows verwendet die Anmeldeinformationsverwaltung, macOS den Schlüsselbund und Linux den Secret Service für den Tresorschlüssel. Ist der Dienst gesperrt oder fehlt er, zeigt die KI-Seite den Sitzungsbetrieb an. Für dauerhafte Speicherung entsperrst du den Dienst, startest Dr. DJ Pro erneut und speicherst den Schlüssel.
- Konto trennen beendet die lokale ChatGPT-Sitzung und versucht den Widerruf bei OpenAI. Meldet die App einen ausstehenden Widerruf, kannst du die Freigabe in deinem Konto entfernen. Alle KI-Zugangsdaten entfernen löscht die lokalen Schlüssel und Kontodaten für sämtliche Anbieter.
- **Lokaler Anbieter nicht erreichbar.** Prüfe Server, Port und geladenes Modell. Markiere anschließend den gespeicherten Anbieter und klicke auf Verbindung testen.
- **Authentifizierung fehlgeschlagen.** Ersetze den Schlüssel oder melde das Konto erneut an.
- **Modell nicht gefunden.** Rufe die Modelle des Anbieters ab und speichere die passende Kennung.
- **Keine Cloud-Freigabe.** Prüfe den globalen Schalter und die Freigabe der einzelnen Funktion.
- **Anbieter meldet ein Limit.** Prüfe deine Nutzung beim ausgewählten Anbieter. Ein anderer Anbieter wird nur durch deine eigene Auswahl verwendet.

Wenn nach dem Trennen noch ein Widerruf aussteht, öffne die [Nutzungsverwaltung deines ChatGPT-Kontos](https://chatgpt.com/settings/usage) und kontrolliere dort die Freigabe.

![Vorlage, Basisadresse, Modell und Zugang sind getrennte Angaben. Das erleichtert die Zuordnung einer Fehlermeldung.](bilder/anbieter.png)

*Vorlage, Basisadresse, Modell und Zugang sind getrennte Angaben. Das erleichtert die Zuordnung einer Fehlermeldung.*

### Eine Anfrage ohne Rätsel eingrenzen

Ein erreichbarer Server kann eine unbekannte Modellkennung melden. Prüfe erst die Verbindung, rufe dann die Modellliste ab und kontrolliere zuletzt die Funktionszuordnung. Bei gesperrtem Tresor beachte den Sitzungsstatus, bevor du dich auf einen späteren Neustart verlässt.

## Performance-Praxis · Zwei Voraussetzungen für einen KI-Vorschlag prüfen

Öffne Einstellungen → Analyse-Einstellungen… → Functions. Lies bei Assistant die Zuordnung und den Hinweis zum gewählten Track. Kehre zu den Decks zurück, markiere einen Titel in Library und öffne Functions erneut. Prüfe, welche Voraussetzung noch fehlt.

![Der Funktionsbereich nennt die fehlende Zuordnung über Assign und die erforderliche Bibliotheksauswahl darunter.](bilder/performance-09.png)

*Der Funktionsbereich nennt die fehlende Zuordnung über Assign und die erforderliche Bibliotheksauswahl darunter.*

**Prüfpunkt.** Die Abbildung zeigt zwei getrennte Hinweise. Dem Assistant fehlt die Anbieterzuordnung, und es ist kein Bibliothekstitel ausgewählt. Ein geladenes Deck allein erfüllt die Titelauswahl nicht.

---

[Inhaltsverzeichnis](README.md) · [Zurück · Audio, Controller und externes Display](08-audio-und-controller.md) · [Weiter · Einstellungen, Hilfe und Fehlerdiagnose](10-einstellungen-und-diagnose.md)
