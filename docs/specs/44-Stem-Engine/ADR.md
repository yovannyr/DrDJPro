# ADR 44-01 · Vorberechnete Stems zuerst

**H0, 30.12.2026** · Architektur und Messregeln für [Spec 44](SPEC_HYBRID_STEM_ENGINE_DE.md) festgelegt. Alle Produkt-, Lizenz-, Geräte- und Hörabnahmen sind offen. Grundlage sind die [Befunde im Checkout](BESTAND.md). Die Reihenfolge steht in [tasks.json](tasks.json).

## Entscheidung und Folgen

1. **Prepare ist eigenständig lieferbar.** H1 erweitert `PreparedStems`, dessen Worker und das portable Set. Die erste Zielstrecke ist Windows → Intel MacBook Pro 13″ Mitte 2014, vollständig offline. H2 qualifiziert dort zuerst die Wiedergabe ohne Modell, mit und ohne DN-MC4000. Bei fehlender OS-Kompatibilität den Blocker protokollieren. Kein Zwangsupgrade, kein Ersatznachweis auf einem neueren Mac. Prepare bleibt unabhängig von H3/H4 auslieferbar, sobald seine eigenen Kriterien erfüllt sind.
2. **Lokale Erzeugung.** Zuerst den vorhandenen Spleeter-Pfad als Vergleichskandidaten hinter einer kleinen Schnittstelle für Probe, versioniertes Manifest, Prepare und später Segmente kapseln. Der Worker meldet Fortschritt, Fehler und Abbruch. Das konfigurierte Modell allein darf keine Library-Analyse auslösen. Demucs und Stem Fission nur nach separater Prüfung. Keine zweite Engine oder zwingende Python-Installation. Eine Prozessgrenze ist bei fehlender Abbrechbarkeit oder Crash-Isolation erforderlich. Ausschließlich berechtigte lokale Medien, keine Cloud, kein DRM-Umgehen.
3. **Identität und Format.** Die Katalog-ID bleibt erhalten. Der Medienbezug ist SHA-256 der Originalbytes wie im portablen Set. Größe und mtime sind nur Schnellprüfungen. Hash, Schema, Decoder-Version, Modell-ID und Gewichte-Hash, Profil und Parameter, Kanalbelegung und Zeitbasis bilden den Paket-Schlüssel. Umbenennen ist erlaubt, Byteänderung erfordert eine neue Zuordnung. Gleiche Bytes dürfen verschiedene Track-IDs mit gemeinsamem Paket haben.
4. **Vier verlustfreie Payloads.** Für neue Pakete vier getrennte, blockweise lesbare Stereo-PCM-f32le-Dateien auf einer gemeinsamen Quellzeitbasis. Keine weitere Quantisierung nach der Inferenz. Bei 48 kHz und 240 s sind das `4 × 2 × 4 × 48000 × 240 = 368640000` Byte ohne Manifest. Das überschreitet das heutige Standardbudget und die PCM-Grenze. Platz samt Staging vorab anzeigen, bei Mangel stoppen. Den Reader begrenzt puffern. WAV-Einzelexport erhalten. FLAC-Konvertierung wäre eine eigene Formatentscheidung.
5. **Veröffentlichung.** In einem temporären Geschwisterordner Manifest mit Schlüssel, Dauer, Rate, Kanälen, Frames, kompensiertem Offset, vier eindeutigen Rollen, relativen Namen, Größen und SHA-256 je Payload, Qualitätsstatus und Erstellungszeit schreiben. Vor atomarer Übergabe und bei Import/Reopen alle vier Dateien, endliche Samples, Zeitbasis, Länge und Identität prüfen. Bei Fehler nie „bereit“. Cancel und Neustart lösen Reservierungen und bereinigen nur eigene Teilpakete. LRU darf weder aktive noch gepinnte Pakete verdrängen. `DRDJST02` nur über geprüfte Altleser weiterverwenden, keine erfundenen Modellmetadaten und keine automatische Löschung.
6. **Transfer.** `src/portable_set.rs` um eine explizit versionierte lokale Variante erweitern. v1 weiter lesbar halten. Ein Verzeichnis mit relativ referenziertem Paket genügt für USB/SSD. Original nur nach Auswahl beilegen. Keine absoluten Pfade, Links, Traversierung, Zugangsdaten, Archivextraktion oder Medien im Cloud-Manifest. Größe, Pfadgrenzen, Doppelte und Hash vor Übernahme prüfen, fremde Dateien nie überschreiben.
7. **Audiopfad.** Ein Playhead pro Deck, gemeinsame Frameposition samt Offset und ein gemeinsamer Tempo-/Keylock-Bezug für alle Spuren. Neutral und bei Aus bleibt das Original erhalten. Bei Edit mit Headroom summieren, zeitgleich ein- und ausblenden, EQ, Crossfader, Limiter und PFL erhalten. Nur vorbefüllte Blöcke und konsistente Steuersnapshots im Callback. Kein I/O, Modell, Warten, Lock, Allokieren oder Freigeben großer Puffer dort. Speicher nach Renderer-Bestätigung außerhalb des Audiothreads zurücknehmen. Risiko sind veraltete Blöcke, fehlender Vorlauf und Lastspitzen beim Sprung. Mit Impulsen, Allokationszähler, Fristmessung und physischer Ausgangsaufnahme prüfen.
8. **Sicherheit vor Automatik.** Aus und das gespeicherte Profil „nur vorberechnet“ respektieren. Auto prüft Cache, dann freigegebenes On Load, sonst Original mit Prepare-Hinweis. On Demand nur auf Befehl und mit eigenem Nachweis. Manuelle Wahl und Deck-Overrides können nie entsperren. Begrenzte Queues priorisieren das aktuelle Fenster, pausieren Batch vor Drosselung oder Abbruch. Deck, Track, Seek, Loop, Moduswechsel und Unload entwerten Generation und wartende Aktionen. Bei Lücke, OOM, Fehler oder Gerätewechsel synchron zum Original zurück, Grund anzeigen, kein verspätetes Mute und kein automatischer Retry. Profile und Modellversionen nicht blind mischen.

