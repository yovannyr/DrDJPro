# DRDJPro-Rust – Hybrid Stem Engine

**Status:** neuer Spec-Entwurf, 30.12.2026 · zur Übernahme in Codex\
**Spec-Nummer:** beim Einchecken anhand des aktuellen Repositorys vergeben (keine Kollision mit bestehenden Specs).\
**Bezug:** Spec 12 Stem Control (P12a/P12b/Q12), Track Preparation (21), Multi-Deck Control (20), Controller Mapping (4).\
**Zielplattformen:** Windows, Linux, macOS (Intel und Apple Silicon, soweit vom Produkt unterstützt).\
**Produktentscheidung:** Dr. DJ Pro ist die Standard-DJ-Software; keine Abhängigkeit von Serato, Internet, Cloud-KI oder einem speziellen Controller.

## 1. Ziel und Anwendungsfälle

Ein DJ kann vier synchronisierte Stems (Vocals, Drums, Bass, Other/Melodie) eines lokalen Tracks unabhängig hören, stummschalten, solo schalten und mischen. Die Trennung soll sowohl vor dem Auftritt als auch beim Laden und auf Anforderung während der Wiedergabe möglich sein, soweit das Gerät den jeweiligen Modus nachweislich beherrscht. Dass Stems von einem leistungsfähigen Rechner vorbereitet und auf einem älteren Rechner abgespielt werden können, ist ein zentraler Anwendungsfall.

Persona: Nutzer mit Denon DN-MC4000 und Intel MacBook Pro 13 Zoll Mitte 2014; leistungsfähigerer Windows-Entwicklungsrechner, weitere Linux/macOS-Geräte. Die tatsächlich unterstützten Betriebssystem-, Audio- und Modellversionen sind zu prüfen. Das alte MacBook erhält keinen ungetesteten Live-Modus.

Nicht-Ziele: perfekter Instrumentenisolator, Ersatz des vorhandenen Audio-/MIDI-Stacks, Kopieren proprietärer Cacheformate, Abhängigkeit von bestimmten Cloud-APIs, Beschaffung oder Rekonstruktion fremder Musik, automatische Änderung der Quelldatei, Aufweichen der Anforderungen anderer Specs. Keine Implementierung in diesem Dokument.

## 2. Bestehende Architektur prüfen (Gate H0)

- Aktuellen Checkout, Branch, AGENTS.md, Factory-State und Specs 12/20/21/4 lesen. Existierende Stem-, Export-, Performance-, Track- und Controller-Module sowie Slint-UI, Mixer, Audio-Engine, Echtzeit-Thread, Cache und portables Set-Format identifizieren. Echte Benutzungswege von Modul-/Mock-Tests unterscheiden.
- Referenz auf GitHub main, beim Entwurf eingesehen: `docs/specs/IMPLEMENTATION_PLAN.md` führt P12a und P12b als Module auf; Q12 im `G01_AUDIT_STATUS.json` hat acht offene Erfolgskriterien. `src/mc4000.rs` kennt Hot-Cue/Sampler-Pads und Shift, aber keinen verifizierten Stem-Pad-Pfad. Keine neue parallele Stem-Engine. Vor Implementierung tatsächliche Pfade und aktuelle Befunde bestätigen.
- Implementierungsplan und ADR erstellen, vorhandene Schnittstellen erweitern statt duplizieren; bestehende Tests und Semantik bewahren; Nicht-Abnahmen nicht als erledigt markieren. Neue Anforderung mit neuer ID und Rückverfolgung zu Spec 12. Specs 20/21 und deren Abnahme bleiben unabhängig.

## 3. Betriebsmodi und automatische Auswahl (FR-H01–H05)

