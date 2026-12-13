# Musikdienste in der Bibliothek

Die Quellfassung vom 12.12.2026 ergänzt den Dialog **Bibliothek → Musiklinks**. Für den Import eigener Titellisten ist weiterhin kein Konto nötig. Die Onlinefunktionen benötigen eine beim jeweiligen Anbieter registrierte Anwendung mit Freigabe für den vorgesehenen Einsatz. Die Anmeldung erfolgt über den Systembrowser.

## Konfiguration für einen lokalen Arbeitsplatz

| Dienst | Umgebungsvariable der Anwendung | Exakte Rücksprungadresse |
|---|---|---|
| Spotify | `DRDJ_SPOTIFY_CLIENT_ID` | `http://127.0.0.1:43821/callback` |
| SoundCloud | `DRDJ_SOUNDCLOUD_CLIENT_ID` und `DRDJ_SOUNDCLOUD_CLIENT_SECRET` | `http://127.0.0.1:43822/callback` |
| TIDAL | `DRDJ_TIDAL_CLIENT_ID` | `http://127.0.0.1:43823/callback` |

Trage die passende Adresse bei der Registrierung ein. Stelle die Variablen nur dem lokalen App-Prozess zur Verfügung. Halte Client-Geheimnisse aus Repository, Installationspaketen, Screenshots und Protokollen heraus. Für die Verteilung mit einem gemeinsamen vertraulichen SoundCloud-Client ist der Schlüsselaustausch auf einem geschützten Server erforderlich.

**Verbinden** öffnet die Anmeldung für den ausgewählten Dienst. Der lokale Rückkanal ist nur während der Anmeldung aktiv. Der verschlüsselte Tresor nutzt den Schlüsselspeicher des Betriebssystems. Ist nur eine Sitzung möglich, weist der Dialog darauf hin. Die App erneuert ablaufende Tokens bei Bedarf. **Trennen** entfernt nach Bestätigung die lokale Anmeldung und leert den zugehörigen Katalogcache. Für SoundCloud fordert die App zusätzlich den Widerruf beim Dienst an.

## Arbeiten mit dem Katalog

- **Online suchen** fragt verbundene Dienste parallel ab. **Meine Playlists** zeigt persönliche Listen. Wähle eine Liste und dann **Titel anzeigen**. **Mehr laden** holt die nächste Seite vom Anbieter.
- **Filter anwenden** grenzt geladene Treffer nach Genre, BPM und Tonart ein. Ein aktiver Filter schließt Titel ohne den betreffenden Wert aus. Tempo und Tonart sind abhängig von den gelieferten Metadaten.
- Cover und Katalogseiten liegen zeitweise im Arbeitsspeicher. Die App behält höchstens acht Seiten je Dienst für jeweils vier Minuten, bis zu 80 kleine Cover und 2.000 Onlinetitel in der aktuellen Ansicht. Über **Leeren** lassen sich auch die importierten Links der Sitzung entfernen.
- **Im Browser öffnen** ruft die offizielle Titelseite auf. Die Wiedergabe und die verfügbare Qualität bestimmt der Musikdienst. Die Bibliothekssuche hilft, eine eigene Audiodatei zum Mixen zu finden.

## Umfang der Freigabe

Die [Spotify-Richtlinie, Abschnitt III](https://developer.spotify.com/policy) beschränkt die Kombination mit anderen Diensten und das Mischen. Bei mehreren verbundenen Diensten wählst du Spotify separat. Nur bei entsprechender schriftlicher Partnerfreigabe für die gemeinsame Katalogabfrage darf der Betreiber `DRDJ_SPOTIFY_CROSS_SERVICE_APPROVED=1` konfigurieren. Die Einstellung ändert keine Audiorechte.

Die [SoundCloud-API-Bedingungen](https://developers.soundcloud.com/docs/api/terms-of-use/) und die [TIDAL-Player-Vorgaben](https://developer.tidal.com/documentation/api-sdk/api-sdk-overview) begrenzen die Wiedergabe. Die App leitet öffentliche Musikdienst-Streams weder in die Decks noch in die Aufnahme weiter. Ein freigegebener nativer Audiopfad für Volltitel, Vorschauen im Player, Qualitätswahl und adaptive Übertragung bleibt offen.

Die Funktion wurde lokal implementiert. Anmeldung, Providerantworten und Laufzeitverhalten sind ungeprüft.