## Plattformmatrix

Die [Build-Matrix](../../../.github/workflows/rust-ui.yml) und der [Installer-Workflow](../../../.github/workflows/desktop-installers.yml) definieren Ziele. Ein CI-Ziel belegt weder funktionierende Treiber noch ein Lastprofil. Reguläre Installer aktivieren `ml-import` derzeit nicht.

| Plattform | Erster Nachweis | Sperre / offener Punkt |
|---|---|---|
| macOS Intel x86_64, Mitte 2014 | Priorität 1 als Empfänger. OS-Build, CPU/SIMD, Kerne, RAM, lauffähige App, Interface, Treiber und Buffer vor Transfer erfassen. Ohne Netz, Modell und FFmpeg spielen, PA und Kopfhörer testen. | [Paket](../../../packaging/desktop.py) verlangt `LSMinimumSystemVersion=14.0`, Workflow `MACOSX_DEPLOYMENT_TARGET=14.0`. Tatsächliches OS und Legacy-Build offen. On Load und Live gesperrt. |
| Windows x64 | Prepare-Erzeuger mit lokal geprüftem CPU-Backend. Separater Empfänger mit Standardbuild. | Genaue Maschine, Windows-Version, Runtime, Treiber und Messungen offen. CUDA nur als eigener Kandidat. |
| Linux x86_64 | Installerziel Ubuntu 24.04. Windows ↔ Linux mit verschobenen Originalen und defekten Paketen prüfen. | CI prüft auch einen Feature-Build und Cachetest. Native CPU/GPU, Audio und Transfer offen. |
| macOS arm64 und weitere unterstützte Intel-Macs | macOS ab 14 laut Paket. Windows ↔ macOS, mindestens eine reale Apple-Silicon-Probe. | CoreML/Metal nur bei kompatiblem Modell und eigenem Nachweis. Kein Rückschluss auf Intel 2014. |

**Kein Live ohne Nachweis.** Jeder Eintrag bleibt gesperrt, bis Gerät, OS/Architektur, CPU/SIMD, RAM, GPU/VRAM, Treiber, Interface, Runtime, Modell-Hash, Backend, Präzision, Profil, Rate, Puffer, Deck- und Jobzahl genau zum bestandenen Lauf passen. Änderung entwertet den Eintrag. H3 braucht SC-H05/07/10/11, H4 SC-H06/07/10/11 und jeweils gültige Basis- und Lizenznachweise. H3-03 verlangt vor der On-Load-Freigabe einen eigenen Qualitäts- und Hörnachweis nach SC-H11. Ein cache-hit, ein kalter Modellstart oder die Gesamtdauer der Analyse kann keinen warmen Pad-Test unter Wiedergabelast ersetzen. 2 und 4 Decks getrennt. Ungeprüfte Kombinationen bleiben gesperrt.

