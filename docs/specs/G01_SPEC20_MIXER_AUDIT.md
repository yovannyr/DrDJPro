# G01 – Einzelabgleich Spec 20: Multi-Deck Control

Quellstand `01b3eb1`, statischer Abgleich am 08.11.2026. [Spec 20](20-multi-deck-control/spec.md) und [Register](SPEC_REQUIREMENTS_MATRIX.md) enthalten den vollständigen Wortlaut. Der letzte dokumentierte Workspace-Test auf `b783a98` bestand mit 504 Tests und sechs ignorierten Tests; spätere Commits änderten Dokumentation. Hardware, Hörergebnis und Laufzeitgrenzen sind nicht abgenommen.

### Lokaler Implementierungsstand vor gemeinsamer Abnahme

| Anforderungen | Desktop- und Audiopfad |
|---|---|
| FR-001/013 | Vierdeckmodus mit zwei zusätzlichen, separat ladbaren Ausspielern C/D für Mono-/Stereo-Dateien oder ausgewählte Bibliothekstitel. A/B und C/D teilen Ausgangstakt und Mastersumme. C/D lassen sich unabhängig starten und pausieren. Umschalten auf zwei Decks pausiert C/D und gibt dessen Solo-/PFL-Einfluss frei. Ein laufendes Zieldeck ist gegen Überladen geschützt. [Audio](../../src/playback/extra_decks.rs) · [Ladesteuerung](../../src/controller/extra_decks.rs) |
| FR-002/003/004 | Vier Kanalfader, getrennte Trim-Regler (−12 bis +12 dB) und je drei EQ-Bänder. Die Mitte des jeweiligen EQ-Reglers ist neutral, die Endpunkte liegen bei −24 und +12 dB. „Gain speichern“ legt einen bibliotheksbezogenen Wert pro kanonischem Dateipfad ab. Nach einem Umbenennen ist eine erneute Zuordnung erforderlich. Späte Leseergebnisse überschreiben weder einen inzwischen ersetzten Track noch einen zwischenzeitlich anders eingestellten Trim. [EQ-Skala](../../ui/mixer-scale.slint) · [Trackspeicher](../../src/controller/track_gain.rs) |
| FR-005/006/007/015 | Links, Mitte und Rechts, Mute und Mehrfach-Solo werden für alle gerade freigegebenen Decks gemeinsam ausgewertet. Center umgeht den Crossfader. „Alle Solos aufheben“ berücksichtigt alle vier Kanäle. Der Kopfhörervorhörabgriff liegt vor dem Kanalfader. [Routing](../../src/playback/mixer_routing.rs) |
| FR-008/009/010/011/012 | Der Masterpegel wirkt vor dem Master-Meter. Eine 5-ms-Rampe glättet Änderungen. Ein stereoverknüpfter Peak-Limiter begrenzt das logische Programmpaar vor dem physischen Ausgang, mit sofortiger Pegelreduktion und höchstens 50 ms Erholung. Der getrennte Kopfhörerausgang bleibt unabhängig. Kanal-Peaks stehen für A–D zur Verfügung, C/D-PFL verwendet den vorhandenen Cue-/Master-Mix. Für unabhängiges Vorhören sind eine verfügbare Vierkanalausgabe und getrennte Ausgangspaare erforderlich. [Master](../../src/playback/master_output.rs) · [C/D-Bedienung](../../ui/extra-mixer.slint) |
| FR-014/016/017 | Einzelreset setzt Fader, Trim/EQ, Zuweisung und Mute/Solo zurück und deaktiviert PFL. Transport bleibt erhalten. Der Aktivindikator berücksichtigt Wiedergabe, Routing und Masterpegel. Die Mixerparameter einschließlich C/D werden beim regulären Schließen in der Bibliotheksdatenbank gesichert. Ein ungültiger oder zwischenzeitlich geänderter Mixer-Datensatz wird nicht überschrieben. C/D-PFL wird nach Gerätewechsel erneut gewählt. [Mixer-Sitzung](../../src/library_store/mixer_session.rs) |

Die zusätzliche C/D-Infrastruktur legt PCM erst beim Laden an. Ein gemeinsamer C/D-Ladeauftrag begrenzt paralleles Dekodieren. Pro vorbereitetem Track gilt weiterhin das vorhandene PCM-Limit von 256 MiB. Bei geladenen C/D können damit bis zu 512 MiB zusätzlicher PCM-Arbeitsspeicher sowie Analyse-/Rendererinformationen belegt sein, zusätzlich zu temporären Ladepuffern. Der Masterpfad puffert höchstens den rechten Wert des aktuellen Stereoframes. Die C/D-Mixerfunktion deckt die Transport- und Mixeranforderungen dieser Spec ab. Hot Cues, Scratching, Deck-FX und MC4000-Transportbelegung verbleiben auf A/B. Die Desktop-Sitzung speichert die C/D-Mixerparameter, nicht die C/D-Audiodateien.