| Modus | Auslöser | Ergebnis / Fallback |
|---|---|---|
| Aus | Benutzer deaktiviert | Original-Mix, keine Modellberechnung |
| Vorberechnet (Prepare) | Einzeltitel, Auswahl, Playlist, Crate, Batch | Vollständig validiertes Paket; offline jederzeit abspielbar |
| Beim Laden (On Load) | Deck lädt Track ohne gültigen Cache | Priorisierte Hintergrundanalyse; Original spielt sofort weiter; Stem-Bedienung erst bei verfügbarem Bereich |
| Live auf Knopfdruck (On Demand) | Erster Mute/Solo/Acapella/Instrumental-Befehl | Modell berechnet benötigten Zeitbereich bevorzugt; Übergabe nach synchronem Buffer-Ready; Original bleibt hörbar, solange nicht bereit |
| Automatisch (Standard) | Kontextbezogen, standardmäßig aktiv | Cache zuerst; dann On Load bei gemessener Freigabe und ausreichend Ressourcen; sonst Original + Hinweis auf Prepare; auf Knopfdruck nur bei Live-Freigabe |

- Globaler Modus einstellbar; optional je Deck bzw. Session überschreibbar. Anzeige tatsächlich verwendeter Modus und Grund (z. B. „Vorberechnet · Cache gültig“ oder „Live nicht verfügbar · Echtzeit-Test nicht bestanden“). User-Override kann Sicherheitsgates nicht umgehen.
- Stem-Buttons während fehlender Daten zeigen ausstehende Aktion und Fortschritt; Abbrechen möglich. Keine unbemerkte Mute-/Solo-Änderung. Bei Deckwechsel, Seek, Loop, Track-Unload oder Modus-Wechsel veraltete Jobs und Befehle mit Generation-ID verwerfen.
- Bei Überlast: zunächst neue Batch-Jobs pausieren, dann Trennjob drosseln oder abbrechen; niemals Audio, MIDI- oder UI-Verarbeitung blockieren. Bei nicht verfügbarem benötigten Bereich kurzer, synchroner Übergang zum Original-Mix ohne Doppel-Signal. Fallback deutlich anzeigen; bei beendetem/defektem Job keine automatische verspätete Mute-Aktion.
- Nutzer kann „nur vorberechnete Stems“ als Auftrittsprofil wählen. Diese Einstellung bleibt gespeichert und funktioniert ohne installiertes Modell, wenn ein gültiges Paket existiert.

## 4. Hardware und Modell-Backend (FR-H06–H09)

- Geräteprofil für CPU/SIMD, Kernzahl, RAM, GPU/VRAM, OS/Architektur, Treiber/Runtime und Audio-Buffer/Samplerate. Keine Erkennung allein aufgrund einer Marketingbezeichnung. Kurzer reproduzierbarer Leistungs- und Audio-Stresstest auf freigegebenem Testmaterial; Freigabe getrennt pro Modus, Backend, Qualitätsprofil und Anzahl aktiver Decks. Bei Wechsel von Modell, Runtime, Treiber oder Audioeinstellung erneute Prüfung. Ergebnis und Begründung sichtbar, manuell erneut testbar.
- Austauschbares lokales Backend: Capability/Probe, Modellmanifest, asynchrone Prepare/Segment-Inferenz mit Fortschritt, Cancel und strukturierter Fehlerursache. Kein Backend im Echtzeit-Audio-Callback. CPU-Pfad, wo kompatibel; GPU optional und plattformspezifisch (Windows/Linux z. B. CUDA bei geeigneter NVIDIA-Hardware; macOS ggf. geeigneter CoreML/Metal-Backend). Keinen Beschleuniger oder Datentyp ohne tatsächlichen Nachweis erzwingen.
- Kandidaten: Demucs und Meta Stem Fission Small als Offline-Auswertung, weitere Modelle für niedrige Latenz nur nach Messung. Modellwahl über Fähigkeiten, lokale Kosten, Lizenz, Qualität und reproduzierbare Benchmarks, nicht fest im Controller verankert. Stem Fission Small wird mit rund 4 GB VRAM bei bfloat16 beschrieben; kein Beleg für Echtzeit oder Eignung des Intel-Mac. Die Python-Referenz ist ein möglicher Proof-of-Concept, kein verpflichtender Runtime-Stack. Entscheidungen vor Integration in ADR dokumentieren; bevorzugt wartbare, paketierbare Anbindung, isolierter Worker/Prozess bei Bedarf, kein Zwang zur Python-Installation für DJs.
- Vor Auslieferung Lizenz der Gewichte, Runtime und Encoder sowie kommerzielle Distribution, Weitergabe, Größen und Plattformkompatibilität verifizieren. Modellpaket mit Hash, eindeutiger Version, optionalem Download nach ausdrücklicher Nutzerentscheidung, lokaler Integritätsprüfung und Entfernen. Keine Uploads von Musiktiteln an Dritte. Kein Streaming-DRM-Umgehen. Nur vom Nutzer bereitgestellte/berechtigte lokale Musik analysieren. Nach Installation offline nutzbar.
- Intel-Mac-Referenz: Prepare-Wiedergabe ohne Inferenz ist die primäre Abnahme. On Load/Live bleiben gesperrt, bis der konkrete Gerätetest bestanden wurde. Legacy-OS-Support separat vom Stems-Spec nachweisen; kein Upgrade allein für Stems erzwingen.

