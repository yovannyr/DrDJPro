# Spec 44 · Implementierungsbericht

Implementierungsstand 31.12.2026 · Manuelle Teilabnahme ergänzt am 02.01.2027 · [Code bis H5-04a](https://github.com/yovannyr/DrDJPro/tree/09314bc35dedd355d65ea7d654a58f3ab5ba1882) · [Testgruppen und übersprungene Tests](TESTERGEBNISSE.json) · [GitHub-Commits](#github-commits)

Der isolierte Branch enthält die Code- und Testarbeiten von H1-03 bis H5-04a. **H4 ist nicht abgenommen. Live-Stems bleiben offen und gesperrt.** Auch die abschließende Produktabnahme H5 steht aus. Neun der 14 Kriterien sind teilweise belegt. Bei fünf fehlt die eigentliche Zielmessung. Für keinen Live-Modus liegt eine Hardwarefreigabe vor.

## Manuelle Teilabnahme unter Windows am 1. und 2. Januar 2027

Die Rückmeldungen stammen vom Anwender am DN-MC4000 mit einem lokalen Entwicklungsbuild der Version 0.5.0. Die Tests begannen mit vorbereiteten Testdateien. Für die spätere Hörprobe lief der Build [3587a76](https://github.com/yovannyr/DrDJPro/commit/3587a765ff1ee488e6e31f266e6e2d6c012b59c7). Die Abnahme des installierten Releases auf den Zielgeräten steht aus. Die Kriterien und automatisierten Ergebnisse unten beschreiben den früheren Stand vom 31.12.2026.

| Bereich | Beobachtung |
| --- | --- |
| Decks und MC4000 | Einzelne und alle Spuren stumm, fortlaufender Transport, unabhängige Decks, acht Pads und LED-Rückmeldung über Controller und Tastatur bestätigt. SHIFT, Bankwechsel und Rückkehr in den Stem-Modus erhielten den Zustand. |
| Transport und Mischung | Positionssprünge, Loop, Reloop, Tempo mit und ohne Keylock, Kanal- und Crossfader ohne gemeldete Aussetzer. Umschaltungen, Pegel, Mehrfach-Solo, Delay, Reverb und Preset-Wiederherstellung funktionierten. |
| Cache und Warteschlange | Bei fünf markierten Titeln drei Treffer und zwei erwartete Fehler ohne Extraktionsbackend. Die Wiedergabe blieb verfügbar. Aktives Paket beim Bereinigen erhalten, ungeschütztes Paket entfernt und separat wiederhergestellt. Nach Umbenennen und Verschieben wurde der unveränderte Inhalt erkannt. |
| Neustart und Rückfall | Modus und Preset blieben erhalten. Ohne passendes Paket spielte das Original. On Load und Live blieben gesperrt. WAV-Export und Ablehnung eines bereits vorhandenen Zielordners wurden beobachtet. |
| Kopfhörer | Bei einem Stereoausgang blieb der Master beim Stem-Cue-Versuch unverändert. Das getrennte Vorhören auf einem zweiten Ausgang ist offen. |

### Hörprobe mit einer lokalen AAC-Datei im M4A-Container

Für diese einzelne Aufnahme wurden vier Stems mit einem separaten Offline-Worker erzeugt. Die Modellgewichte, die Runtime und der Worker sind kein Bestandteil der Installer. Die Aufnahme und die Stems verbleiben lokal. Die Bewertung ist subjektiv und gilt für diese eine Aufnahme.

- Gesang fast vollständig entfernt, Instrumente blieben erhalten. Isolierter Gesang mit Chor, Percussion, Bass und übrige Instrumente erhielten jeweils 8/10.
- Beim Wechsel zwischen Original und unveränderter Mischung war kein Unterschied hörbar (10/10). Bei neutraler Mischung kann der Renderer den Originalpfad verwenden. Dieser Vergleich belegt für sich keine perfekte Rekonstruktion.
- Drei Durchgänge mit wechselnden Pad-Kombinationen und synchronen LEDs erhielten 10/10. Keine hörbaren Aussetzer oder Knackser gemeldet. Die erweiterte Keylock-Hörprobe mit diesem Titel wurde vor Durchführung beendet.

### Bekannte Grenzen für 0.6.0

- **AAC-Timing.** Beim Testtitel übersprang FFmpeg 1.600 Anfangsframes pro Kanal, die der Deck-Decoder ausgab. Das entspricht 36,3 ms bei 44,1 kHz. Die Deck-Prüfung wies das Paket trotz erfolgreicher Dateiprüfung als „Not prepared“ zurück. Ein einmaliger, auf diese Aufnahme begrenzter Lauf mit `-ignore_editlist 1` lieferte 17.002.496 Frames je Stereospur und die Deck-Anzeige „Ready“. Die allgemeine Decoder-Abstimmung und die präzisere Fehlermeldung sind offen. Die Option ist keine allgemeine Empfehlung für andere Dateien.
- **DENON-01.** Der Ausgabetakt blieb während der Abnahme zeitweise stehen. Der Entwicklungsbranch enthält eine Überwachung und einen begrenzten Wiederanlauf. Die spätere erfolgreiche Hörprobe ersetzt keinen reproduzierten Ausfall mit kontrollierter Wiederherstellung. Ein Langzeittest mit Gerätewechsel, getrenntem Vorhören und Pegelmessung bleibt offen.
- **Freigaben.** Intel-MacBook Pro 2014, weitere Hardware und Audiotreiber, Modell- und Vertriebsrechte, repräsentativer Musikkorpus sowie Latenz-, Last- und Dauertests bleiben offen. Es gibt keine Freigabe für Live-Inferenz.

## Was sich heute einsetzen lässt

Der Desktop-Build liest vorberechnete Stems ohne Modell und ohne Online-Dienst. Er benötigt das unveränderte Original und das dazugehörige geprüfte Paket. Deck A und B haben je vier steuerbare Spuren. Bei vier Decks spielen C und D weiterhin reguläres Audio. Die [Bedienung](../../handbuch/08-audio-und-controller.md#vorbereitete-stems-auf-deck-a-und-b-steuern), der [Transfer](../../handbuch/07-setplanung.md#ein-set-auf-einen-anderen-rechner-mitnehmen) und die [Vorbereitung](../../handbuch/06-vorbereitung.md) sind beschrieben.

**Keine Freigabe für einen Auftritt oder für Live-Inferenz.** Für einen DJ ohne vorhandene Pakete fehlt noch die Freigabe für die lokale Trennung mit dem Modell. Die Anwendung liefert weder Gewichte noch ONNX Runtime aus. Für lokale Trennung sind ein passend freigegebener ML-Build, die exakt geprüfte Installation und je nach Pfad FFmpeg nötig. Der vorhandene CPU-Kandidat ist auf Windows x64 beschränkt. Ein manueller Moduswechsel ersetzt keine Freigabe.

**Intel MacBook Pro 13 Zoll Mitte 2014 zuerst.** Der aktuelle Installer verlangt macOS 14. Eine passende Systemversion, der native Start und die Audioausgabe sind am Zielgerät ungeprüft. Vorrang hat das Übertragen aufbereiteter Stems von Windows. Vor einem Auftritt müssen die tatsächliche Betriebssystemkompatibilität und die Messwerte für den Modus „Nur vorbereitet“ feststehen. Eine geringere macOS-Mindestversion wurde nicht zugesichert.

## Umsetzung und Grenzen

- **H0 und H1** · Der [Ausgangsbestand](BESTAND.md), die [Entscheidungen](ADR.md) und die [Messvorgaben](MESSPROTOKOLL.md) bleiben nachvollziehbar. Der reguläre Import löst keine Stem-Trennung aus. Der Worker prüft Quelle, Modellprofil, Manifest, Laufzeit und Rechte. Neue v4-Pakete enthalten vier getrennte Stereo-f32le-Spuren auf derselben 44,1-kHz-Zeitachse. Die älteren PCM16-Pakete bleiben über den Kompatibilitätspfad lesbar. Ein Altformat wird beim Transfer nicht als v4 ausgegeben.
- **Speicher und Transfer** · Vier Minuten belegen rund 323 MiB zuzüglich Metadaten. Das Standardlimit beträgt 1024 MiB und maximal 100 Cache-Einträge. Die größenabhängige Verdrängung ist optional. Aktive Pakete und geschützte Playlists sind ausgenommen. Ein lokales Set kann Stems und Originale getrennt einschließen. Der Cloud-Pfad erhält keine Stem-Dateien. Die SQLite-Bindung ist ein Hinweis. Ein aktueller Inhaltsnachweis bleibt erforderlich. Dateisystem und SQLite haben keine gemeinsame Transaktion. Bei Unterbrechung kann ein Katalogeintrag ohne nutzbares Paket verbleiben. Eine beschädigte vollständige Ablage erfordert unter Umständen eine bewusste Bereinigung.
- **H2** · Vorberechnete Stems nutzen einen begrenzten Lesepuffer von 6 MiB je aktivem v4-Deck. Der Hintergrundthread liest und prüft Seiten. Im Renderpfad werden vorbereitete Positionen und Generationen geprüft. Fehlende Seiten führen zum Original. Die unveränderte Mischung nutzt den Originalpfad. Die gemeinsame Zeitabbildung für Keylock korrigiert markante Transienten anhand des Referenzsignals. Bei dichter Musik ist die Ein-Sample-Grenze damit noch nicht nachgewiesen. Das bestehende Limit für das vollständig dekodierte Original bleibt bestehen.
- **Bedienung** · Mute und Solo, Pegel, Vorhören, Effekte, A cappella, Instrumental und Original sind über die vorhandenen Decks angebunden. F5–F9 steuern A, mit Umschalt B. MIDI-Learn und die MC4000-Padbelegung verwenden gesicherte Moduswechsel. Für den Denon wird die Stem-Bank am Bildschirm je Deck umgeschaltet. Eine neue Hardwaregeste bleibt bis zur realen MIDI-Aufzeichnung offen.
- **H3** · Der gespeicherte Modus, der Geräte- und Puffernachweis und die Überwachung von Audiofehlern begrenzen die Hintergrundarbeit. On Load kann geprüfte Abschnitte einer noch wachsenden Datei lesen. Eine neue Transportgeneration verwirft veraltete Daten. Modellaufträge teilen sich einen Worker. Ein kontrollierter Fehler beendet die Sitzung. Native Prozessabstürze oder ein Abbruch durch das Betriebssystem sind dadurch nicht ausgeschlossen.
- **H4** · On Demand verarbeitet nur bei eigener Freigabe und ausdrücklicher Anforderung ein passendes Zeitfenster. Das Segmentprofil verwendet einen 27-MiB-Ringpuffer, Überlappung und einen Positionsabgleich. Der Pfad setzt passend dekodiertes Stereo-PCM mit 44,1 kHz voraus. Er erzeugt keine angeblichen Cachetreffer. Nur kontrollierte Tests mit synthetischen Daten und simulierten Freigaben sind belegt.
- **H5** · Zusätzliche Tests prüfen Migration, fehlgeschlagene Veröffentlichung, Paketinstallation, Gerätematrix und Regressionen. Die Installer-Pipeline verlangt einen Desktop-Build ohne ML-Import oder hinterlegte Freigaben. Die lokalen Prüfungen schließen weder eine unabhängige Lizenzprüfung noch native Installationsläufe ab.

### Automatisierte Teilprüfungen je Gate

Der [Auftragsplan](tasks.json) ordnet IDs, vorgesehene Pfade und Testbefehle zu. Die verlinkten Commit-Diffs am Ende zeigen die tatsächlich geänderten Dateien je Teilschritt. Die folgenden Ergebnisse stammen aus unterschiedlichen Zwischenständen. Die vollständigen Workspace-Zahlen folgen separat.

| Stand | Geprüfter Bereich | Ergebnis des Teillaufs |
|---|---|---|
| H1-06 | Queue und Controller mit ML-Import | 191 Tests im Binärziel bestanden, 5 übersprungen. 22 Bibliothekstests für vorbereitete Stems bestanden. |
| H2-07 | Mehrdeckbetrieb und Prüfung der Dauerlastberichte | 3 Rust-Tests und 35 Node-Tests bestanden. Die Dauerlast selbst bleibt offen. |
| H3-03d | Modell-Worker sowie Laden und Verwerfen von Daten | 240 Tests im Binärziel bestanden, 5 übersprungen. 28 Bibliothekstests und ein separater FFmpeg-Test bestanden. 40 Node-Tests bestanden. |
| H4-01 | Stereo-Segmente und zeitliche Zuordnung | 31 Tests in drdj-ml mit ORT bestanden, ein Referenztest übersprungen. 34 Bibliothekstests und ein separater FFmpeg-Test bestanden. |
| H4-03 | Gerätespezifische Freigaben | 43 Node-Tests bestanden. Kein Gerät wurde freigeschaltet. |
| H5-03 | Auswertung der physischen Abnahmematrix | 48 Node-Tests bestanden. Prüfungen am echten Gerät stehen aus. |

## Einzelabnahme

„Teilweise“ bedeutet, dass es automatisierte Belege gibt und für die vollständige Abnahme noch Beobachtungen fehlen. „Offen“ bezeichnet fehlende Messungen des eigentlichen Zielwerts. Die Grenzwerte stehen in der [Spezifikation](SPEC_HYBRID_STEM_ENGINE_DE.md). Es wurden keine Grenzwerte herabgesetzt.

| Kriterium | Stand | Vorhandener Beleg | Fehlender Nachweis |
|---|---|---|---|
| SC-H01 | Teilweise | 20 lokale Testtitel, Queue, Fortschritt, Abbruch, Neustart und Originalprüfung | Vollständiger Modelllauf mit berechtigten Aufnahmen |
| SC-H02 | Teilweise | Vier Payloads, Hash, Rate, Länge und synthetische Impulse einschließlich Seek, Loop, Tempo und Keylock | Messreihe an realem Material und am Ausgang je Modus |
| SC-H03 | Offen | Tastatur- und MIDI-Befehle sowie Auswertung geprüft | Je mindestens 30 Loopback-Versuche für Denon und Tastatur, p95 ≤ 50 ms, max. ≤ 100 ms |
| SC-H04 | Teilweise | Cache ohne ML, beschädigte Daten abgewiesen, Messung des Readers unten | Deck bis Stem-Bereitschaft auf Zielgerät, p95 ≤ 250 ms, Play ohne Warten |
| SC-H05 | Offen | Fortschrittsfenster, Kalt- und Warmzustand, Widerruf geprüft | Realer On-Load-Lauf ohne Cache, warm p95 ≤ 2 s und 4 min in ≤ 60 s |
| SC-H06 | Offen | Segmentgrenzen, Abbruch und ausstehende Aktionen geprüft | Pad bis Ausgang ohne Cache, warm p95 ≤ 1 s, max. ≤ 2 s, RTF ≤ 0,8 |
| SC-H07 | Offen | Vier-Deck-Softwaretest und Auswertung des Lastprotokolls | Echte Wiedergabe je Modus mit zwei und vier Decks je ≥ 60 min, für Auftritte zusätzlich ≥ 4 h, keine Fehler |
| SC-H08 | Teilweise | Simulierte Denon- und generische MIDI-Profile, Pad-/Shift-Besitz und LED-Logik | DN-MC4000, Hotplug, PFL, PA, Kopfhörer und LED-Zustände vor Ort |
| SC-H09 | Teilweise | Windows-Test ohne Modell, Duplikat, Umzug und Beschädigung, NTFS und exFAT | Windows ↔ Intel-Mac, Apple Silicon und Linux offline, zuerst Mac 2014 |
| SC-H10 | Teilweise | Gerätesperre, Moduswechsel, Überlast, Rückfall, verspätete Ergebnisse und Fehlerfälle | Physische Last-, Treiber-, Suspend- und Ausfallversuche am Ausgang |
| SC-H11 | Offen | Prüfer für SI-SDR, gepaarte Vergleiche, Blindbewertungen und Rechte | Mindestens zwölf rechtmäßig verfügbare Mehrspuraufnahmen im vorgeschriebenen Genremix, verblindetes Hören je Profil |
| SC-H12 | Teilweise | Schutz, Budget, Abbruch, Dateiänderung, Prozessende und SQLite-Speicherfehler | Reale Datenträgererschöpfung und Stromunterbrechung auf Testmedium |
| SC-H13 | Teilweise | Lokaler Release-Build, Lizenzinventar und Integritätstests, externe Modellinstallation simuliert | Rechte je Komponente, reproduzierbare Distributionspakete, native Installation, Update, Entfernung und Offline-Start je Plattform |
| SC-H14 | Teilweise | Workspace-Prüfungen unten, headless GUI, MIDI- und Transportregressionen | Grüne Remote-CI und native Sicht-, Audio- und Bedienprüfungen je Plattform |

**Getrennte Altprüfungen** · Q04 betrifft generisches MIDI und dessen Latenz, Q12 die früheren Stem-Ziele einschließlich Prozentwerten, Q20 Mehrdeckbetrieb und Q21 die reguläre Titelvorbereitung. Die Ergebnisse von Spec 44 ersetzen keine dieser Freigaben. Die Überwachung der Specs 20 und 21 wurde nicht geändert.


## Testumgebung und Reproduktion

Windows x64, MSVC-Target, rustc und Cargo 1.99.1, Python 3.11.9, Node 22.23.4. Der Arbeitsbaum liegt auf exFAT, die abschließenden Build-Dateien lagen auf NTFS. Cargo lief lokal mit Lockdatei und ohne Netzwerk. Der Workspace-Test nutzte einen Build-Job, einen Testthread, `SLINT_EMIT_DEBUG_INFO=1`, reduzierte Test-Debuginformationen (`CARGO_PROFILE_TEST_DEBUG=0`) und ein isoliertes Stem-Cacheverzeichnis. Die automatisierten Audiotests arbeiten mit Fixtures. Die Testzahlen der Teilläufe überlappen sich und werden nicht addiert.

| Prüfung | Ergebnis |
|---|---|
| `cargo fmt --all -- --check` und `git diff --check` | Bestanden |
| `cargo clippy --workspace --locked --offline --all-targets -- -D warnings` | Bestanden. Hinweise des Slint-Buildskripts zu vier veralteten Eigenschaften in set-planning.slint und broadcast.slint bleiben bestehen. |
| `cargo test --workspace --locked --offline --no-fail-fast -- --test-threads=1` | 2.880 bestanden, 0 fehlgeschlagen, 39 übersprungen in 49 Testgruppen einschließlich Doc-Tests. |
| `node --test docs/specs/44-Stem-Engine/harness.test.mjs` | 49 bestanden, einschließlich Fehlerszenarien, CLI und aller drei Übersetzungskataloge |
| `python -B -m unittest discover -s packaging -p test_stem_checks.py` | 4 bestanden |
| `cargo build --offline --locked --release --bin drdjpro-ui-spike` | Windows x64, H5-02a vor Commit, Basis 2a00ff7. Build und Wiederholung mit lokalem Diagnose- und Decodertest bestanden. |
| `cargo check --offline --locked --features ml-import --bin drdjpro-ui-spike` | Bestanden, H5-02a. Kein Nachweis einer freigegebenen Modellinstallation. |
| `cargo test --locked --offline -p drdj-ml --features ort` und Clippy für dieses Paket mit allen Targets | 32 bestanden, eine separate Beat-Referenzprüfung übersprungen. Test-Graph und lokal bereitgestellte Laufzeit, keine freigegebene Spleeter-Inferenz. |
| `cargo test --locked --offline --features ml-import --lib prepared_stems` | H5-01 mit 34 bestandenen Tests. Der zunächst ignorierte FFmpeg-Test für die verifizierte Eingabedatei bestand separat mit `--ignored`. |
| Import und Migration im Standardbuild | H5-01 mit 18 bestandenen Tests zu m06, d08, Altcache und weiteren Filtern. Echte SQLite-Seitenbegrenzung und Kindprozessabbruch. |
| Controller und Vier-Deck-Mix im Standardbuild | H5-03 mit 10 bestandenen Tests, darunter Pad-Zustände, MIDI-Mappings, Kopfhörertasten und gemeinsamer Master |

Der Workspace-Build dauerte 17 min 24 s, der gesamte Lauf rund 32 min. Die [aufgeschlüsselten Ergebnisse](TESTERGEBNISSE.json) stammen aus den Cargo-Gruppensummen. Zwei der 39 übersprungenen Tests wurden anschließend aus demselben Test-Binary einzeln erfolgreich ausgeführt. Die übrigen 37 wurden in diesem Abschlusslauf nicht nachgeholt.

- Die Offline-Synchronisation renderte in beiden Richtungen jeweils 119,988 s PCM. Der maximale Phasenfehler nach 30 s betrug für A 0,000000 und für B 0,000053 Beats.
- Die Bibliothek analysierte 21 unterschiedliche synthetische WAV-Dateien von je vier Sekunden bei 16 kHz in 3,176 s. Bei 93 UI-Ticks lag die größte Pause bei 35,15 ms. Das ist eine kurze Analyseprobe und keine Trennung von 21 Musiktiteln.

Die Markdown-Handbuchkapitel 06–08 und die integrierte Hilfe in Deutsch, Englisch und Spanisch wurden aktualisiert. Separate ältere PDF- und HTML-Ausgaben sowie Screenshots wurden nicht neu erzeugt.

### Befunde und Wiederholungen

Das unabhängige Review erfasste unter anderem verspätete Transportantworten, Übergänge bei Seek und Loop, den Zugriff auf geprüfte Seiten, Padwechsel, Freigabeformate und blockiertes Play trotz kleiner relativer Ladezeit. Korrekturen wurden nachgeprüft. Ein früher Fehler bei der Fortschrittsanzeige wurde behoben und der 20-Titel-Fall mehrfach erfolgreich wiederholt. Clippy beanstandete unter anderem Schleifen mit konstanten Blockgrößen und die Pad-Iteration. Die Korrekturen erfolgten ohne Ausnahmen für Lints.

Speicherengpässe erforderten eine Wiederholung mit einem Cargo-Job. Windows verweigerte die Ausführung der Release-Buildskripte auf D:. Der Release-Build lief deshalb in einem eigenen temporären Verzeichnis auf C:. Der parallel begonnene ML-Check wurde wegen Platzmangels abgebrochen, danach einzeln erfolgreich wiederholt. Zwischenzeitlich ausgelagerte Debug-Bibliotheken wurden zurückgelegt. Der erste vollständige Release-Build auf C: benötigte 28 min 16 s, der Folgebuild 4 min 12 s. Der letzte lokale Probe-Build meldete SHA-256 `cc4e5545c767d46924a724453685fa6890e2c9a943629bbdca6ed1aef193955a`. Die Prüfsumme bezieht sich ausschließlich auf diese Test-EXE vor den späteren Änderungen. Die temporären Release-Artefakte wurden bereinigt. Es wurde kein Installer veröffentlicht.

Der Starttest las das Testpaket mit vier Stereospuren ohne Modell, verglich die Prüfsumme aller PCM-Werte, fand ein verschobenes Original wieder und wies jeweils eine Änderung am Original und an der Bassspur zurück. Der Decoder las die lokale MP3-Fixture. Die Routine für die Windows-Lizenzdatei wurde offline ausgeführt. Eine tatsächliche Installation per MSI, DMG oder DEB, ein Netzwerk-Mitschnitt und ein Ende-zu-Ende-Vergleich zweier identischer Release-Builds fehlen.

### Gemessene Teilpfade

H2-01b, synthetischer Langtitel mit 16.777.217 Frames unter Windows im Testprofil auf exFAT. Die vollständige Prüfung benötigte 13,71 s, die Bereitstellung einschließlich Prüfung 35,58 s. Der separat gemessene Indexaufbau dauerte 21,57 s bei 134.348 Byte Indexgröße. Bei 30 warmen Öffnungen mit Index einschließlich Quellprüfung lagen p50 bei 49,69 ms, p95 bei 99,67 ms und das Maximum bei 1.312,17 ms. Der isolierte Reader benötigte 25,13 ms für 100.000 Abrufe und meldete im vermessenen Renderabschnitt keine Heap-Allokationen. Der Sprung ans Ende dauerte 2,79 ms. SQLite, GUI, Controller, realer Ausgang und der Intel-Mac waren an dieser Messung nicht beteiligt. Sie ersetzt weder SC-H04 noch eine Callback- oder Latenzfreigabe.

Für H2-02 ergaben drei Debug-Läufe mit acht Sekunden synthetischem Signal bei 44,1 kHz und Faktor 1,25 rund 1,51–1,73 s für die ursprüngliche Zeitdehnung und 1,51–1,78 s einschließlich gemeinsamer Zuordnung. Das ist eine kleine Vergleichsprobe ohne Aussage über die Auftrittslast.

## Was als Nächstes vor Ort zu prüfen ist

1. macOS-Version, Architektur und nativen Start des 2014er MacBook Pro sowie Audiointerface, Treiber und tatsächlich gemessene Puffergröße festhalten. Bei inkompatiblem System die Plattformfrage separat klären.
2. Rechte und Herkunft der Modellkomponenten, Runtime, Codecs und Referenzaufnahmen prüfen. Nur entsprechend berechtigte Dateien verwenden. Vorhandenes geprüftes Set auf Windows exportieren. Beide Originaloptionen und Hashfehler testen, dann offline auf dem Zielgerät wieder öffnen.
3. Zuerst „Nur vorbereitet“ mit Tastatur und DN-MC4000 prüfen. Den [Ablauf für die physische Abnahme](MESSPROTOKOLL.md#h5-03--physische-abnahme-je-kombination) getrennt pro Last, Gerät und Modus durchführen. Die Rohmessungen bleiben lokal.
4. SC-H11 je Profil mit mindestens zwölf Aufnahmen und drei unabhängigen Personen durchführen. Den im [ADR](ADR.md) festgelegten Grenzwerten folgen. On Load und On Demand erst nach eigener Prüfung von Rechten, Zeitverhalten, Ausfällen, Dauerlast und Hörqualität für ein konkretes Gerät freigeben.


## Aufwand und Review

Die direkte Arbeit ab H1-03 begann am 31.12.2026 um 00:38:59 Uhr MEZ. Beim Erstellen des Berichts um 21:30:54 Uhr MEZ meldete der Auftragszähler **5.830.845 Tokens und 20 h 50 min 52 s**. Die Zeit enthält eine mehrstündige Unterbrechung und ist keine reine Rechenzeit. Diese Momentaufnahme enthält weder den späteren Abschluss des Berichts noch eine verlässliche Gesamtsumme für die vorherigen Factory-Läufe H0 bis H1-02. Für diese liegen keine vergleichbaren vollständigen Verbrauchsdaten vor. Eine Zeitersparnis gegenüber der Factory lässt sich daraus nicht berechnen.

Ab H1-03 wurde ohne Factory weitergearbeitet. Ein vorhandener Teilstand wurde für H1-03 wiederaufgenommen. Unabhängige Reviews erfolgten vor der Veröffentlichung in separaten Kontexten mit GPT-6.3 Astra, mit hoher bzw. sehr hoher Prüftiefe je nach Risiko (`high` bzw. `xhigh`). Für die kritischen Audiopfade galt `xhigh`. Manuelle Prüfungen wurden wie vereinbart zurückgestellt.

## GitHub-Commits

[Branch codex/spec44-hybrid-stems](https://github.com/yovannyr/DrDJPro/tree/codex/spec44-hybrid-stems) ab [ba41054](https://github.com/yovannyr/DrDJPro/commit/ba4105446f16ea7e7bc622c5ad99a526c07d1b57). Bis H5-04a umfassen 36 Commits einschließlich der drei früheren Factory-Commits 109 geänderte Dateien, 22.352 hinzugefügte und 857 entfernte Zeilen. Der Berichts-Commit H5-04b folgt separat. Der Branch wurde nicht in main integriert.

| Schritt | Commit | Inhalt |
|---|---|---|
| H0 | [2a38580](https://github.com/yovannyr/DrDJPro/commit/2a38580e3f24062eb6153d80770b1840906d0ef9) | Spezifikation, Inventar, Messvorgaben und Arbeitsplan |
| H1-01 | [0c134da](https://github.com/yovannyr/DrDJPro/commit/0c134da8324323c855b36f123ecf06f503018d08) | Stem-Aufträge von Import und Standardanalyse trennen |
| H1-02 | [c7e59e9](https://github.com/yovannyr/DrDJPro/commit/c7e59e9d88b95374693bc643767f32c0a0b5be77) | Offline-Modellkandidat und Prüfung seiner Voraussetzungen |
| H1-03 | [7aa81ff](https://github.com/yovannyr/DrDJPro/commit/7aa81ff02911e6716cb8105a7b5ef27aaafc192d) | Bind prepared stems to verified source, profile and catalog identities |
| H1-04 | [d25e5aa](https://github.com/yovannyr/DrDJPro/commit/d25e5aa22aa8c73765ac98645097fa5508446d29) | Write and verify four sample-aligned lossless offline stem tracks |
| H1-05 | [d4b4683](https://github.com/yovannyr/DrDJPro/commit/d4b46833d5c746ef7ddb8048ea7fecddb489a3e3) | Protect active and pinned stem packages and recover interrupted writes |
| H1-06 | [627b894](https://github.com/yovannyr/DrDJPro/commit/627b8940f2266425b7cff7f1fcd8cb1efaeb1007) | Prepare and inspect offline stem queues for marks, playlists and crates |
| H1-07 | [d4f197e](https://github.com/yovannyr/DrDJPro/commit/d4f197eafde91eb63c4dcfcac9951b068ca44406) | Export verified lossless stems in optional local set attachments |
| H1-08 | [520c075](https://github.com/yovannyr/DrDJPro/commit/520c0755fdda1380b5acac7a6a4d33e305558296) | Verify offline stem imports and bind complete sets to the destination catalog |
| H1-09 | [50e3748](https://github.com/yovannyr/DrDJPro/commit/50e3748c35e12940e83478dbbecc02bd5639bc68) | Check profile-bound rights, paired SI-SDR and blinded listening evidence for Prepare |
| H2-01a | [3f3109c](https://github.com/yovannyr/DrDJPro/commit/3f3109cf085364e135d2e17e02590bf6b9f41384) | Stream validated lossless stems through bounded deck windows and support exFAT |
| H2-01b | [a7fbe67](https://github.com/yovannyr/DrDJPro/commit/a7fbe67f6a6ef970d4d89d8dde3a67e4f63bd46f) | Reuse locally verified page indexes for independent offline deck starts |
| H2-02 | [6f3f740](https://github.com/yovannyr/DrDJPro/commit/6f3f74043716cf4e4f00ef987ca8130b25772aaf) | Link four prepared stems to Keylock, transport and loop boundaries |
| H2-03 | [ef7af53](https://github.com/yovannyr/DrDJPro/commit/ef7af5355feba478fe2c4587ac2f070dd87c899a) | Keep neutral playback dry and isolate smooth stem edits and headphone monitoring |
| H2-04 | [01b6aa3](https://github.com/yovannyr/DrDJPro/commit/01b6aa3a0e70fc67cdb146d219c399ac4e343845) | Expose prepared stem controls and localized keyboard feedback on both decks |
| H2-05 | [8dfc7c2](https://github.com/yovannyr/DrDJPro/commit/8dfc7c29f3d559bad5ed10634c3125fd50c93239) | Bind prepared stem pads, solos and original playback through MIDI Learn with LED feedback |
| H2-06 | [03a6a86](https://github.com/yovannyr/DrDJPro/commit/03a6a86db4d07278afdf9e9cd1789df31462845e) | Add a per-deck MC4000 stem bank with guarded pad transitions and LED feedback |
| H2-07 | [2c2a597](https://github.com/yovannyr/DrDJPro/commit/2c2a5978566263a9ed3add9beca85bf8fbc3ea22) | Check actual concurrent deck playback and callback deadlines in soak reports |
| H3-01a | [715e562](https://github.com/yovannyr/DrDJPro/commit/715e562764f14d6fcf5352955d27841cdb5347eb) | Persist global stem mode and invalidate pending edits on mode transitions |
| H3-01b | [63b336e](https://github.com/yovannyr/DrDJPro/commit/63b336e440fdc0e8026b39f9573194b8b0e5c2ee) | Probe local stem capabilities and invalidate device-specific diagnostics on setup changes |
| H3-02a | [4a99bd2](https://github.com/yovannyr/DrDJPro/commit/4a99bd24a25f09ed09b18e1faa504f59d5f741f5) | Expose verified aligned pages while a local stem package is still being written |
| H3-02b | [d9e1d16](https://github.com/yovannyr/DrDJPro/commit/d9e1d16c85d9f12e269c3c00df10a0f25c574c62) | Read growing stem pages without blocking the renderer and discard stale transport generations |
| H3-02c | [c69848a](https://github.com/yovannyr/DrDJPro/commit/c69848a48c0857e2be9556af3c0713c6698b869b) | Schedule qualified On Load after cache misses and expose cancellable partial windows |
| H3-03a | [06f951e](https://github.com/yovannyr/DrDJPro/commit/06f951e7e6489437f9ecf5e774b9352f1b8132e4) | Validate separate On Load timing quality fault and soak evidence per device |
| H3-03b | [eb30cc5](https://github.com/yovannyr/DrDJPro/commit/eb30cc533183a823cd6012c7b0b10b2ff955448a) | Bind reviewed On Load admission to actual callback size and the current device session |
| H3-03c | [f5c02f5](https://github.com/yovannyr/DrDJPro/commit/f5c02f56376e509aa2cf7a5e74972f104d7fdb90) | Pause preparation and retire live previews safely when playback is under pressure |
| H3-03d | [5c829c7](https://github.com/yovannyr/DrDJPro/commit/5c829c79d96429f5e246cf84a942d2d89fe7f460) | Retain the verified model off the UI thread and distinguish cold and warm starts |
| H4-01 | [1dd5ae4](https://github.com/yovannyr/DrDJPro/commit/1dd5ae404121e922c9a662e39b4a46630beea682) | Compute bounded on-demand stem segments with source-aligned overlap and no cache writes |
| H4-02a | [3d51698](https://github.com/yovannyr/DrDJPro/commit/3d51698f3626895a06d9dbda4d89c836bb3dbe72) | Render on-demand stem windows with bounded storage and generation-safe cue and mix state |
| H4-02b | [f403fb2](https://github.com/yovannyr/DrDJPro/commit/f403fb225f95de293f3f83baaa63958edadb767d) | Apply cancellable stem commands only on the current synchronized deck window |
| H4-03 | [5442d1b](https://github.com/yovannyr/DrDJPro/commit/5442d1b817625402f95d3e26580c272c7272b475) | Gate live stem commands on independent device and no-cache performance evidence |
| H5-01 | [2a00ff7](https://github.com/yovannyr/DrDJPro/commit/2a00ff72297f68c5eddcb0a010abc405032aba82) | Verify offline import recovery after SQLite exhaustion and schema upgrade |
| H5-02a | [38b040e](https://github.com/yovannyr/DrDJPro/commit/38b040e44b1f7593847c3c968e26b8d467515a87) | Require cache-only desktop builds and verify four offline stem lanes across installation |
| H5-02b | [cfac0c2](https://github.com/yovannyr/DrDJPro/commit/cfac0c2957a03fc5e1dd9a30717eb87bc67e7103) | Test offline model review changes, rollback and separate removal |
| H5-03 | [8196d45](https://github.com/yovannyr/DrDJPro/commit/8196d459843f506632a6964c84e48880d5fe7737) | Cross-check device evidence for offline playback, live modes and Denon controls |
| H5-04a | [09314bc](https://github.com/yovannyr/DrDJPro/commit/09314bc35dedd355d65ea7d654a58f3ab5ba1882) | Align offline help and package controls across languages and enforce stem regression checks |
