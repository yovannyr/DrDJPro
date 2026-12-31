# H0 · Messprotokoll 1

[Geltungsbereich und Ziele](SPEC_HYBRID_STEM_ENGINE_DE.md) · [Entscheidung und Grenzwerte](ADR.md) · [Arbeitspakete](tasks.json)

**Stand vor der Messung.** Es liegen hier keine Geräte-, Lizenz-, Korpus- oder Hörnachweise vor. Das Node-Werkzeug prüft und aggregiert exportierte Rohbeobachtungen für SC-H02–07 und gepaarte Scores für SC-H11. Es nimmt selbst weder Audio noch Controllerereignisse auf. Ein vollständiger Zahlenbericht ist ein Teil des Prüfprotokolls. Alle manuellen Kriterien bleiben gesondert nachzuweisen.

## Reihenfolge und Ablage

H0-01 dokumentiert die geprüften Pfade und Befunde im [Bestand](BESTAND.md). H0-02 hält Architektur, Plattformen und Lizenzfragen im [ADR](ADR.md) fest. H0-03 umfasst dieses Protokoll, [Harness](harness.mjs), [Regressionstests](harness.test.mjs) und die [Aufgabenliste](tasks.json). Befehle und Ergebnis stehen im Abschnitt „Reproduzieren“.

`tasks.json` ist die Arbeitsreihenfolge H1 → H5. Jeder Auftrag folgt direkt auf den vorherigen Eintrag. `paths` nennt vorhandene, vom Repository-Stamm aus adressierte Dateien für den **künftigen** Auftrag. `acceptance` verknüpft Auftrag und SC, `tests` enthält Startbefehle. Je Auftrag passende neue Regressionen ergänzen und sicherstellen, dass die Filter tatsächlich Tests ausführen. Zu jeder ID Basisstand, geänderte Dateien, Befund, Kommandos, Ergebnisse und ausstehende native Schritte protokollieren. Ein fehlender Beleg bleibt offen. H2 muss den Prepare-Pfad eigenständig abnehmen können.

| Gate | Aufträge | Nachweis |
|---|---|---|
| H1 | H1-01 bis H1-09 | Explizite Analyse, Importregression, Backend und Paket, Cache, Batch, Transfer und Qualität · SC-H01/02/09/11/12/13/14 |
| H2 | H2-01 bis H2-07 | Intel 2014 zuerst, Wiedergabe, Mixer, Tastatur, MIDI und Last · SC-H02/03/04/07/08/09/14 |
| H3 | H3-01 bis H3-03 | Geräteprofil, On Load und Auto, eigener Korpus- und Hörtest vor Freigabe · SC-H05/07/10/11 |
| H4 | H4-01 bis H4-03 | Segmentbetrieb, Pad und Live-Sperre · SC-H06/07/10/11 |
| H5 | H5-01 bis H5-04 | Upgrade, Distribution, physische Matrix, Regression und Doku · SC-H01–H14 |

## Reproduzieren

Node.js 22 mit Standardbibliothek genügt. Vom Repository-Stamm aus ausführen.

```sh
node --test docs/specs/44-Stem-Engine/harness.test.mjs
node docs/specs/44-Stem-Engine/harness.mjs --fixture fixture.json
node docs/specs/44-Stem-Engine/harness.mjs --measure lauf.json
```

Die JSON-Namen stehen für lokale Eingaben. `-` liest stattdessen stdin. Die Tests erzeugen alle Fixtures im Speicher.

**H0-Korrekturlauf vom 30.12.2026** · Node 22.23.4 unter Windows. Die Sandbox blockierte den vom Standardbefehl gestarteten Kindprozess mit `spawn EPERM`. Mit `node --experimental-test-isolation=none --test docs/specs/44-Stem-Engine/harness.test.mjs` bestanden alle 24 Tests im selben Prozess, einschließlich der Prüfung der 26 Aufträge und ihrer Dateipfade. Der neue Rust-Test zum Importauslöser ist in H1-01 anzulegen. H0 prüft hier die Aufgabenliste. Keine Produktabnahme.

**Synthetisches Beispiel für SC-H04** · Der erste Befehl wertet die eingebaute Fixture aus, der zweite zeigt die Eingabedaten. Kontrollwerte sind `n=30`, `p95=29`, `max=30` ms. Keine Aufnahme, kein realer Messwert.

```sh
node docs/specs/44-Stem-Engine/harness.mjs --fixture
node --input-type=module -e "import { example } from './docs/specs/44-Stem-Engine/harness.mjs'; console.log(JSON.stringify(example(), null, 2))"
```

- `--fixture` akzeptiert ausschließlich `kind="synthetic"` mit `source="synthetic"` in **jeder** Zeile. Keine Aufnahme-Hashes. Ausgaben und Beispieldaten nie in die Abnahmeablage übernehmen.
- `--measure` verlangt `kind="measurement"`, `captureSha256` des separat archivierten Rohprotokolls und die unten definierte Quelle je Zeile. Die Eingabe stammt aus der Messung. Das Werkzeug prüft Struktur und Herkunftskennzeichen. Die prüfende Person gleicht Hash, Rohdaten, Geräteaufbau, Rechte und tatsächlichen Cachezustand unabhängig ab. JSON allein kann die Herkunft nicht beglaubigen.
- Bericht auf stdout mit Kontext, Typ, Kennzahlen, `violations` und immer `release=false`. Exit 0 bedeutet rechnerisch innerhalb der Grenzen, 1 mindestens eine Grenzüberschreitung und 2 ungültige Eingabe ohne Teilbericht. Keine Dateien oder Netzaufrufe durch die Auswertung außer dem Lesen der angegebenen Eingabe.