## 5. Cache, Identität, Speicher, Portabilität (FR-H10–H15)

- Original unverändert lassen. Track-ID im vorhandenen Katalog referenziert einen stabilen Medienfingerabdruck (z. B. SHA-256 der Originaldateibytes, optional versionierter Hash kanonisch dekodierter Audiodaten für Metadatenänderungen). Dateiname/Pfad allein ist nie Identität. Schnellcheck über Größe/mtime als Optimierung, bei Zweifel in einem Hintergrundjob vollständigen Hash prüfen. Umbenennen/verschieben bei gleicher Identität = Cache weiterhin gültig; geändertes Audio = neuer Cache; bei unterschiedlichen Encodes nicht blind zuordnen. Mehrere identische Dateien dürfen Speicher gemeinsam nutzen, aber behalten Katalogidentität.
- Cache-Schlüssel: Medienhash + Schema-/Decode-Version + Modell-ID/Gewichte-Hash + Qualitätsprofil/Parameter + Kanal-/Zeitbasis. Alte validierte Pakete nur nach expliziter Kompatibilitätsprüfung wiederverwenden. Modellupdate erzwingt nicht unaufgefordert das Löschen vorhandener Stems.
- Versioniertes Manifest mit Schema, Track-Fingerprint, Modell/Parameter, Originaldauer, Sample-Rate/Kanalzahl, Frame-Anzahl und Offset, Stem-Typen und Hash je Payload, Qualitätsstatus, Erstellungsdatum. Vier ausgerichtete verlustfreie Audio-Payloads (Format nach ADR; WAV/FLAC-Export optional). Keine proprietären Formate kopieren. Speicher-Beispiel: bei vier Stereo-Float32-Stems, 48 kHz, vier Minuten rund 369 MB dezimal unkomprimiert; FLAC kann kleiner sein, abhängig von Material/Format. Größe vor Job schätzen und anzeigen.
- Atomare Paketübergabe aus temporärem Bereich erst nach Hash-, Format-, Längen-/Synchronitätsprüfung. Absturz, Cancel, voller Datenträger, fehlende oder beschädigte Payloads dürfen nicht als „bereit“ erscheinen; temporäre Daten sicher entfernen/wiederaufnehmen. Bei unvollständigem Segmentcache keine Vollständigkeit suggerieren. Konsistenzprüfung bei Import/Reopen.
- Verwaltung: Cacheverzeichnis, Budget, freier Speicher, Auslastung/Prognose nach Auswahl, manuelles Löschen/Neuaufbereiten, optionale LRU-Verdrängung nur für ungeschützte und nicht aktive Pakete. Keine Quelldatei löschen. Gepinnte Auftritts-Playlists schützen. Warnung vor Cache-Limit; nach Cancel keine toten Locks.
- Portables Stem-Paket als versioniertes Bundle (Manifest, vier Stems, optional Original, nur wenn Benutzer dies auswählt; keine absoluten Pfade/Zugangsdaten). Export vorhandenen Transfer-/Set-Mechanismus erweitern. Import in Windows/Linux/macOS gleiche Identität und korrekte Zuordnung, verifizierte Payloads, relativer Pfad, sichere Archivextraktion ohne Path Traversal, kein stilles Überschreiben des Originals, Duplikaterkennung. Bei abweichendem Original keine Zuordnung erzwingen. Bereitstellung vor Gig vollständig offline prüfen.

## 6. Echtzeit-Audio und Ressourcen (FR-H16–H21)

