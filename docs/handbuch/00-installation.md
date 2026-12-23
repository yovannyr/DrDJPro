# Installation und Updates

Für **Dr. DJ Pro 0.5.0** gibt es vier Installationspakete. Öffne auf der Release-Seite den Bereich **Assets** und wähle die Datei für deinen Rechner. [Version 0.5.0 herunterladen](https://github.com/yovannyr/DrDJPro/releases/tag/v0.5.0)


![Wähle die Plattform und bei einem Mac den passenden Prozessor. Die Dateiendung zeigt, wie das Paket installiert wird.](bilder/installation.png)

*Wähle die Plattform und bei einem Mac den passenden Prozessor. Die Dateiendung zeigt, wie das Paket installiert wird.*

| Dein System | Datei unter „Assets“ | Installation und Start |
| --- | --- | --- |
| Windows x64 | `Dr-DJ-Pro-0.5.0-Windows-x64.msi` | MSI öffnen und die Installation abschließen. **Dr. DJ Pro** im Startmenü öffnen. Die Installation gilt für dein Benutzerkonto. |
| macOS ab 14, Apple Silicon | `Dr-DJ-Pro-0.5.0-macOS-Apple-Silicon.dmg` | DMG öffnen, **Dr. DJ Pro** auf **Programme** ziehen und von dort starten. |
| macOS ab 14, Intel | `Dr-DJ-Pro-0.5.0-macOS-Intel.dmg` | DMG öffnen, **Dr. DJ Pro** auf **Programme** ziehen und von dort starten. |
| Ubuntu 24.04 amd64 | `Dr-DJ-Pro-0.5.0-Ubuntu-amd64.deb` | Im Downloadordner mit der Paketverwaltung installieren, etwa mit `sudo apt install ./Dr-DJ-Pro-0.5.0-Ubuntu-amd64.deb`. **Dr. DJ Pro** im Anwendungsmenü öffnen. |

Auf dem Mac zeigt ** → Über diesen Mac** den passenden Prozessortyp. Steht dort ein Apple-Chip wie **M1** oder **M2**, wähle Apple Silicon. Für einen Intel-Prozessor wähle das Intel-Paket.

**Visualizer unter Windows** · Das MSI enthält projectM und den Windows-Casting-Helfer. Der Visualizer benötigt zum Senden FFmpeg mit libx264. Unter Windows sucht er zuerst im PATH und danach unter %LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe. Bei einer WinGet-Installation im Benutzerkonto kannst du die Animation auch mit gekürztem PATH senden. Dr. DJ Pro ändert keine Firewallregeln. Bei laufendem Visualizer unter **Anzeige** den Eintrag **Windows · Gerätename · DLNA** und **Live senden** wählen. Der Windows-Dienst muss im Netz verfügbar sein. [Anleitung und Grenzen](../specs/43-visualizer-preset-manager/TESTEN.md)

## Download überprüfen

Windows kann bei der Installation einen unbekannten Herausgeber melden. Die MSI hat keine Herausgebersignatur. Die Mac-App trägt eine Ad-hoc-Signatur und ist nicht von Apple notarisiert. Zum Prüfen der heruntergeladenen Datei steht bei denselben Assets die Datei `SHA256SUMS.txt` bereit.

Führe im Downloadordner den passenden Befehl aus. Vergleiche die gesamte ausgegebene Prüfsumme mit der Zeile für genau diesen Dateinamen in `SHA256SUMS.txt`. Bei einer Abweichung lade das Paket erneut von der Release-Seite.

| System | SHA-256 berechnen |
| --- | --- |
| Windows (PowerShell) | `Get-FileHash .\Dr-DJ-Pro-0.5.0-Windows-x64.msi -Algorithm SHA256` |
| macOS | `shasum -a 256 Dr-DJ-Pro-0.5.0-macOS-Apple-Silicon.dmg` (auf Intel den Intel-Dateinamen einsetzen) |
| Ubuntu | `sha256sum Dr-DJ-Pro-0.5.0-Ubuntu-amd64.deb` |

## Vor einem Update die Bibliothek sichern

1. Beende Dr. DJ Pro regulär, damit ausstehende Änderungen gespeichert werden.
2. Kopiere den Bibliotheksordner an einen anderen Speicherort. Er enthält die Datenbank `library.sqlite3` mit Einträgen wie Crates, Hot Cues und gespeicherten Loops. Übernimm auch die vorhandenen Begleitdateien, darunter gegebenenfalls `library.sqlite3.bak`.
3. Sichere deine Musikordner separat. Der Import merkt sich den Dateipfad. Die Musikdatei selbst bleibt dort, wo du sie abgelegt hast.

| System | Standardordner der Bibliothek |
| --- | --- |
| Windows | `%LOCALAPPDATA%\DrDJPro` in die Adressleiste des Explorers eingeben. |
| macOS | Im Finder unter **Gehe zu → Gehe zum Ordner …** den Pfad `~/Library/Application Support/DrDJPro` eingeben. |
| Ubuntu | `~/.local/share/DrDJPro`. Wenn `XDG_DATA_HOME` einen absoluten Pfad vorgibt, liegt der Ordner unter `$XDG_DATA_HOME/DrDJPro`. |

Wer für die Bibliothek mit `DRDJ_LIBRARY_PATH` einen eigenen Speicherort eingestellt hat, sichert die Datenbank samt Begleitdateien dort.

## Eine neuere Version einspielen

Öffne die Veröffentlichungen und prüfe Versionsnummer, Zielsystem und Hinweise. [Alle Veröffentlichungen](https://github.com/yovannyr/DrDJPro/releases)

Beende die App nach der Sicherung. Öffne unter Windows das neue MSI mit demselben Benutzerkonto. Ersetze auf macOS die App in **Programme** durch die neue aus dem DMG. Installiere unter Ubuntu das neue DEB mit der Paketverwaltung. Öffne danach eine bekannte Crate und lade einen vertrauten Track. Prüfe, ob die Datei erreichbar ist und deine gespeicherten Cues angezeigt werden.


## Die Bedienelemente deiner Ausgabe finden

Die Aufnahmen zeigen die Windows-Oberfläche mit den sechs Menüs. Einzelne Fenster und Screenshots tragen englische Beschriftungen. In der Vorschau 0.1.0 RC1 erreichst du mehrere Funktionen über Direktknöpfe. Für einen direkten Vergleich helfen diese Wege.

| Aufgabe | Vorschau RC1 | Ausgabe mit Menüleiste |
| --- | --- | --- |
| Ausgabe und Vorhören | AUDIO, danach MON | Einstellungen → Audioausgang… bzw. Kopfhörer und Vorhören… |
| MIDI und USB-Geräte | RECONNECT MIDI oder USB / HID | Einstellungen → MIDI-Controller… |
| Externe Anzeige und Pads | REMOTE | Ansicht → Externes Display öffnen |
| Musik und iTunes importieren | Files → Add files bzw. iTunes | Datei → Musikdateien importieren… bzw. iTunes-Mediathek öffnen… |
| Web und integrierte Hilfe | WEB und HELP unter Windows | Ansicht → Webbrowser öffnen bzw. Hilfe → Handbuch öffnen |
| Fehlerberichte | REPORTS | Hilfe → Fehlerberichte… |

Wenn du eine später hinzugekommene Funktion in RC1 suchst, prüfe die Versionsangabe und die Hinweise der jeweiligen Veröffentlichung. Die Beispiele zu Setplanung und MIDI-Szenen beziehen sich auf die dokumentierte Fassung mit Menüleiste.

## Performance-Praxis · Das installierte Layout erkennen

Wähle im Menü Ansicht (View) zuerst zwei Decks und dann Performance. Unter Windows erreichst du dieselbe Ansicht mit Strg+3. Öffne das Menü noch einmal und lies die Häkchen ab.

![Im Ansichtsmenü stehen Layout und Deckanzahl in zwei getrennten Gruppen.](bilder/performance-00.png)

*Im Ansichtsmenü stehen Layout und Deckanzahl in zwei getrennten Gruppen.*

**Prüfpunkt.** Die Aufnahme zeigt Performance und 2 decks als aktive Auswahl. Oben im Hauptfenster stehen jetzt zwei Detailwellen untereinander. Bei vier Slots verwendet die App die Modern-Anordnung.

---

[Inhaltsverzeichnis](README.md) · [Weiter · Dein erster Mix](01-erster-mix.md)