## Modell- und Lizenzmatrix

| Bestandteil | Rolle und belegter Stand | Vor Nutzung bzw. Verteilung offen (SC-H13) |
|---|---|---|
| Paketleser ohne Modell | Standardbuild als primärer Empfänger. Projekt-[Lizenz](../../../LICENSE) MIT. | Abhängigkeiten, Medienrechte und Installationsnachweis je Plattform. Keine Weitergabe von Gewichten im Set. |
| Spleeter 4stems | CPU-Referenzkandidat. [Vier SHA-256-Pins](../../../crates/drdj-ml/src/stem_tracking.rs) für `*.fp16.onnx`. | Herkunft, Konvertierung, Version, Größen und Lizenz **jedes** Graphen samt kommerzieller Nutzung und Weitergabe. Dateiname und Hash allein reichen nicht. |
| Demucs | Optionaler Offline-Vergleich, kein eingebundenes Backend. | Exakte Variante, Code und Gewichte getrennt, Datenherkunft, Paketgröße, Speicher, CPU-/GPU-Kompatibilität und Qualität offen. |
| Meta Stem Fission Small | Optionaler Offline-Vergleich. Rund 4 GB VRAM bei bfloat16 laut Entwurf sind eine Angabe für die Planung. | Modellkarte, Nutzungsauflagen, kommerzielle Rechte, Hardware, Präzision und tatsächlicher Speicherbedarf offen. Keine Intel- oder Live-Zusage. |
| ONNX Runtime und Bindings | [drdj-ml](../../../crates/drdj-ml/Cargo.toml) nutzt optional `ort 2.0.0-rc.15`, dynamisch, API 31. [Notices](../../../THIRD_PARTY_NOTICES.md) nennen MIT/Apache-2.0 für optionale Bindings und einen Windows-CPU-Versuch mit ORT 1.31.0. | Genaue Runtime-Binärdatei, Hash, ABI, Drittkomponenten, Lizenztexte und Weitergabe je OS und Beschleuniger prüfen. |
| FFmpeg, Decoder und Export | Separat installiertes FFmpeg für Prepare. PCM und eigener WAV-Schreiber im Bestand. | Konkreter Build, Konfigurationsflags, Codecs, Encoder, LGPL-/GPL- und ggf. Patentpflichten sowie Distribution prüfen. Keine pauschale Codec-Freigabe. |

Vor produktiver Integration ein lokales Verzeichnis der Komponenten mit Version, Herkunft, SHA-256, Größe, Lizenztext, zulässigen Nutzungen, Prüfer und Datum führen. Fehlt ein Recht, bleibt die betroffene Verwendung gesperrt. Installation und Entfernung explizit, Integrität vor Laden prüfen. Ein späterer Download erfordert eine ausdrückliche Auswahl. Offline-Betrieb nach Installation und ohne unerwarteten Netzverkehr testen. H0 beschafft nichts.

## H1-02 · Lokale Prüfung vor Prepare (SC-H13)

Der [Worker](../../../src/prepared_stems.rs) sucht zuerst im Cache, auch für `--stem-mix`. Ein gültiger `DRDJST02`-Treffer benötigt weder Modellkonfiguration noch Runtime, FFmpeg oder Rechtebeleg für die Inferenz. Bei einem Fehltreffer prüft [Separator::probe](../../../crates/drdj-ml/src/stem_tracking.rs) die Installation vor dem ersten ORT-Aufruf und vor dem Decoderstart. Eine Ablehnung beendet den Auftrag ohne neues Cache-Ergebnis.

Die vier Dateinamen, Größen und SHA-256-Werte folgen `g02_d4_stems` im [Audit](../G01_AUDIT_STATUS.json). Einziger Runtime-Kandidat ist die Windows-x64-CPU-DLL aus `g01_spec03_bpm_teilmessung.sc004.eingaben`. Das ist ein Identitätsbeleg aus einem Beat-Test. Die Prüfsumme des A0-Downloadarchivs gilt ausschließlich für das Archiv.