- Vier Stems auf einer gemeinsamen samplegenauen Zeitachse (gleiche Länge, Delay-Kompensation, ein gemeinsamer Playhead). Aufeinander abgestimmte Buffer, Scheduling und zeit-/pitchabhängige Verarbeitung. Play/Pause, Hot Cue, Seek, Loop, Scratch/Jog, Tempo, Keylock, Sync und Deckwechsel behalten Phase und Position. Kein unabhängiges Auseinanderlaufen vier separater Player.
- Vorberechnete Stems effizient streamen/puffern; On Load/Live getrennte Worker mit begrenzten Queues, priorisieren Deck und aktuell benötigtes Fenster, ausreichend Look-ahead, überlappende Inferenzfenster und konsistente Überblendung an Chunk-Grenzen. Kein Blocking, Modell-I/O, Allokation oder Mutex-Warten im Audio-Callback. Sämtliche Analysejobs abbrechbar. Echtzeit-Thread behält Priorität; Audio-Buffergröße und Ressourcenlimit respektieren.
- Live-/On-Load-Modus verarbeitet im Hintergrund segmentweise. Beim noch nicht verarbeiteten Seek-Bereich Original hören oder Zustand transparent als nicht verfügbar markieren; keinen alten Abschnitt weiterverwenden. Vorbereitete und live berechnete Versionen werden nicht blind gemischt, wenn Modelle/Qualität abweichen. Übergang kurzer Gain-Ramp/Überblendung bei exakt gleicher Zeitbasis, ohne Tempo-/Lautstärkesprung.
- Mute/Solo/Gain pro Stem, optional per-Stem FX/PFL gemäß Spec 12; Deck-EQ, Crossfader, Masterlimiter und bestehende Mixer-Regeln erhalten. Ist kein Stem stumm/solo und liegt keine Stem-Veränderung vor, bevorzugt Original-Mix bit-/signalgetreu beibehalten, um Modellartefakte zu vermeiden. Sobald Stem-Edit aktiv, konsistente Summenbildung und Headroom; keine Pegelverdopplung/Clips. Kein unautorisiertes Rendern/Ändern fremder Quellen. Bei gezieltem Solo/Mute verständliche Zustandsmaschine, Wiederherstellen vorheriger Mutes, Acapella/Instrumental als Ein-Knopf-Presets, Rückkehr zum Original jederzeit möglich.
- Überlast-/Fehlersicherheit: Workercrash, Device Change, Audio-Underrun, GPU OOM, inkompatibles Modell, suspend/resume, Moduswechsel, gleichzeitige Decks mit Cache und ohne Cache. Abspielbare Tracks bleiben unabhängig von KI-Fehlern verwendbar. Fehler isolieren, Retry nur bewusst; keine unerwartete Analyse nach Abbruch. Alle Metriken lokal; keine sensiblen Pfade oder Audioinhalte in Telemetrie.
- Zwei-Deck und Vier-Deck Lastprofile separat testen, vorhandene 2/4-Deck-Unterstützung nicht umgestalten. Mode Gate berücksichtigt maximale gleichzeitige Jobs und tatsächlich aktives Audio-Setup.

## 7. Bedienung und Workflow (FR-H22–H27)

**Library / Prepare:** Filter „Stems: Bereit / Teilweise / Nicht vorbereitet / Warteschlange / In Arbeit / Fehler / Veraltet“; Kontextmenü Stem-Vorbereiten, Auswahl/Playlist/Crate als Batch, Fortschritt pro Titel und gesamt, Schätzung und Speicher, pausieren/abbbrechen, Priorität ändern, vorbereitete Tracks filtern, Paket exportieren/importieren, Cache verwalten. Normaler BPM/Key/Beatgrid-Analysejob getrennt, kein unbeabsichtigter Stem-Job in Spec 21-Zeitmessung. Optional bei Import anbieten, standardmäßig kein stilles Rendern der ganzen Bibliothek.

**Performance:** pro Deck sichtbare vier Stems (Vocals, Drums, Bass, Other), klarer Zustand Bereit/Analyzing/Unavailable/Muted/Solo mit Text und Symbol zusätzlich zu Farbe; übersichtliche Wellenform-/PFL-/FX-Optionen gemäß Spec 12; direktes Zurück zum Original. Anzeige tatsächlicher Modus und Restwartezeit nur als Schätzung. Tastatur und UI unabhängig von Controller nutzbar, bedienbar und in bestehenden Sprachen lokalisiert.