Die Wirkungen von Master und PFL auf tatsächliche Ausgangspaare, Pegelwarnungen, Filter-/Limiterklang, vier gleichzeitig laufende Tracks, CPU, Such-/Ladezeiten und alle SC-Kriterien bleiben zur gemeinsamen Laufzeitabnahme offen. Regressionen zu Vierdecktransport/Solo, Master/PFL-Trennung und sitzungsübergreifendem Track-Gain liegen als Quelltext vor. Builds, Tests und CI wurden in dieser Arbeitsphase ausgesetzt.

### Historischer Abgleich vom 08.11.2026

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | Vorhandenes Programm verwendet Deck A/B; Vierdeckmodus und Umschaltung sind nicht nachgewiesen. |
| FR-002 | Teilweise | Faderpfade für zwei Decks in [controller.rs](../../src/controller.rs) und [app.slint](../../ui/app.slint); vier unabhängige Kanäle fehlen als Nachweis. |
| FR-003 | Teilweise | `EqSettings`, DSP und `eq_frequency_response_trim_and_neutral_are_measured` in [mixer_dsp.rs](../../src/mixer_dsp.rs); GUI-Test `eq_gui_routes_both_decks_resets_and_preserves_transport_and_faders`. Vier Kanäle und vollständige Spec-Skalierung prüfen. |
| FR-004 | Teilweise | Gainsteuerung und [cue_bus.rs](../../src/cue_bus.rs) sind für bestehende Decks vorhanden; vier unabhängige Kanäle und geforderte Skalierung nicht nachgewiesen. |
| FR-005 | Teilweise | Crossfader für bestehende Decks vorhanden; frei zuweisbares Left/Center/Right-Routing pro Deck ist nicht nachgewiesen. |
| FR-006 | Offen | Separater Mute-Button je Kanal ist nicht als vollständige Funktion nachgewiesen. |
| FR-007 | Offen | Separater Solo-Button je Kanal ist nicht als vollständige Funktion nachgewiesen; Kopfhörer-Cue ist nicht automatisch Solo. |
| FR-008 | Teilweise | Masterpegelsteuerung ist im bestehenden Zweideckmixer vorhanden; exakte Skalierung und Persistenz gesondert prüfen. |
| FR-009 | Teilweise | [output_routing.rs](../../src/output_routing.rs) enthält Cue/Master-Mix und Test `headphone_gain_mix_ramp_is_stereo_coherent_and_leaves_master_untouched`; reale vierkanalige Kopfhörerabnahme offen. |
| FR-010 | Teilweise | Deck-Meter und MC4000-Feedback sind für bestehende Decks vorgesehen; Vierkanalabdeckung und Hardwareverhalten prüfen. |
| FR-011 | Teilweise | Master-Meterpfad existiert; Genauigkeit, Aktualisierungsrate und tatsächliche Hardwareanzeige gesondert messen. |
| FR-012 | Offen | Ein spezifizierter Master-Limiter mit Clippingverhinderung ist nicht nachgewiesen; Headroom und Meter sind kein Limiter. |
| FR-013 | Teilweise | Bestehende Decks speisen den Mixer; frei zuordenbares Vierdeck-Kanalrouting ist nicht belegt. |
| FR-014 | Teilweise | Der Test `eq_gui_routes_both_decks_resets_and_preserves_transport_and_faders` betrifft EQ-Reset; vollständiger Kanalreset aller Spec-Parameter ist nicht nachgewiesen. |
| FR-015 | Offen | Eine Solozustandsverwaltung samt Clear Solos ist nicht nachgewiesen. |
| FR-016 | Offen | Die spezifizierte kombinierte Anzeige für spielend, nicht stumm und hörbar ist nicht vollständig nachgewiesen. |
| FR-017 | Offen | Persistenz sämtlicher geforderter Mixerparameter über Neustart und Migration ist nicht vollständig nachgewiesen. |

SC-001–008 bleiben offen, bis Umschalt-/Reglerzeiten, Meterrate, Vierdeck-CPU, Limiter und Crossfader mit dem definierten Aufbau gemessen und subjektive Übergänge abgehört sind. Bestehende DSP- und GUI-Tests sind ein Teilnachweis, kein Vierdeck- oder End-to-End-Latenznachweis.

Der [Messplan](G01_SPEC19_20_21_MEASUREMENT_PLAN.md) konkretisiert die acht Mixer-Kriterien.