Unter dem absoluten `DRDJ_STEM_MODELS` liegen die vier Graphen, `spleeter-4stems.review` und `spleeter-4stems.manifest`. `DRDJ_ORT_LIBRARY` verweist absolut auf `onnxruntime.dll`. Das Manifest umfasst genau diese sieben UTF-8-Zeilen mit einfachen Leerzeichen (maximal 4096 Byte). Die Platzhalter stehen für SHA-256 in kleinen Hexzeichen.

```text
drdj-spleeter-4stems-fp16-v1 486643021f18a4d057d282fff1d11b89a30e9887
vocals.fp16.onnx 19714141 <vocals> local-prepare
drums.fp16.onnx 19714140 <drums> local-prepare
bass.fp16.onnx 19714139 <bass> local-prepare
other.fp16.onnx 19714140 <other> local-prepare
onnxruntime.dll windows-x86_64 cpu-api31 1.31.0.20261008.6.402979a <dll> local-prepare
review-sha256 <review>
```

Der Prüfbeleg `spleeter-4stems.review` (1 Byte bis 1 MiB) dokumentiert je Komponente die obigen Nachweise einschließlich Konvertierung, Lizenztext bzw. dessen Fundstelle, erlaubtem Nutzungsumfang, Prüfer und Datum. Erst nach fachlicher Prüfung darf der kontrollierte Build von `drdj-ml` den SHA-256 der exakten Manifestbytes einschließlich Zeilenenden als `DRDJ_STEM_MANIFEST_SHA256` übernehmen. Der Worker prüft die Bindung an diesen Wert und den Hash des Belegs. Die rechtliche Bewertung bleibt Aufgabe der Prüfer. Eine Laufzeitvariable oder lokal geänderte Datei kann keine Erlaubnis erteilen. **Im Repository fehlt diese Freigabe. Neue Inferenz bleibt standardmäßig gesperrt.**

Außerhalb von Windows x64 bricht die Probe vor dem ersten Zugriff auf die Installation ab. Auf Windows x64 akzeptiert sie nur absolute Pfade auf lokalen Fest- und Wechseldatenträgern mit eigenem Volume. Vor dem ersten Dateizugriff prüft sie Laufwerkstyp und Einhängepunkt. Ab der Wurzel öffnet sie jedes Elternverzeichnis und die Datei selbst über den Volume-GUID-Pfad mit `FILE_FLAG_OPEN_REPARSE_POINT`. Netzlaufwerke, UNC-Pfade und Weiterleitungen wie Junctions bleiben gesperrt. Die offenen Handles verhindern Schreiben und Umbenennen während der Prüfung, bei der DLL bis zum Laden. Der Worker übergibt die geprüften Graphbytes (insgesamt 78.856.560 Byte) direkt an ORT.

Der [ORT-Adapter](../../../crates/drdj-ml/src/ort_backend.rs) ermittelt am gesperrten DLL-Handle den SHA-256, die Volume-Seriennummer und die 128-Bit-Datei-ID (`FileIdInfo`). Der Import kann einen 8.3-Verzeichnisnamen zum Langnamen erweitern. Probe und Sitzungsaufbau akzeptieren beide Schreibweisen auf demselben Volume nur bei gleicher Datei-ID und gleichem Hash. Eine bytegleiche Kopie am alten Pfad hat eine andere Datei-ID.