**Denon DN-MC4000:** zusätzlicher umschaltbarer Stem-Pad-Modus, beidseitig:
1. Pad 1 Vocals an/aus; 2. Pad 2 Drums an/aus; 3. Pad 3 Bass an/aus; 4. Pad 4 Other an/aus.
2. Vorgeschlagene Modifier-Kombination Shift+Pad-Mode oder konfigurierter Moduswechsel (vor Implementierung MIDI-Tabelle und bestehende Hot-Cue/Sampler-/Shift-Funktionen prüfen). Keine belegte Aktion überschreiben. Solo optional Shift+Pad, sofern konfliktfrei. Softwarezustand und LEDs synchron, eindeutig für Bereit/Stumm/Solo/Analyse; Farben nur soweit Hardware unterstützt. Pad-Modus pro Deck eindeutig, Rückkehr zu Hot Cue/Sampler ohne Nebenwirkung.
3. MIDI-Learn bzw. bestehendes universelles Mapping für weitere Controller; keine Denon-Abhängigkeit, unterschiedliche Padanzahlen, Hotplug und Wiederverbindung. Nicht als hardwareseitige KI-Trennung verkaufen.

## 8. Messbare Abnahme (SC-H01–H14)

Die folgenden Zahlen sind neue vorgeschlagene Engineering-Abnahmeziele, keine bereits erzielten Benchmarks. H0 bestätigt das Testprotokoll; Änderungsbedarf mit Yovanny abstimmen, nicht stillschweigend Schwellen senken. Für jeden Lauf Hardware, Betriebssystem, Modell/Hash, Backend, Sample-Rate, Buffer, Anzahl Decks/Jobs, cold (Modell nicht geladen), warm (geladen, kein Cache), cache-hit, Korpus und Versionsstand angeben. Latenz tatsächlich am Audioausgang messen, nicht nur UI-/MIDI-Event. p95 und Maximum bei ≥30 Wiederholungen, mindestens zwei unterschiedliche Tracktypen; keine Messung aus UI-Schätzung.