## Eingabevertrag

Pro Datei genau ein SC, eine unveränderte Konfiguration, eine Last und ein Modus. Die Felder heißen `kind`, `sc`, `context`, `tracks`, `series`, dazu `repetitions` für Zeit- und Driftreihen, sowie nur bei Messungen `captureSha256`. Keine Zusatzfelder. Hashes sind je 64 kleine Hexzeichen.

- `context` enthält als Text `runId`, `build` (Revision und Release-Build), `os` mit Version, `arch`, `cpu`, `simd`, `gpu`, `driver`, `runtime`, `interface`, `model` mit Version, `weightsSha256` (Hash des fest geordneten Gewichtemanifests), `backend`, `profile` mit Präzision, `corpus` mit Version und `mode` (`prepare`, `on-load` oder `on-demand`). Bei Cache-Wiedergabe Modell aus Paket, bei fehlender Runtime oder GPU ausdrücklich `none`.
- Ganze Zahlen für `cores`, `ramMiB`, `vramMiB` (ggf. 0), `sampleRate` in Hz, `bufferFrames`, `decks` (2 oder 4) und `jobs` (gleichzeitige Jobs, bei Inferenz mindestens 1). Zusätzlich im Rohprotokoll Zeit, Tester, Firmware, Modellparameter, Treiberstände, Aufnahmeweg und Kalibrierung, Ressourcenverlauf und deklarierte Hintergrundlast. Nur pseudonyme IDs verwenden, lokal halten, keine Audioinhalte oder privaten Pfade in Telemetrie.
- `tracks` ordnet eindeutige Titel-IDs einem Tracktyp zu, z. B. `{"t01":"salsa","t02":"rock"}`. Vorab mindestens zwei unterschiedliche Typen festlegen und alle Titel in jeder Gruppe verwenden. Reihenfolge vorab mischen und protokollieren. `repetitions` ist die **vorab** festgelegte Anzahl je Gruppe, mindestens 30. `series` enthält genau die benannten Gruppen als Arrays dieser Länge. Jede Zeile hat `trial` (1 bis N lückenlos in Reihenfolge), `track` (ID), `source` und die unten genannten Werte. Fehlversuche, Timeout, Abbruch oder Aussetzer mitprotokollieren. Eine solche Reihe gilt nicht als bestanden. Keine fehlenden Werte auffüllen, Ausreißer entfernen oder die Sollzahl nachträglich senken.
- Das CLI vergleicht jede JSON-Zahl mit der Dezimaldarstellung des eingelesenen Werts. Gleiche Werte wie `350.0` und `3.5e2` sind zulässig. Bei Präzisionsverlust wie `350.00000000000001` → `350` bricht es mit Exit 2 ohne Bericht ab.
- Numerisch aufsteigend sortieren, p95 nach Nearest Rank mit Rang `ceil(0,95 × N)` ab 1 und Maximum je Metrik und Gruppe ausgeben. Vor Vergleich nicht runden. Cold bedeutet Modell entladen, warm bedeutet Modell geladen, jeweils ohne vorberechnete Daten oder Segmentreste. Cache-hit bedeutet vollständiges validiertes Paket ohne Modellstart. Vor jedem Versuch den Zustand erneut herstellen. Cold separat berichten. Nur Warmwerte gegen die Ziele von SC-H05/06 bewerten.

| SC und Modus | Schlüssel in `series` | Quelle und Messwerte je Zeile | Numerische Grenze |
|---|---|---|---|
| SC-H02 je Modus | `play`, `seek`, `loop`, `tempo`, `keylock` | `impulse` · `vocals`, `drums`, `bass`, `other` als vorzeichenbehaftete ganzzahlige Sampleversätze gegen den kompensierten Referenzimpuls. Schlechtesten Impuls der jeweiligen Fahrt verwenden. | Spannweite einschließlich Referenz 0 maximal 1 Sample |
| SC-H03 Prepare | `cache-hit/mc4000`, `cache-hit/keyboard` | `loopback` · `triggerFrame`, `audibleFrame` ab realem Pad bzw. Taste ohne Controller | p95 ≤50 ms und max ≤100 ms in beiden Gruppen |
| SC-H04 Prepare | `cache-hit` | `monotonic` · `deckReadyMs` und `stemReadyMs` ab demselben Ladebeginn, zusätzliches Delay = max(0, Stem minus Deck) | p95 ≤250 ms, kein Warten auf Stems |
| SC-H05 On Load | `cold`, `warm` | `monotonic` · `durationMs` = 240000, `windowMs` bis zum ersten wirklich nutzbaren Fenster und `completeMs` bis zum vollständigen Ergebnis, jeweils seit Load | warm Fenster p95 ≤2000 ms, kompletter Titel ≤60000 ms |
| SC-H06 On Demand | `cold`, `warm` | `loopback` · `triggerFrame`, `audibleFrame`, `processingMs` inklusive Decode, Inferenz und Übergabe, `audioMs` neu abspielbare Nutzdauer ohne doppelte Überlappung | warm p95 ≤1000 ms, max ≤2000 ms und RTF = processingMs / audioMs durchgängig ≤0,8 |