Da `LoadLibraryExW` den Volume-GUID-Pfad im Factory-Test ablehnte, erhält ORT den Gerätepfad unter `\\.\GLOBALROOT\Device\`. Er stammt aus `GetFinalPathNameByHandleW` mit `VOLUME_NAME_NT | FILE_NAME_OPENED` am selben Handle. Bei der Erstladung muss `GetModuleFileNameW` diesen Pfad bestätigen. Der Adapter öffnet ihn unter der bestehenden Sperre erneut und prüft die Datei-ID. Er löst keinen Laufwerksbuchstaben erneut auf.

Auch bei einem ersten Start durch Beat oder A2 versucht der Worker, die Dateiidentität einmalig zu erfassen. Die bisherigen Analysepfade benötigen keine Stem-Freigabe. Bei unbekannter Identität, bereits fremd geladener DLL oder abweichendem Hash verweigert er die Stem-Nutzung. Probe und Sitzungsaufbau vergleichen die Identität jeweils unter dem Initialisierungs-Mutex. Ein Austausch am selben Pfad kann den ersten Nachweis nicht ersetzen. Installation und Entfernung erfolgen bei beendeter Anwendung. Der Audiocallback bleibt unverändert. Kein Download, keine Freigabe für Weitergabe, On Load oder Live.

### Offline-Test in Factory (Windows x64)

Für die [beiden Cargo-Tests von H1-02](tasks.json) stellt die Factory den synthetischen A0-Graphen über `DRDJ_ML_FIXTURE` und die CPU-DLL über `DRDJ_ORT_LIBRARY` bereit. Ein Testprozess lädt eine lokale Kopie über den Importpfad. Er prüft die ursprüngliche Pfadschreibweise und ersetzt die DLL am selben Ort erst durch eine bytegleiche, dann durch eine veränderte Datei. Probe und Sitzungsaufbau müssen beide Ersatzdateien ablehnen. Ein zweiter Prozess simuliert den Zuordnungswechsel mit zwei lokalen Verzeichnissen und prüft den Gerätepfad, den tatsächlichen Modulpfad und die A2-Inferenz. Ein Hardlink erzwingt zwei Namen für dieselbe Datei auch ohne 8.3-Unterstützung. Der Test baut über den gemeinsamen Beat-Sitzungspfad zwei Sitzungen mit dem synthetischen Graphen auf. Ein dritter Prozess lädt die richtige DLL zwischen Probe und Sitzungsaufbau außerhalb des Adapters und prüft die Sperre. Die Beat-Modelle selbst sind nicht Teil dieses Tests. Der Verzeichnistest legt eine lokale Junction an. Für Netzlaufwerke wird die Rückgabe von `GetDriveTypeW` vorgegeben, ohne eine Freigabe zu kontaktieren. Der Plattformtest prüft die Fehlerreihenfolge bei fehlendem und bei ungültigem Manifest. Der Cachetest entfernt beide Variablen sowie `DRDJ_STEM_MODELS` im Kindprozess. Diese Tests ersetzen weder die Prüfung der tatsächlichen Spleeter-Installation und ihrer Rechte noch Hardware- und Hörtests.

## SC-H11 · verbindliche Qualitätsgrenze

Für **jede** Kombination aus Modell, Profil und Modus separat gegen dieselbe eingefrorene Mix-Baseline messen. Alle vier Stems müssen einzeln die folgenden Grenzen erreichen.

- Median SI-SDR mindestens **0 dB**, Median des gepaarten Gewinns gegenüber dem ungetrennten Mix mindestens **+3 dB**, strikt positiver Gewinn auf mindestens **75 %** aller Titel. Damit kann ein gutes Mittel bei einzelnen dominanten Stimmen schwache Ergebnisse anderer Stems nicht verdecken.
- Zusätzlich blinder pegelgleicher A/B-Test. Pro Titel und Merkmal Median mindestens **3 von 5** bei drei unabhängigen Personen. Bei hörbar unbrauchbarem Ergebnis, ungeklärtem Veto oder fehlenden Daten keine Freigabe, auch bei bestandener objektiver Grenze.
- Verbindlich ab H0, bisher ohne Messergebnis. Das [Korpus- und Hörprotokoll](MESSPROTOKOLL.md#sc-h11--referenzen-und-hörtest) bestimmt Auswahl, Baseline, Berechnung und Veto. Änderungen an Grenzen oder Verfahren vor erneuter Messung mit Yovanny abstimmen und versionieren.

## H1-04 und H1-05 · Lokale Ablage und Schutz

Bei 44,1 kHz belegt ein vierminütiger Titel 338.688.000 Byte für vier Stereo-Spuren in f32le, dazu kommt das Manifest. Der Standard für abgeschlossene Pakete beträgt deshalb vorläufig 1.024 MiB. `DRDJ_STEM_CACHE_MIB` setzt weiter das lokale Limit von 128 bis 8.192 MiB. Maximal 100 Einträge teilen sich das Budget. Für das gleichzeitig entstehende Paket wird zusätzlich Platz auf demselben Laufwerk benötigt. Der Writer prüft blockweise den freien Platz und hält 256 MiB Reserve. Das Deck hat vor H2 weiterhin seine eigene PCM16-Speichergrenze.

Die Dateien stehen in einem Ordner mit dem Profilschlüssel im Namen. Solange die Markierung `.drdjpro-v4-4stems-publishing` existiert, lehnt der normale Reader das Paket ab. Der Worker prüft die vier Spuren und die Quelle vor und nach dem Verschieben. Er entfernt die Markierung erst nach Abschluss der Platzverwaltung. Beim nächsten Schreibzugriff räumt der Besitzer der Betriebssystemsperre erkannte, abgebrochene Vorgänge auf. Die alte Einzeldatei `spleeter-preparation.partial` bleibt wegen unklarer Herkunft unangetastet. Bei gültigem Manifest und fehlender Spur kann eine neue Vorbereitung ein ungeschütztes Teilpaket ersetzen. Bei fünf vorhandenen Dateien und fehlerhaftem Inhalt ist zunächst ein bewusstes Leeren des ungeschützten Caches erforderlich. Verzeichnisse mit unbekanntem Inhalt oder ungültigem Manifest bleiben zur manuellen Prüfung liegen.

`DRDJ_STEM_LRU=1` erlaubt bei Platzmangel die Verdrängung der am längsten ungenutzten, ungeschützten v4-Pakete. Ohne diese Einstellung bricht der Worker bei Platzmangel ab. Der Leser aktualisiert nach einem Treffer nach Möglichkeit den Zeitstempel des Manifests. Die Aktivsperre bleibt bis zur Freigabe der Deckdaten erhalten. Bei älteren PCM16-Paketen teilen sich Schlüssel mit demselben ersten Byte eine Lesesperre. Dadurch kann das Leeren des Caches weitere ältere Pakete bis zum Entladen des Decks behalten.

Der Worker speichert für eine gepinnte Playlist einen Schnappschuss der Paketschlüssel. Die Pin-Datei enthält den Hash des Bibliothekspfads, die lokale Playlistnummer und die Paketschlüssel. Auch nach Löschen der Playlist ist der Schutz in der Warteschlange anhand der Nummer lösbar. Nach Änderungen der Titelliste ist der Schnappschuss zu erneuern. Wenn zwei Playlists denselben Titel schützen, bleibt der Schutz bis zum Lösen beider Pins erhalten. Auch beim manuellen Leeren bleiben aktive und gepinnte Pakete erhalten.

## H1-07 und H1-08 · Lokale Sets mit vorbereiteten Spuren

Beim lokalen Export lassen sich Originale und vorbereitete Spuren getrennt auswählen. Ohne Spuren bleibt das Set im Format v1. Die lokale Variante v2 enthält das vollständige v1-Set und pro unterschiedlicher Aufnahme genau einen Verweis auf vier verlustfreie Spuren unter `stems/<SHA-256 der Originaldatei>`. Die Cloud erhält weiterhin ausschließlich v1-Metadaten. Für den Import braucht der Zielrechner weder Modell noch Internetzugang.

Vor dem Speichern müssen alle Originale zugeordnet sein. Bei mehreren Bibliothekstreffern wählt der Nutzer die passende Datei. Der Import prüft Originalbytes, Format, Manifest und jede Spur. Die Zielbibliothek verwendet nur ihre eigenen Track-IDs. Mitgelieferte Originale verbleiben im Set-Ordner. Wer den Datenträger abziehen möchte, muss die Originale zuvor auf dem Zielgerät ablegen und dort zuordnen. Das Speichern kopiert die Spuren in den lokalen Cache. Ein vorhandener, identischer Stand wird wiederverwendet. Bei Konflikten oder zu wenig Platz bricht der Import ohne automatische Verdrängung ab.

Der Importworker hält die Cache-Schreibsperre. Die gemeinsame Datei `.drdjpro-v4-import-pending` verbirgt alle neuen Gruppenmitglieder bis zum erfolgreichen Katalog-Commit. Erst ihr Entfernen gibt alle neuen Pakete gemeinsam frei. Beim nächsten Schreibzugriff räumt der Cache unterbrochene Gruppen auf. SQLite und Dateisystem haben keine gemeinsame Transaktion. Bei einem Abbruch nach dem SQLite-Commit und vor dem Entfernen der Datei kann das Set bereits gespeichert sein, während der Cache geschlossen bleibt. Ein Katalogeintrag allein genügt nie als Nachweis der Spielbereitschaft. In diesem Fall das Paket erneut unter einem freien Set-Namen importieren. Bestehende Pakete und Originale bleiben unverändert.

Der Windows-Test mit getrennten Katalogen und synthetischen Signalen ersetzt keine Übertragung auf den Intel-Mac von 2014. Die Unterstützung der installierten macOS-Version, der Offline-Betrieb am Gerät und die Abhörwege mit dem DN-MC4000 bleiben offen.

## H1-09 · Prepare-Qualität und Rechte

Für jedes Offline-Profil ist der [Nachweisindex](MESSPROTOKOLL.md#h1-09--nachweise-für-ein-prepare-profil-prüfen) zusammen mit den Originalbelegen erforderlich. Ein einzelner SI-SDR-Bericht reicht für die Abnahme nicht aus. Das Werkzeug prüft die gepaarten Werte, die Vollständigkeit des Rechteverzeichnisses und das dokumentierte blinde A/B-Verfahren. Es kann weder echte Nutzungsrechte noch die Unabhängigkeit der Personen feststellen. Die fachliche Prüfung der Originale und die Bindung eines genehmigten Manifests an den Build bleiben separat erforderlich.

Für `prepare-cpu-f32le-v4` fehlen derzeit die geprüften Rechte, das Messkorpus und der Hörentscheid. Der Status bleibt `unassessed`. Weitergabe, On Load und Live sind damit nicht freigegeben. Bereits vorbereitete kompatible Pakete können weiterhin offline ohne Modell geprüft und gelesen werden.

## H2-01 A · Begrenzter Lesepuffer

Der Deck-Worker berechnet für v4 die Prüfsumme jeder Gruppe von 4.096 gemeinsamen Stereo-Frames über alle vier Spuren. Dieselben Bytes gehen in die vollständige Prüfung der vier Dateien ein. Der Leser behält die offenen Dateien und die Cache-Sperre. Vor dem Austausch eines Pufferplatzes prüft er die gesamte Gruppe erneut. Die Paketdateien und ihre f32-Präzision bleiben unverändert. Im Deck begrenzt der Worker Werte vor Interpolation und Effekten auf den bisherigen Bereich von −1 bis +1. Der Kopfhörersend begrenzt zusätzlich nach den Effekten.

Ein Deck hält bis zu 48 Seiten mit insgesamt 6 MiB reinen Abtastwerten. Bei einer Stunde Paketlaufzeit kommen rund 1,18 MiB für die Prüfsummen und 160 KiB für die Lese- und Dekodierblöcke hinzu. Der Speicher des Originaldecks bleibt separat begrenzt. Ältere komprimierte PCM16-Pakete behalten die sequenzielle Dekodierung mit 256 MiB Obergrenze.

Die Ausgabe liest pro Stereopaar atomar und vergleicht Seiten-ID und Schreibgeneration vor und nach dem Lesen. Bei einem Konflikt wartet sie nicht. Fehlt bei einem Sprung eine benötigte Seite, bleibt das Original hörbar und Stem-PFL stumm. Nach der Prüfung blendet das Deck den aktuellen Abschnitt wieder ein. Bei einem Lesefehler wechselt es zum Original. Die Steuerung gibt den Kopfhörerausgang wieder frei, sofern keine weitere Abhöranforderung vorliegt. Ein erneuter Versuch erfordert das Neuladen des Decks.

Auf exFAT kann Windows die 128-Bit-Dateikennung mit Fehler 87 ablehnen. Nur für ein über den offenen Handle erkanntes exFAT-Volume kann der Worker stattdessen Volume-Seriennummer und 64-Bit-Dateiindex vergleichen. Die Handles bleiben für den Vergleich geöffnet. Keiner dieser Werte ersetzt die Inhaltsprüfung. NTFS und ReFS behalten die native Kennung.

## H2-01 B · Start mit lokalem Seitenindex

Beim Binden eines v4-Pakets und beim Import berechnet der Worker während der vollständigen Inhaltsprüfung einen lokalen Index. Die Bibliothek speichert ihn ab Schema 51 zusammen mit der Titelzuordnung. Sie hält höchstens 100 Einträge zu je maximal 1.300.000 Bytes. Vier Minuten bei 44,1 kHz benötigen rund 84 KiB. Ein übertragenes Set liefert keine solchen Indexdaten.

Jedes Deck kann die bereits bestätigte Zuordnung und den Index in einer eigenen schreibgeschützten SQLite-Abfrage prüfen. Das funktioniert auch bei belegter Schreibwarteschlange. Der Worker prüft die Originaldatei erneut vollständig, vergleicht Manifest, Profil, Dateilängen und Änderungszeiten und lädt zunächst bis zu vier Seiten. Jede Seite durchläuft vor der Übergabe an den Leser ihre eigene Inhaltsprüfung. Geänderte Daten können deshalb beim späteren Zugriff einen Rückfall auf das Original auslösen. Fehlt der Index oder passt er nicht, bleibt die vollständige Paketprüfung verfügbar. Ältere komprimierte Pakete behalten ihren bisherigen Ladeweg.

Die lokale Prüfsumme schützt vor beschädigten Metadaten. Eine absichtlich manipulierte Bibliothek zusammen mit passend manipulierten Paketen liegt außerhalb dieses Vertrauensmodells. Ein gültiger Index ist kein Ersatz für die vollständige Prüfung einer Auftritts-Playlist.

Der automatisierte Langtiteltest misst 30 warme Öffnungen des Readers einschließlich erneuter Originalprüfung. Er erfasst weder SQL- und UI-Latenz noch die Audioausgabe des Zielgeräts. SC-H04 bleibt bis zur Ende-zu-Ende-Messung am Intel-Mac offen.

## H2-02 · Keylock und gemeinsamer Transport

Signalsmith verarbeitet das Original weiterhin auf dem Keylock-Worker. Für abweichende Tempi ermittelt derselbe Worker aus dem Original etwa alle 20 ms eine gemeinsame Leseposition für alle vier Stereo-Stems. Die überlappenden Abschnitte werden durch Wellenformvergleich ausgerichtet (WSOLA). Auch bei einem Taktwechsel, Sprung oder stummgeschalteten Spuren bleibt die aktuelle Deckposition maßgebend. Scratch nutzt wie das Original die direkte Abspielposition. Die dynamische Sync-Korrektur liefert identische Gewichte und Positionen an die Original- und Stem-Leser. Das Deck verarbeitet höchstens vier Lesepositionen je Frame plus die konfigurierten Effektabgriffe. Es gibt keine vier unabhängigen Tempo-Worker oder vollständigen zusätzlichen Keylock-Kopien der Stems.

Bei deutlich herausragenden Impulsen richtet der Worker beide überlappenden Abschnitte am entsprechenden Maximum des bereits verarbeiteten Originals aus. Dieses Maximum kann selbst von der rechnerischen Position ohne DSP abweichen. Gemessen wird der relative Versatz. Die Heuristik berücksichtigt pro Block höchstens einen dominanten Anschlag. Schwache Transienten, eine Auslöschung in der Summe und eng aufeinanderfolgende Anschläge im selben Block erfordern gesonderte Hörtests. Die zusätzlichen Tabellen belegen je etwa acht Bytes pro 20 ms Ausgangs- bzw. Eingangszeit. Die Berechnung fällt auch an, wenn die Stems erst später zugeschaltet werden.

Beim Wechsel des Keylock-Renderers bleiben die Einstellungen und die Cache-Sperre der gleichen Aufnahme erhalten. Ein Titelwechsel erhält eine neue Steuerung. Innerhalb des Budgets von 48 Seiten sind bei langen Titeln je acht Seiten für Anfang und Ende eines Loops reserviert, 32 folgen dem Deck. Die Grenzwerte für Sync und Effekte bestimmen die benötigte Vorgeschichte. Nur die Transportposition springt um, einzelne überlappende Abschnitte dürfen keine Anschläge vom anderen Ende vorziehen. Der Leser interpoliert an der exklusiven Loop-Grenze zum Anfang. Fehlende Seiten beim erstmaligen Anfahren, neue Loop-Grenzen und Fehler behalten die Rückkehr zum Original.

Die automatisierten Tests decken künstliche Signale und den softwareseitigen Transport ab. Sie liefern keine physische Zusage zu Klang, Callback-Fristen oder Dauerlast.