| ID | Abnahmekriterium |
|---|---|
| SC-H01 | Prepare/Batch ≥20 lokale Testtracks; Progress und Cancel korrekt; Original unverändert; Neustart liest gültige Pakete ohne Inferenz. |
| SC-H02 | Vier Dateien/Buffers mit korrektem Hash, identischer Sample-Rate, Länge/Zeitbasis; kontrollierter Impuls-/Referenztest ohne messbaren relativen Drift (Ziel max. 1 Sample), auch nach Seek/Loop, Tempo und Keylock. |
| SC-H03 | Vorberechneter Stem-Pad-Befehl bis erste hörbare Änderung: p95 ≤50 ms, max. ≤100 ms unter deklarierter Last; mit und ohne MC4000 messen. |
| SC-H04 | Laden mit Cache: Track normal abspielbar, Stems verfügbar ohne Modellstart; zusätzliches Delay p95 ≤250 ms ab regulärer Deck-Bereitschaft auf Referenzgerät; vorhandene Wiedergabe darf nicht warten. |
| SC-H05 | On Load warm ohne Cache: erstes bereit nutzbares Zeitfenster p95 ≤2 s ab Deck-Laden; keine Blockade von Play; Ziel vollständiger 4-Minuten-Track ≤60 s auf als On Load freigegebener Referenzhardware. Cold Start separat; bei nicht bestandenem Gate Modus sperren oder eindeutig als Prepare verwenden. |
| SC-H06 | On Demand warm ohne vorbereiteten Cache: vom Pad-Druck bis hörbarer, synchroner Stem-Aktion p95 ≤1 s, max. ≤2 s auf dafür freigegebener Hardware; Audio bleibt bis dahin original. Modell-Cold-Start separat anzeigen/messen. Segment-Inferenz nachhaltig schneller als Wiedergabe (RTF ≤0,8 inklusive Dekodieren/Übergabe unter deklarierter Deck-Last), sonst kein Live-Gate. Nach Sprung zu unberechnetem Bereich korrekte Anzeige/Fallback, keine alte Stem-Position. |
| SC-H07 | Mindestens 60 Minuten tatsächliche 2-Deck-Wiedergabe pro freigegebenem Modus mit wiederholtem Track-/Pad-/Loop-/Seek-Wechsel und Hintergrundjobs: null beobachtete Audio-Underruns/Dropouts, Clipping oder falsche Deck-Zuordnung; Audio-Callback-Deadline und CPU/RAM/VRAM protokollieren. 4-Deck-Test analog je unterstütztem Modus; für Auftrittsprofil zusätzlich 4-Stunden-Dauertest. Keine Freigabe einer ungetesteten Kombination. |
| SC-H08 | Realer DN-MC4000: vier Pads je Deck korrekt; LED-Rückmeldung, Mode-/Shift-Wechsel ohne Hot-Cue-/Sampler-Fehlauslösung; Solo/Mute, beide Decks unabhängig, Hotplug und PFL/Master physisch verifizieren. Generischen MIDI-Mapping-Test mit zweitem Profil/Fixture. |
| SC-H09 | Windows→Intel-Mac offline, Windows↔Linux/macOS und mindestens ein Apple-Silicon-Test soweit offiziell unterstützt: Paket export/import, verschobene Datei korrekt zugeordnet, beschädigter Hash und geändertes Original abgewiesen; ohne KI-Backend/Internet abspielen. Tatsächlicher 2014-Mac + Denon + PA/Headphone Test; OS-Kompatibilität/Buffer dokumentieren. |
| SC-H10 | Hardware-Auto-/Manual-Gate: schwaches/fehlendes Backend, Leistungstest nicht bestanden, OOM, Ressourcenabfall, manuelle Wahl, Wechsel zwischen Modi. Original ohne hörbaren Aussetzer, richtige Meldung und keine erzwungene Live-Berechnung. |
| SC-H11 | Qualitätsvergleich auf mindestens 12 Testtracks mit rechtmäßig verfügbaren Einzelspuren bzw. eigenen Mixen (Latin: Merengue/Bachata/Salsa/Reggaetón sowie Pop/Rock, verschiedene Vocals/Hall/Tempo). Reproduzierbaren objektiven Vergleich (z. B. SI-SDR je Stem gegen Referenz) und A/B-Hörtest bei gleichem Pegel protokollieren: Bleed, Transienten, Bass, Groove, Vocal-Klarheit, Chunk-Grenzen. Offline- und Live-Profil getrennt gegen Referenzbaseline; verbindliche Qualitätsgrenze in H0 festlegen, keine Behauptung perfekter Trennung. Bei hörbar unbrauchbaren Profilen keine Freigabe. |
| SC-H12 | Budget/Eviction, geschützte Playlists, fehlerhafter/abgebrochener Export, Strom-/Prozessabbruch, Cache-Inkonsistenz, Modifikation des Originals, mehrere identische Dateien, fehlende Dateien und Disk Full. Kein Originalverlust; keine falsch als bereit markierten Pakete. |
| SC-H13 | Lizenz- und Verteilungsnachweis aller ausgelieferten Gewichte/Runtimes; offline nach verifizierter Installation; keine unerwarteten Downloads/Uploads. Reproduzierbares Build-/Installationspaket der tatsächlich unterstützten Plattformen, keine stillen Abhängigkeiten. |
| SC-H14 | Bestehende Library/Prepare/Auto Play, Hot Cues/Beatgrid, Mixer, Crossfader, Controller und normaler Audiomodus regressionsfrei; Projekt-CI, Unit-, Integrations-, GUI- und Native-Smoke-Tests. Bestehende Specs 12, 20 und 21 getrennt ausweisen; ungetestete Hardware ausdrücklich offen lassen. |

Für SC-H05/H06 ist die Vollanalysezeit nicht die Steuerlatenz. On Demand darf nur als live bezeichnet werden, wenn ein warmes Modell ohne vorberechneten Cache am tatsächlich spielenden Deck und unter Audio-Last den definierten Pad-Test besteht. Eine Cache-Demo ist kein Live-Test.

## 9. Implementierung in kleinen abnehmbaren Etappen