Bei Messungen für SC-H05/06 enthält jede Zeile zusätzlich den beobachteten Startzustand. `cacheHit` muss false sein, `modelLoaded` bei cold false und bei warm true. SC-H06 erfordert außerdem `playing=true`. Jede Messung erfordert eine konkrete Modellangabe. Bei Prepare gilt das Modell aus dem Paket auch bei `runtime="none"`. Bei On Load und On Demand müssen auch `runtime` und `backend` schon beim Kaltstart konkret benannt sein. Die Kennung `fixture` für Lauf oder Korpus bleibt Testdaten vorbehalten.

Für SC-H03/06 Schaltkontakt und tatsächlichen analogen Ausgang auf derselben kalibrierten Aufnahmeuhr erfassen. `sampleRate` gilt für diese Framezählung und den getesteten Ausgang. Messweg und Auflösung protokollieren. Wiederholbar markierte aktive Passage und unveränderte Kontrollwiedergabe ausrichten. Als Beginn der Änderung die erste Abweichung über der vorab fixierten Rauschgrenze verwenden, die mindestens 1 ms anhält. Abweichung und Hörbarkeit an der Aufnahme gegenprüfen. Latenz in ms = `1000 × (audibleFrame − triggerFrame) / sampleRate`. Kein Abzug der Gerätelatenz. UI-, MIDI- und Renderzeit allein sind unzulässig. Für SC-H06 am spielenden Deck zusätzlich Original bis zur Übernahme, korrekte Position nach Sprung sowie RTF über fortlaufende Fenster unter Last prüfen.

## H2-07 · Offline-Auftritt und Dauerlauf (SC-H07)

**Abnahme offen.** Zuerst am Intel MacBook Pro 2014 macOS-Version mit dem Mindestziel des tatsächlichen Builds abgleichen. Eine inkompatible Version als Blockade protokollieren. Auf Windows vorbereiten, Original- und Paket-Hashes sichern, verschieben und auf dem Mac ohne Netz und ohne Inferenz-Runtime importieren. Auch ein absichtlich beschädigtes Paket und ein geändertes Original prüfen. SC-H04 und SC-H03 wie oben aufnehmen. C/D spielen in der Vier-Deck-Last das reguläre Programm, A/B nutzen die vorbereiteten Stems. Keine Aussage über vier parallel editierbare Stem-Decks.

Vor physischer Tastenbelegung den MIDI-Mitschnitt mit Firmware, Kanälen, Note On/Off, Velocity 0/1/127, Shift und Moduswechsel archivieren. Über `MC` im jeweiligen Deck die Stem-Bank wählen, Pads 1–4 für Vocals, Drums, Bass, Other einzeln und beidseitig testen. Shift darf keine andere Bank auslösen. Solo über die Oberfläche prüfen. LED für Bereitschaft, Mute, Solo und Analyse am Gerät abgleichen. Bei gehaltenem Pad Modus wechseln, trennen und wieder verbinden. Rückkehr zu Hot Cue/Sampler, keine Fehlauslösung, PFL isoliert am Kopfhörer und PA ohne Leck prüfen. Dieselben Umschaltungen ohne Controller messen.

Pro Last und Modus eine eigene Datei für `--measure`, ohne `repetitions`. `series` hat genau drei Felder.

- `run` ist `baseline` mit mindestens 60 vollständigen Minuten oder `performance` für einen zusätzlichen Lauf mit mindestens 240. Lauf-IDs, Aufnahme und Rohprotokoll getrennt halten. Für Prepare ohne KI darf `context.jobs` null sein. Als Hintergrundlast z. B. Bibliotheksanalyse einsetzen.
- `minutes` enthält lückenlos je 60 Sekunden auf der gemeinsamen Audiozeitachse eine Zeile. `source="playback"`, `firstFrame` ab 0, `playingFrames` tatsächlich gleichzeitig gespielte Frames aller geforderten Decks (pro Minute 0 bis 60 × Rate, einmal gezählt), `decks` als Titel-IDs A/B bzw. A/B/C/D beim ersten gemeinsamen Frame der Minute (bei Leerlauf zuletzt geladene Titel). Zusätzlich Spitzenwerte `cpuPercent` (gesamtes System, 0–100), `ramMiB` und `vramMiB` (0 ohne separaten Speicher). Ganze Anzahlen `pads`, `loops`, `seeks`, `backgroundJobs` (aktive Hintergrundjobs), `underruns`, `dropouts`, `clipping` und `wrongDeck`. Keine ausgelassenen Zähler. Zum Titelwechsel Deck pausieren und die Pause von der gemeinsamen Spielzeit abziehen. Volle Minuten anhängen, bis die Summe der gemeinsam gespielten Frames mindestens 60 bzw. 240 Minuten entspricht. Auch während der Wechsel alle Callbacks und Fehler erfassen. Nur Aktionen und Jobs unter gemeinsamer Wiedergabelast zählen. Mindestens zwei aktive Minuten je Aktivität und zwei beobachtete Titelwechsel zwischen aktiven Minuten. Alle Wechsel und die tatsächliche parallele Last zusätzlich im Rohprotokoll nachvollziehen.
- `callbackNs` ist das nach Dauer streng aufsteigende Histogramm des ganzen Laufs als Paare `[Dauer in ns, Häufigkeit]` mit positiven ganzen Werten. Ungebinnte Einzeldauern aus dem Rohprotokoll zählen. Feste Puffergröße vorausgesetzt. Frame 0 fällt auf den ersten Frame eines Callbacks. Jeden Callback mit Start im Messintervall genau einmal zählen, auch den letzten über das Ende hinaus. Anzahl = Gesamtframes / Puffergröße (Quotient aufrunden). Nearest Rank über alle Aufrufe, Fristvergleich vor Rundung. Bereits eine Fristverletzung oder ein Audiofehler wird ausgewiesen.

Die Prüfung kontrolliert die exportierten Daten. Durchgehende reale Spielzeit, Aufnahmeuhr, Last, analoge Ausgänge und Zuordnung am Gerät separat abgleichen. Simulationen, einzelne Routing-Tests und ein bestandener Prepare-Lauf erteilen keine Freigabe für andere Kombinationen.

## SC-H11 · Referenzen und Hörtest

1. **Korpus vor Auswahl des Profils einfrieren.** Mindestens zwölf unterschiedliche rechtmäßig verfügbare Mehrspuraufnahmen oder eigene Mixe, je mindestens zwei Merengue, Bachata, Salsa, Reggaetón, Pop und Rock. Typcodes `merengue`, `bachata`, `salsa`, `reggaeton`, `pop`, `rock`. Trockene und verhallte Stimmen, verschiedene Tempi, dichte Percussion, Bässe und ruhige Passagen abdecken. Kein Tuning auf der Abnahmemenge. Ohne Rechtebeleg kein Eintrag.
2. **Lokales Manifest.** Je ID Nutzungsbeleg, Herkunft, Version, Genre, Tempo, Gesang/Hall, Rate, Kanäle, Frames, Ausrichtungsdelay, Hash der vier zugeordneten Referenzspuren und ihrer unverzerrten linearen Summe dokumentieren. Alle Rollen im Titel aktiv. Hörstellen mit Transienten, Pausen und tatsächlichen Segmentgrenzen vorab markieren. Offline, On Load und Live auf denselben Titeln mit eigenem Modell-, Parameter- und Buildstand auswerten. Live am laufenden Deck ohne Cache inklusive Fensterrändern erfassen.
3. **Objektive Baseline.** Ganze Spur auf derselben Zeitachse auswerten. Nur deklarierten Systemversatz kompensieren. Kein nachträgliches Optimieren pro Stem. Je Kanal DC abziehen, L/R aneinanderhängen. Für Referenz `s` und Schätzung `x` in Float64 berechnen. `p = s × dot(x,s)/dot(s,s)`, `SI-SDR = 10 log10(dot(p,p)/dot(x-p,x-p))` in dB. Zweimal rechnen, für den getrennten Stem und für den unveränderten Summenmix gegen dieselbe Einzelspur. Stille Referenz, nicht endliche Scores oder fehlende Frames machen den Vergleich ungültig. Auswerteskript mit Version und Eingabehashes archivieren.
4. **Übergabe.** Für SC-H11 entfällt `repetitions`. `series.reference` ist ein Objekt mit genau einer Zeile pro ID aus `tracks`. Je Zeile `source="reference"` bei Messung sowie `vocals`, `drums`, `bass`, `other`, jeweils ein Objekt mit `estimateDb` und `mixDb`. Gewinn je Titel = Schätzung minus Mix. Ungewichteter Median je Stem, bei gerader Zahl Mittel der beiden mittleren Werte. Die [verbindlichen Grenzen](ADR.md#sc-h11--verbindliche-qualitätsgrenze) gelten getrennt für jede Rolle. Der Code wertet die Scores aus, eine eigenständige Prüfung der Referenzen bleibt erforderlich.
5. **Hörtest.** Drei unabhängige Personen vergleichen anonymisiert Referenz und Kandidat im Solo sowie im Mix mit stummgeschalteter Zielspur. Reihenfolge pro Person und Titel randomisieren, Seed und Auflösung getrennt ablegen. Identische Ausschnitte, gleiche Kette, per konstantem Gain auf höchstens 0,2 LU Differenz nach BS.1770 angleichen, keine Dynamikbearbeitung oder Übersteuerung. Bleed, Transienten, Bass, Groove, Vocal-Klarheit und Chunk-Grenzen einzeln von 1 (unbrauchbar) über 3 (einsetzbar) bis 5 (transparent) bewerten. Titel, Stelle, Rolle, Profil, Pegel, Bewertung und Artefakt je Person festhalten. Je Titel und Merkmal ist der Median der drei Bewertungen mindestens 3 erforderlich. Eine 1 löst eine dokumentierte Gegenprobe aus. Bestätigte Unbrauchbarkeit oder offener Widerspruch sperrt das Profil. Kein automatischer Hörentscheid.

## Weitere Pflichtnachweise

| SC | Gesondertes Rohprotokoll |
|---|---|
| SC-H01 / SC-H12 | ≥20 lokale Titel, Fortschritt, Cancel und Reopen ohne Inferenz. Originalhash vor/nach, Pins, LRU, Budget, Dubletten, Umzug, geänderte/fehlende Dateien, kaputter Export, Speicher voll und Prozess-/Stromabbruch. Null Originalverlust oder falsches Ready. |
| SC-H07 | Je Modus und unterstützter 2-/4-Deck-Kombination mindestens 60 min echte Wiedergabe, Auftrittsprofil zusätzlich 4 h. Track-, Pad-, Loop- und Seek-Wechsel mit Hintergrundjobs. CPU/RAM/VRAM, Callback-Zeiten (p95/max), Frist `1000 × bufferFrames / sampleRate` ms und Fristverletzungen erfassen. Null Underruns, Dropouts, Clipping oder falsche Decks. |
| SC-H08 / SC-H09 | Windows → Intel 2014 zuerst, Windows ↔ Linux/macOS, mindestens ein unterstützter Apple-Silicon-Test. Offline ohne KI-Backend importieren und spielen. Reale MC4000-Pads 1–4 beidseitig, Solo/Mute, Shift, Rückkehr, LED, Hotplug, PFL, PA und Kopfhörer. Zweites MIDI-Profil gesondert. |
| SC-H10 | Probe negativ, fehlendes Modell, OOM, Jobabbruch, Suspend, Gerätewechsel, Ressourcenabfall, wechselnde Modi und Override versuchen. Original hörbar ohne Sprung, korrekter Grund, kein nachträglicher Befehl. |
| SC-H13 / SC-H14 | Rechte je Komponente, reproduzierbares Paket und Offline-Installation, keine unerwartete Übertragung. CI und native Smoke-Tests einschließlich Library, Prepare, Auto Play, Grid, Hot Cues, Crossfader, Mixer, Controller und normaler Wiedergabe. Bestehende Specs separat bilanzieren. |

## H1-09 · Nachweise für ein Prepare-Profil prüfen

```sh
node docs/specs/44-Stem-Engine/harness.mjs --prepare-review prepare.json
```

Der Befehl prüft einen lokalen Index der Nachweise zu **einem** Lauf. Lizenztexte, Audiodateien, personenbezogene Daten und die Auflösung des Blindtests bleiben außerhalb des Repositorys. Die prüfende Person gleicht die Originalbelege und deren Hashes ab. Das Werkzeug liest nur den Index. Es nimmt keine rechtliche Bewertung vor und schaltet keine Inferenz frei. Bei fehlenden, widersprüchlichen oder unbestätigten Originalbelegen bleibt die Freigabe offen.

Die Eingabe enthält genau `version: 1`, `measurement` und `evidence`. Unter `measurement` steht ein vollständiger SC-H11-Messlauf nach obigem Vertrag. Er muss das Prepare-Profil mit tatsächlichem Backend, Runtime und mindestens einem Job beschreiben. Jede Variante von Modell, Gewichten, Parametern, Präzision und Build muss in der Laufbeschreibung eindeutig identifizierbar sein. Bei Änderungen neu messen.

| Feld in `evidence` | Inhalt |
|---|---|
| `measurementSha256` | SHA-256 über die UTF-8-Bytes von `JSON.stringify(measurement)` ohne Einrückung oder Zeilenende. Die Reihenfolge der Eigenschaften ist Teil dieser Bindung. |
| `components` | Je ein Rechtevermerk für `weights`, `runtime`, `decoder`, `application`. Beim Backend alle vier Graphen und ihre Herkunft einzeln im zugrunde liegenden Prüfbeleg führen. |
| `panel` | Drei verschiedene pseudonyme IDs aus Kleinbuchstaben, Ziffern, Bindestrich und Unterstrich. |
| `seedSha256`, `keySha256` | Getrennt archivierte Randomisierung und Auflösung, jeweils über ihren eigenen Hash referenziert. |
| `protocolSha256` | Hash des archivierten Protokolls einschließlich Korpusmanifest, Bewertungsanleitung, Auswerteskript mit Version, Kalibrierung, Signalweg und Modellparametern. |
| `recordings` | Genau eine Zuordnung je Titel-ID aus dem Messlauf. |

Ein Rechtevermerk enthält die pseudonyme Prüfer-ID `reviewer`, das Prüfdatum `date` im Format YYYY-MM-DD, den Umfang `scope="local-prepare"`, den SHA-256 des Belegs `evidenceSha256` und das dokumentierte Ergebnis `allowed` als booleschen Wert. Das deckt keine Weitergabe ab.

Pro Aufnahme die Felder `rights` (Rechtevermerk), `genre` (wie im Messlauf), `mixSha256` (eindeutig pro Titel), `references` (je ein Hash für `vocals`, `drums`, `bass`, `other`) und `listening` angeben. Der vollständige Satz aus vier Referenzhashes darf auch bei vertauschten Rollen nur einmal im Korpus vorkommen. In `listening` gibt es pro Panel-ID genau einen Eintrag.

- `blind`, `randomized`, `unclipped` und `gainOnly` bestätigen jeweils mit `true` den entsprechenden Prüfpunkt. `notesSha256` verweist auf das vollständige Protokoll mit Stellen, Rollen, Pegeln und Artefakten.
- `roles` enthält für alle vier Rollen den Startframe `frame` sowie die vorzeichenbehaftete LU-Differenz im Solo `soloLU` und im Mix ohne Zielspur `mutedLU`. Maximal 0,2 LU Betrag pro Vergleich.
- `scores` enthält je eine ganzzahlige Bewertung von 1 bis 5 für `bleed`, `transients`, `bass`, `groove`, `vocals`, `boundaries`. Je Merkmal und Titel zählt der Median der drei Personen.
- `verdict` ist `usable`, `open` oder `unusable`. Nur `usable` besteht die Vorprüfung. `recheckSha256` ist ohne Gegenprobe `null`. Jede 1 verlangt den Hash der dokumentierten Gegenprobe.

Exit 2 bezeichnet einen unvollständigen oder ungültigen Index. Exit 1 meldet fachliche Einwände oder Grenzverletzungen. Exit 0 erlaubt die manuelle Prüfung der Belege. Der Bericht enthält den Hash von `JSON.stringify(evidence)`, `requiresManualReview=true` und immer `release=false`. Synthetische Daten aus den Tests dürfen nie als Messung eingereicht werden.

## H3-03 · On Load separat prüfen

```sh
node docs/specs/44-Stem-Engine/harness.mjs --on-load-review on-load.json
```

Der lokale Prüfindex fasst vier Nachweise für genau eine Geräte- und Lastkonfiguration zusammen. Version 1 enthält die folgenden Pflichtfelder und für ein Auftrittsprofil zusätzlich den gesonderten Dauerlauf.

| Feld | Erforderlicher Inhalt |
|---|---|
| `version` | Ganzzahl 1 |
| `deviceKey` | Vollständiger SHA-256-Schlüssel der Geräteprobe als 64 kleine Hexzeichen |
| `quality` | Aufbau wie unter H1-09 mit eigenem On-Load-Lauf, vier getrennten SI-SDR-Reihen und blindem, pegelgleichem Hörtest. Für alle Komponenten und Aufnahmen gilt der eigene Nutzungsumfang `local-on-load`. |
| `latency` | SC-H05 als Messung mit getrennten Kalt- und Warmläufen ohne Cache. Ab dem Ladebefehl bis zum ersten bedienbaren synchronen Fenster messen. Eine fertige Datei oder die erste vom Worker gemeldete Seite genügt dafür nicht. |
| `soak` | SC-H07 als mindestens einstündiger Basistest der tatsächlich laufenden Konfiguration. |
| `faults` | Einzelnachweise zu SC-H10 gemäß nächstem Absatz |

Das zusätzliche Feld `performance` enthält für ein Auftrittsprofil den vierstündigen SC-H07-Lauf. Dieser braucht eine eigene Kennung und Aufnahme. Er ersetzt den Basistest nicht. Fehlt der zusätzliche Lauf, bleibt das Auftrittsprofil offen.

Alle Messungen enthalten im `context` den vollständigen `deviceKey`, `mode` gleich `on-load` und `jobs` gleich 1. Außer Laufkennung und Korpus müssen alle Kontextfelder identisch sein. Getrennte Laufkennungen und eigene Rohdaten-Hashes verwenden. Auch bei einer manuellen Wahl des Modus gelten dieselben Grenzen. Der Kaltstart fließt nicht in das warme p95 ein.

Unter `faults` je einen Datensatz für `outOfMemory`, `workerFailure`, `suspend`, `deviceChange`, `underrun`, `modeChange`, `overload`, `seek` und `unload` erfassen. Jeder enthält den `deviceKey`, einen eigenen `traceSha256` und die Wahrheitswerte `originalAvailable`, `reasonShown`, `noLateAction` und `noAutomaticRetry`. Bei `unload` gelten die Aussagen zur Verfügbarkeit für das weiterlaufende Deck und die ordnungsgemäße Stille des entladenen Decks. Bei `overload` zusätzlich `batchPausedFirst` und `throttledOrAborted` prüfen. Der Zeitverlauf muss zeigen, dass nach dem Pausieren die Trennung gedrosselt oder abgebrochen wurde.

Unter `faults` zusätzlich `negativeProbe`, `missingBackend`, `missingModel`, `failedBenchmark` und `overrideAttempt` mit denselben Grundfeldern und `inferencePrevented` erfassen. Für diese Negativtests die Ausgangskonfiguration über den Geräteschlüssel binden und den gezielt hergestellten Fehler im Trace festhalten. Der Versuch einer manuellen Wahl oder eines Deck-Overrides muss bei gesperrtem Profil ohne Modellberechnung bleiben. Ein falscher Wert verletzt das Kriterium. Messungen und Traces mit dem tatsächlich getesteten Build und der Hardware abgleichen.

Der Bericht liefert den Hash `dossierSha256` über `JSON.stringify` der vollständigen Eingabe in UTF-8. Die technische Prüfung bestätigt weder die Echtheit der Messungen noch Nutzungsrechte. Auch ohne Grenzwertverletzung bleibt `release` falsch. Vor einer Freigabe müssen die Originalbelege, die Eignung des Ausgabewegs, die Rechte und der Hörtest von Menschen geprüft werden. Der Lauf erzeugt keinen Geräteeintrag.

### H4-03 · On Demand auf dem spielenden Deck

```sh
node docs/specs/44-Stem-Engine/harness.mjs --on-demand-review live.json
```

Der lokale Index verwendet die Felder aus H3-03. Für dieses Profil gelten `mode` gleich `on-demand`, `profile` gleich `demand-cpu-f32-v1`, genau ein Rechenauftrag und `local-on-demand` für alle Rechte. Jede Kombination aus Gerät, Ausgang, Puffer, Build und zwei oder vier Decks braucht eigene Belege. SC-H11 und die unabhängigen Hörbewertungen müssen aus dieser Segmentverarbeitung stammen.

Unter `latency` gehört SC-H06 anstelle von SC-H05. Mindestens 30 Kaltstarts und 30 Warmstarts ohne Cache auf laufenden Decks mit mindestens zwei Tracktypen messen. Zuerst den unveränderten Originalton prüfen. Ab dem Pad-Befehl bis zur ersten hörbaren, synchronen Änderung am Ausgang mit Loopback messen. Warm gelten p95 ≤ 1 s, Maximum ≤ 2 s und RTF ≤ 0,8. Die reale Phase, Cachefreiheit und hörbare Wirkung sind anhand der Rohdaten zu prüfen. Das Aufwärmen darf weder den gemessenen Titel vorbereiten noch sein Segment vorab berechnen.

Das zusätzliche Objekt `sustained` braucht `deviceKey`, eine eigene `traceSha256`, `rate` 44100, `channels` 2, `decks` wie im Kontext und ein Array `segments` aus mindestens 30 lückenlosen vollen Schritten. Das Ausgangsgerät kann eine andere Rate verwenden. Pro Schritt gelten folgende Felder.

| Feld | Inhalt |
|---|---|
| `startFrame`, `frames` | Absolute Quellposition auf einer Seitengrenze und exakt 442368 neue Frames. Die Überlappung zählt nur einmal. |
| `processingNs` | Positive ganzzahlige Nanosekunden einschließlich des Dekodieranteils, der Inferenz und der Übergabe an den Leser. Die anteilige Dekodierzeit am bereits dekodierten Deck separat messen und im Trace ausweisen. |
| `playing`, `modelLoaded`, `includesDecode`, `includesHandoff`, `synchronous` | Jeweils wahr. Am Ausgang die zeitliche Übereinstimmung auch über die Übergänge belegen. |
| `cacheHit` | Falsch |

Jeder Schritt muss RTF ≤ 0,8 erreichen. Unter `faults` zusätzlich die Fälle `loop`, `cancel`, `eof`, `latePad` und `unsupportedClock` belegen. Beim letzten Fall ist auch `inferencePrevented` erforderlich. Für einen Auftritt ist der vierstündige Zusatzlauf weiterhin erforderlich. Das Werkzeug prüft Struktur und Grenzwerte. Es erteilt keine Freigabe und enthält keine physische Messung.

## H5-01 · Wiederanlauf und Offline-Transfer

Der Test `m06_stem_import_offline_rolls_back_then_reopens_by_target_identity` erzeugt zwei konstante Mono-WAVs mit je 8000 Samples bei 8000 Hz in PCM16. Die Sollwerte sind SHA-256 über die vollständige Datei einschließlich RIFF-Header. Der Test vergleicht sie mit den Einträgen des exportierten Sets. Die künstlichen Stem-Pakete prüfen nur die Übertragung.

| Original | SHA-256 |
|---|---|
| First, Samplewert 3 | `77de9ea9be7ff1c675ef66196748d845c74ea46f40e7e875ac60c0c383af59b5` |
| Second, Samplewert 9 | `a716ea11732b84171186988b8eeac2cee31ec423e67c91bfa73fd62e204dd7af` |

Der Test begrenzt die SQLite-Seitenzahl einer isolierten Verbindung und löst beim Schreiben des Index einen Speicherfehler aus. Ein eigener Prozess endet zusätzlich ohne Aufräumen während der Veröffentlichung. Beim Neustart dürfen keine unvollständigen Pakete sichtbar sein. Nach einer erfolgreichen Übertragung wird die Datenbank auf den Tabellenstand 50 ohne Seitenindex zurückgesetzt. Die Migration muss die Bindung erhalten, den Index aus dem Paket wieder aufbauen und eine später um ein Byte veränderte Originaldatei abweisen. Der Test für Version 49 und den gepackten v3-Altcache heißt `prep_queue_order_filter_relocation_binds_stems_by_id_across_restart`.

| Richtung | Physische Abnahme |
|---|---|
| Windows → Intel MacBook Pro 2014 | Offen. Zuerst OS und Startfähigkeit klären. |
| Intel-Mac → Windows | Offen |
| Windows → Apple Silicon | Offen |
| Apple Silicon → Windows | Offen |
| Windows → Linux | Offen |
| Linux → Windows | Offen |

Je Richtung dasselbe exportierte Verzeichnis offline auf das andere Gerät übertragen. Vor dem Export und nach dem Import die tatsächlichen Original-Hashes, die vier Nutzdaten-Hashes und den Manifest-Hash im lokalen Prüfbericht festhalten. Zusätzlich Build, Architektur, OS, Datenträger, Dateisystem und Netzwerkzustand protokollieren. Mit verschobenem Original und Duplikat erneut öffnen und ohne Modell abspielen. An getrennten Kopien Original und Paket beschädigen und die Ablehnung prüfen. Einen realen Stromausfall und Schreibfehler am vollen Datenträger nur auf einem entbehrlichen Testmedium erproben. SQLite-Seitenlimit und Prozessende decken diese beiden Ausfälle nicht vollständig ab.

## H5-03 · Physische Abnahme je Kombination

```sh
node docs/specs/44-Stem-Engine/harness.mjs --hardware-review geraet.json
```

Je Zeile, konkretem Gerät, Ausgang, Puffer, Treiber und Build eine eigene Datei führen. Bei geändertem Gerät oder Setup die Messungen wiederholen. Die Auftrittsprüfung verlangt **beide** Läufe mit mindestens einer bzw. vier Stunden tatsächlicher Wiedergabe. Die Tabelle enthält den Stand vor der manuellen Abnahme.

| Modus | Last | Basismessung | Auftritt | Controller, PA und Kopfhörer |
|---|---|---|---|---|
| Prepare, zuerst Intel 2014 | 2 Decks | offen | offen | offen |
| Prepare | 4 Decks | offen | offen | offen |
| On Load | 2 Decks | gesperrt | gesperrt | offen |
| On Load | 4 Decks | gesperrt | gesperrt | offen |
| On Demand | 2 Decks | gesperrt | gesperrt | offen |
| On Demand | 4 Decks | gesperrt | gesperrt | offen |

### Eingabe

- Das Objekt enthält genau `version` 1, `mode` aus `prepare`, `on-load`, `on-demand`, `purpose` aus `baseline` oder `performance`, `dossier`, `transport` und `physical`. Unter `transport` gehört eine SC-H02-Messung am Zielgerät mit allen fünf Transportfällen.
- Bei Prepare enthält `dossier` das vollständige H1-09-Dossier unter `quality`, SC-H03 unter `pad`, SC-H04 unter `load` und SC-H07 unter `soak`. Der Produzent darf abweichen. Modell, Gewichte und Qualitätsprofil müssen übereinstimmen. Am Player sind `jobs` gleich 0 und `backend` und `runtime` gleich `none`. Die Hintergrundlast für SC-H07 kommt dort aus anderen Aufgaben. Denon und Tastatur müssen getrennt die Grenzwerte von SC-H03 einhalten.
- Für On Load und On Demand das jeweilige H3-03- bzw. H4-03-Dossier einsetzen. Für alle drei Modi bei `purpose` gleich `performance` zusätzlich eine eigene SC-H07-Auftrittsmessung unter `dossier.performance` erfassen. Jedes Messergebnis braucht eine eigene Lauf-ID und einen eigenen Hash der Rohdaten. Am Player müssen alle Kontextfelder bis auf `runId` und `corpus` übereinstimmen.
- `physical` enthält `bindingSha256`, `controller` gleich `Denon DN-MC4000`, die gemessene `firmware`, den Namen des zweiten MIDI-Profils unter `secondProfile` und die folgenden sechs Objekte. Für die Bindung SHA-256 der UTF-8-Bytes von `JSON.stringify([mode, purpose, dossier, transport])` in genau dieser Reihenfolge verwenden. Die Rohdaten der einzelnen Prüfungen lokal unter ihrem eigenen `traceSha256` archivieren. Der Index enthält keine Aufnahmen, Musikdateien oder Zugangsdaten.

### Physischer Ablauf

Jede Prüfzeile enthält neben ihrem jeweils eigenen `traceSha256` genau die genannten booleschen Ergebnisse. Ein nicht bestandener Versuch bekommt `false`. Fehlende Versuche offen lassen. Unter `pads` sind es acht Zeilen. Die übrigen Objekte sind jeweils eine Zeile.

| Objekt | Vor Ort prüfen | Ergebnisfelder |
|---|---|---|
| `pads.A` und `pads.B` je `vocals`, `drums`, `bass`, `other` | Pads 1–4 in dieser Reihenfolge. Mute, Solo über die Bedienoberfläche, Loslassen, LEDs und unbeeinflusstes Gegendeck getrennt beobachten. | `correctPad mute solo release led otherDeckUnchanged` |
| `routing` | PFL je Deck über Kopfhörer und getrennt davon Master über PA hören. Auf Übersprechen prüfen. Zurück zum Original. | `pflA pflB headphones master pa noCueLeak originalRestored` |
| `switching` | Modus über die UI wechseln, Shift und gehaltene Pads testen. Gerät trennen, wieder anschließen und vorherige Bank aufrufen. | `mode shift noHotCue noSampler hotplug bankRestored noStuckPad` |
| `generic` | Zweites MIDI-Profil mit Learn, Mute und Solo prüfen. Vorhandene Zuweisungen kontrollieren. | `learn mute solo noCollision` |
| `playback` | Ohne Fehler am Audioausgang mit einem Vergleichslauf ohne Stems prüfen, dass Play sofort startet. Bei noch fehlenden Stems muss bis zur Bereitschaft das Original laufen. Den Play-Befehl, den ersten Ausgangsframe und den Übergang aufzeichnen. Eine kleine Differenz zwischen Deck- und Stem-Bereitschaft reicht nicht. | `playWithoutWaiting originalUntilReady noDropout` |
| `fallback` | Fehler unter Wiedergabe auslösen. Original, Meldung, keine verspätete Aktion und keine erzwungene Inferenz prüfen. | `originalContinuous reasonShown noLateAction noForcedInference` |
| zusätzlich in `fallback` bei Prepare | Netzwerk trennen, ohne Modell starten, fehlendes und beschädigtes Paket sowie verändertes Original und Override prüfen. | `networkDisconnected noModelStart missingPackage damagedPackage changedOriginal overrideDenied` |

Status 2 zeigt eine unvollständige oder inkonsistente Eingabe an. Status 1 nennt verletzte Kriterien. Status 0 erlaubt die manuelle Sichtung. Prüfer müssen die Datei-Hashes nachrechnen, Gerätebindung, tatsächliche Last und Aufnahmen kontrollieren sowie Rechte, Hörqualität und alle gesonderten Abnahmen verifizieren. Das Werkzeug prüft die Angaben im Index und hält `release` immer auf `false`. Es kann weder echte Geräte erkennen noch die Echtheit der Messungen oder die physische Trennung der Ausgänge aus den Angaben ableiten.