| Gate | Inhalt | Abnahme |
|---|---|---|
| H0 | Bestandsaufnahme/ADR/Modelle und Lizenz, Plattformmatrix, Referenzkorpus, Testharness | Keine doppelte Architektur; Messung reproduzierbar; notwendige Freigaben dokumentiert |
| H1 | Lokales Offline-Backend, echtes 4-Stem-Paket, Batch, Cache-Identität, Import/Export | SC-H01/02/09/11/12/13 für Prepare |
| H2 | Stem-Mixer, UI, Controller-Mapping, Prepare-Wiedergabe | SC-H03/04/07/08 auf tatsächlicher Hardware; Intel-Mac offline zuerst |
| H3 | On Load, Auto-Policy, Ressourcen- und Fehlerschutz | SC-H05/07/10 inklusive Cold/Warm, Seek |
| H4 | On Demand, Segment-Pipeline, Modellprofil/Device-Gates | SC-H06/07/10/11 ohne Cache, A/B Qualität; Plattformmatrix |
| H5 | End-to-End-Abnahme, Upgrade, Doku, Releasefähigkeit | SC-H01–H14 inkl. 2/4-Deck und physische Hardware; keine pauschale Freigabe bei fehlendem Nachweis |

Jedes Gate mit klaren Task-IDs, betroffenen Pfaden, tatsächlichen Befunden, Testbefehlen und Ergebnissen dokumentieren. Nach H2 muss Prepare auch unabhängig von H3/H4 auslieferbar sein; Live wird nicht als implementiert markiert, bis H4 wirklich abgenommen ist. Nutzer kann später alle drei Modi verwenden, wenn das gewählte Gerät sie unterstützt.

## 10. Offene Entscheidungen vor Umsetzung

- Exakter neuer Spec-Ordner und Nummer nach aktuellem Checkout; Abgrenzung zum bestehenden Spec 12 und tatsächlicher Status.
- Plattform-/OS-Matrix und konkrete Hardware für Live-Messungen; alter Mac: installierte OS-Version, CPU/RAM und aktuelle lauffähige DrDJPro-Version, Windows/Linux-Geräte konkret erfassen.
- Modell-/Formatwahl, Qualitätsgrenze und sichere Verteilung nach Vergleichsmessungen und Lizenzprüfung. Falls ein Modell eine Zielplattform nicht unterstützt, alternative kompatible Implementierung oder dokumentiertes Plattform-Gate, kein stillschweigender Ausschluss.
- Tatsächliche MC4000-Umschaltgeste nach MIDI-Konflikttest. Cache-Budget und bevorzugte Transfermethode (USB/externe SSD, bestehender Set-Export, lokaler Transfer); keine ungeforderte Cloud-Synchronisierung.

## 11. Referenzen

- [Bestehender Implementierungsplan](https://github.com/yovannyr/DrDJPro/blob/main/docs/specs/IMPLEMENTATION_PLAN.md)
- [Audit-Register](https://github.com/yovannyr/DrDJPro/blob/main/docs/specs/G01_AUDIT_STATUS.json)
- [MC4000-Mapping](https://github.com/yovannyr/DrDJPro/blob/main/src/mc4000.rs)
- [Serato: drei Auslöser zur Stem-Vorbereitung](https://support.serato.com/hc/de/articles/5700969287183-Tracks-f%C3%BCr-die-Verwendung-mit-Stems-vorbereiten)
- [Engine DJ: vorberechnete Stems auf Standalone-Hardware](https://enginedj.com/stems)
- [Engine DJ 5.0: On-device Rendering RANE SYSTEM ONE](https://support.enginedj.com/support/solutions/articles/69000878658-engine-dj-5-0-release-notes)
- [Meta Stem Fission – Code und Anforderungen](https://github.com/facebookresearch/stem-fission)
- [Stem Fission Modellkarte](https://huggingface.co/facebook/stem-fission)

**Codex-Auftrag nach Freigabe:** Dieses Dokument in die bestehende Spec-Struktur übernehmen, mit H0 beginnen, nachgewiesenen Bestand wiederverwenden, alle Gates mit echten Abnahmetests nachweisen. Keine ungetesteten Hardwareergebnisse erfinden; keine separate KI-Cloud, keine automatische Änderung laufender Arbeit oder der Specs-20/21-Überwachung.
