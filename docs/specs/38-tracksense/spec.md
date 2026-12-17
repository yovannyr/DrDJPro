# Spec 38 – TrackSense für lokale Musik in Dr. DJ Pro

**Stand 17. Dezember 2026 · Lokale Implementierung auf `codex/tracksense-spec` · [Ausgangspunkt nach PR #34](https://github.com/yovannyr/DrDJPro/commit/2f9a708e6ae673989012e7d07cb19be8956bbeda)**

**Wo stehen wir?** TS-01 bis TS-12 sind in der Arbeitskopie umgesetzt. Der [Praxisablauf](../../handbuch/04a-tracksense.md) führt vom Abschnittszähler zur Live-Warteschlange. Die Angaben zum Bestand in den einzelnen Schritten beziehen sich auf den Ausgangspunkt. **TS-01 ist lokal abgenommen.** Die [Wiederholung von F2](TS-00-F2.md) bestätigt die Restsekunden beider Decks im Softwaremixer und in der Windows-App. **Die [Untersuchung zu TS-02](TS-02-F2.md) ist lokal abgeschlossen.** Der frühere Stillstand von 5,5 s ließ sich nicht reproduzieren. Die Anzeige aktualisierte sich unter Last zeitweise verzögert. **[TS-03 hat die lokale F4-Prüfung bestanden](TS-03-F4.md).** Alle 738 geprüften Entscheidungen stimmen nach der Korrektur mit den Sollwerten überein. **[TS-04 hat die lokale F1- und F3-Prüfung bestanden](TS-04-F1-F3.md).** Nach der Korrektur ergeben sich auch mit Randstille sieben und 13 Takte. **[TS-05 hat die lokale F4-Prüfung bestanden](TS-05-F4.md).** Beide Tonartwechsel liegen bei 24,000 s. Die Auswahl der Übergänge und der gespeicherte Trim stimmen mit den Sollwerten überein. **[TS-06 hat die lokale Funktionsprüfung mit F1 und F3 bestanden](TS-06-F1-F3.md).** Die letzte Taktzahl am rechten Waveform-Rand ist im F3-Beispiel abgeschnitten. **[TS-07 hat die lokale F5-Prüfung bestanden](TS-07-F5.md).** Alle zwölf eigenen Test-Cues blieben beim Wechsel zur Automatik, beim Neuladen und nach Neustart unverändert. **[TS-08 hat die lokale F1- und F3-Prüfung bestanden](TS-08-F1-F3.md).** Die Phrasenübersicht war nach der Korrektur bei allen zwölf Öffnungen ohne Neustart bereit. **[TS-09 hat die lokale F1- und F6-Prüfung bestanden](TS-09-F1-F6.md).** Alle 161 Messfälle bestanden. Beim Vormerken verschiebt sich in der Windows-App zeitweise das Bedienfeld. **[TS-10 hat die lokale F3- und F6-Prüfung bestanden](TS-10-F3-F6.md).** Nach der Korrektur stimmten bei allen 52 Sprüngen der aktive Abschnitt, das nächste Ziel und der Ausgabeframe. **[TS-11 hat die lokale F5-Prüfung bestanden](TS-11-F5.md).** Nach der Korrektur beginnen alle 54 WAV-Ausschnitte im richtigen Frame. Der Master blieb unverändert. **[TS-12 hat die lokale Prüfung am Softwaremixer bestanden](TS-12-F1-F3-F5.md).** Die direkten Wechsel verliefen lückenlos und der letzte Titel hielt die markierte Randstille ein. **[TS-13 hat die Windows-Wiederholung bestanden](TS-13-F1-F6.md).** Die [drei lokalen Korrekturen](https://github.com/yovannyr/DrDJPro/commit/6a8aee3b0177bf85bc767bd4e537e8d345332cdc) sind auf `codex/tracksense-spec` veröffentlicht. Die plattformübergreifende Abnahme steht aus. Zielgerät, Referenz, unabhängige Annotation, ausstehende native Sicht- und Hörprüfungen sowie Factory bleiben offen.

**Ziel für den DJ.** Auf A läuft das Outro. Der DJ sieht, dass noch acht Takte bleiben, hört einen passenden Einstieg für B vor und richtet dessen Intro so aus, dass beide Abschnitte gemeinsam enden. Er kann den Start vormerken, die Vormerkung zurücknehmen oder den Übergang selbst spielen. Seine eigenen Cues und Grid-Korrekturen bleiben erhalten.

**Beispiel am Pult.** Ein Outro hat 16 Takte und besteht aus zwei Phrasen zu acht Takten. Bei 120 BPM im 4/4-Takt gilt am jeweiligen Taktanfang folgende Anzeige.

| Position im Outro | Rest bis Phrasenende | Rest bis Abschnittsende | Spielzeit bis Abschnittsende |
|---|---:|---:|---:|
| 1/16 | 8 Takte | 16 Takte | 32 s |
| 8/16 | 1 Takt | 9 Takte | 18 s |
| 9/16 | 8 Takte | 8 Takte | 16 s |
| 16/16 | 1 Takt | 1 Takt | 2 s |

Der laufende Takt zählt mit. Am Übergang von Takt 8 zu 9 springt nur der Phrasenzähler zurück. Der Abschnittszähler wechselt von `−9` auf `−8`. Das Beispiel zeigt den Unterschied zwischen dem Phrasenzähler und dem [Phrase Meter](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/song-sections/phrase-meter).

## Reihenfolge und Fortschritt

Die Tabelle zeigt die fachliche Reihenfolge. Die Spalte „Braucht“ nennt die Voraussetzungen für jeden Schritt. Ein Klick auf die Nummer führt zur Anforderung und zur Abnahme. Vorhandenes Verhalten, das den Vergleich besteht, bleibt erhalten.

| Schritt | Ergebnis für den DJ oder das Projekt | Braucht | Stand |
|---|---|---|---|
| [TS-00](#ts-00) | Vergleich mit denselben Titeln und Einstellungen reproduzierbar machen | Zugang zur jeweiligen Referenz für native Vergleiche | [F2 lokal gemessen](TS-00-F2.md), native Vergleiche offen |
| [TS-01](#ts-01) | Restsekunden folgen dem tatsächlichen Decktempo | PR #34, F2, P22b.1 | [Guide](../../../src/controller/phrase_guide.rs) · [F2 im Softwaremixer und in der Windows-App bestanden](TS-00-F2.md) |
| [TS-02](#ts-02) | Stillstand von Aufnahme, Anzeige oder Wiedergabe unterscheiden | TS-01 | [F2 lokal untersucht](TS-02-F2.md) · 5,5 s nicht reproduziert, längstes UI-Intervall 507 ms |
| [TS-03](#ts-03) | Lokaler Energieabstand, Warnung und Toleranz | TS-00, TS-02 | [Ranking](../../../src/controller/phrase_guide/ranking.rs) · [F4 lokal bestanden](TS-03-F4.md) |
| [TS-04](#ts-04) | Gemeinsames Raster für Takt, Phrase und Abschnitt | TS-00 | [Abschnitte](../../../src/track_structure.rs), [Raster](../../../src/controller/phrase_guide/analysis.rs) · [F1 und F3 lokal bestanden](TS-04-F1-F3.md) |
| [TS-05](#ts-05) | Lokale Tonart und Lautheit am gewählten Übergang | TS-03, TS-04 | [Passagen](../../../src/controller/phrase_guide/measurements.rs) · [F4 lokal bestanden](TS-05-F4.md) |
| [TS-06](#ts-06) | Abschnitte sehen, korrigieren, anspringen und wiederholen | TS-04 | [Editor](../../../src/controller/phrase_guide/editor.rs), [Speicherung](../../../src/library_store/track_structure.rs) · [F1 und F3 lokal geprüft](TS-06-F1-F3.md) |
| [TS-07](#ts-07) | Automatische Cues je Deck und für Playlists | TS-06 | [Pads und Presets](../../../src/controller/auto_cues.rs), [Stapel](../../../src/controller/auto_cues/batch.rs) · [F5 lokal bestanden](TS-07-F5.md) |
| [TS-08](#ts-08) | Abschnittszähler, Phrase Sync und Pre-Align auf A/B | TS-01, TS-05, TS-06 | [Anzeige](../../../ui/phrase-guide.slint), [Sync](../../../src/controller/phrase_guide/controls.rs), [Ausrichtung](../../../src/controller/phrase_guide/editor.rs) · [F1 und F3 lokal automatisiert bestanden](TS-08-F1-F3.md) |
| [TS-09](#ts-09) | Aktionen zur musikalischen Grenze vormerken | TS-06, TS-07, TS-08 | [Warteliste](../../../src/controller/section_jump/queue.rs), [Transport](../../../src/playback/section_actions.rs), [Renderer](../../../src/deck_render.rs) · [F1 und F6 lokal bestanden](TS-09-F1-F6.md) |
| [TS-10](#ts-10) | Abschnitte live verketten, umordnen und loopen | TS-09 | [Live Remix](../../../src/controller/remix/edit.rs), [Bedienung](../../../ui/section-queue.slint) · [F3 und F6 lokal bestanden](TS-10-F3-F6.md) |
| [TS-11](#ts-11) | Treffer vorhören und passenden Folgetitel finden | TS-05, TS-06 | [Vorhören](../../../src/controller/auto_cues/preview.rs), [Treffer](../../../src/controller/set_planning/playlist/recommendations.rs) · [F5 lokal bestanden](TS-11-F5.md) |
| [TS-12](#ts-12) | Übergänge automatisch spielen und manuell übernehmen | TS-08, TS-09, TS-11 | [Live-Queue](../../../src/controller/auto_queue.rs), [Mixpunkte](../../../src/controller/auto_queue/transition.rs) · [F1, F3 und F5 lokal bestanden](TS-12-F1-F3-F5.md) |
| [TS-13](#ts-13) | Gesamtabnahme auf Zielhardware und Dokumentation | TS-00 bis TS-12 | [Praxisbeispiel](../../handbuch/04a-tracksense.md) · [Windows-Wiederholung bestanden, Gesamtabnahme F1–F6 offen](TS-13-F1-F6.md) |

**Lokale Festlegungen für die Abnahme**

- Die Struktur gruppiert gleich klassifizierte benachbarte Phrasen. Geteilte Abschnitte bleiben im manuellen Stand getrennt. Unklare Stellen bleiben editierbar. Die automatische Trim-Erkennung wertet Randstille aus. Kurze Musikfragmente und Instrumentalpassagen lassen sich manuell kennzeichnen. Ein Gesangsdetektor gehört nicht zur Erkennung.
- Manuelle Abschnitte liegen versioniert und getrennt von den Cues in der Bibliothek. Der Schlüssel verwendet den normalisierten Pfad, die Projektion prüft die Dauer. Auf A/B vergleicht der Guide zusätzlich eine Signatur aus 16 kurzen Stichproben der geladenen Audiodaten. Änderungen außerhalb dieser Stellen können unbemerkt bleiben. Für ungeladene Titel stehen nur die Bibliotheksdaten zur Verfügung. Ein anderes Grid ändert die angezeigten Takte und erhält die gespeicherten Millisekunden.
- Energie wird direkt am letzten Takt vor dem Ausstieg und am ersten Takt des Einstiegs verglichen. Die einstellbare Grenze schließt Gleichheit ein. Ab 40 Prozentpunkten greift zusätzlich die Warnung. Der Verlauf der benachbarten Takte beeinflusst die Bewertung der Überblendung.
- Die Ausrichtung erfordert gleichmäßiges Tempo, passende Taktarten und Vorlauf. Sie verschiebt das Zieldeck ohne automatischen Start. Bei vorgemerkten Aktionen hat das aktive Loop-Ende Vorrang. Die Folge verwendet den vorhandenen Renderpfad. Bei höchstens 5 ms Vorlauf lehnt die interaktive Vormerkung den Auftrag ab. Bei einer verpassten Grenze kann die nächste Aktion entfallen.
- A/B beziehen die aktuelle Deckstruktur ein. Die automatischen Cues auf C/D verwenden die gespeicherte Analyse. Für Regelentwürfe zählen pro Pad der häufigste Typ mit Vorkommen und der Median der zugehörigen Positionen. Manuelle Cues bleiben separat.
- Bei positiver Blenddauer aktualisiert die Steuerung Start und Fader im Steuerungstakt auf Basis der Ausgabeframes. Bei 0 s schaltet der Audiopfad ein rechtzeitig vorbereitetes Zieldeck und den Master gemeinsam am geplanten Ausgabeframe um. Auto-BPM bereitet das pausierte Ziel vor. Die CSV erfasst den gerenderten Stand und die gemeldeten Streamfehler. Für den Vergleich mit einer Bildschirmaufnahme muss deren Zeitachse separat zugeordnet werden.

**Umfang.** Maßstab ist das beobachtbare Verhalten von [TrackSense in djay Pro 6](https://www.algoriddim.com/tracksense) mit lokalen Dateien und Verarbeitung auf dem Gerät. Primärreferenz ist macOS. Ergebnisse unter Windows werden separat erfasst. Streaming, externe Kataloge und zusätzliche Controller-Anbindungen liegen außerhalb dieser Ausbaustufe. Dr. DJ Pro verwendet eigene Oberflächen, Texte, Algorithmen und Daten. Neue Modelle, Training oder der Austausch eines Bestandssystems benötigen eine eigene Entscheidung.

### Was vor der Freigabe offen ist

Die TS-Nummern gliedern diese Spec. Für die Software Factory gelten die Abhängigkeiten im [Umsetzungsplan](../IMPLEMENTATION_PLAN.md#L278) und im [Register](../FACTORY_SLICES.json#L3624). Der Merge von PR #34 belegt einen Teil von FR-022-008. P22b.1 und Q22 bleiben offen.

1. **G01 klären.** Der [Fortschrittstext](../IMPLEMENTATION_PLAN.md#L5) führt G01 und P22a als erledigt. Der [Nachtrag vom 13. Dezember](../G01_ADVANCED_FEATURES_AUDIT.md#L74) hält die fehlenden Abschlussnachweise fest. Beim Erstellen dieser Spec meldete `factory.py next` nur G01. Die [offenen Entscheidungen und Einzelprüfungen](../G01_DECISIONS_AND_MEASUREMENT.md#L69) zuerst mit den vorhandenen Belegen abgleichen.
2. **P22a nachweisen.** Die vorgelagerten Abhängigkeiten und die drei Teilschritte P22a.1–3 anhand ihrer Abnahmekriterien abschließen. Für P22b.1 verlangt das Register den Abschluss von P22a.
3. **TS-01 mit P22b.1 lokal abgenommen.** [Ausgangsmessung, Wiederholung und Sichtprüfung von F2](TS-00-F2.md) liegen vor. Der Vergleich mit djay steht separat aus.

| Bestehender Auftrag | Beitrag dieser Spec | Offener Nachweis |
|---|---|---|
| P22a.1–3 · FR-022-001 bis 007 | TS-04, TS-06 und TS-08 nutzen Analyse, Ranking, Darstellung und Sync | Datenherkunft und ausführbarer Bedienweg für jeden Modus |
| P22b.1 · FR-022-008/009 | TS-01 bis TS-03 ergänzen Tracking und Energieabgleich | Tempo, Aktualität, Kurven und Toleranzgrenzen |
| P22b.2 · FR-022-010 bis 012 | TS-05 und TS-08 verbinden Tonart, Ausrichtung und Toleranzen | Messung am gewählten Übergang und Verhalten bei fehlenden Werten |
| P22b.3 · FR-022-013 bis 015 | TS-06 und TS-13 behandeln Darstellung, Messwerte und Einstellungen | Wiederöffnen, Last und native Sichtprüfung |
| Q22 | Eigene Qualifikation nach [Spec 22](../22-neural-sync-engine/spec.md#L145) und [Anforderungsmatrix](../SPEC_REQUIREMENTS_MATRIX.md#L721) | Getrennt nachweisen, welche Kriterien erfüllt sind |

## Was bereits beobachtet wurde

Die bisherigen Windows-Beobachtungen stammen aus der gemeinsamen Sitzung mit Dr. DJ Pro vor dem Merge. Der Dateistand von `1d1168c72e9dcc707d8fde5fda76e81820a5070e` entspricht dem Merge `2f9a708e6ae673989012e7d07cb19be8956bbeda`. Für die Beispiele wurde derselbe Titel mit Beatgrid an verschiedenen Positionen verwendet.

| Versuch | Beobachtung | Reichweite |
|---|---|---|
| Takt-Sprung → Phrasenübersicht → Resttakte | Pausiert wechselte `6/6` zu `−1` und `10/15` zu `−6`. | Anzeige und Umschaltung auf A/B |
| A und B mit 164,80 BPM | 72 Beobachtungspaare, je fünf Phrasenwechsel | Gleiches Audiomaterial und gleiches Tempo |
| A mit 164,80 BPM, B mit 131,84 BPM | Im Wiederholungslauf über 39,5 s stimmten 160 Taktwerte in 80 Paaren. Vier Wechsel auf A, zwei auf B. | Unabhängige Taktzählung bei −20 % auf B |
| Erster Lauf mit unterschiedlichem Tempo | Rund 5,5 s lang identische Aufnahmebilder. Ursache offen. | Kein belastbarer Nachweis eines Audioaussetzers |

Weitere Titel, unregelmäßige Takte, macOS und djay sind mit diesen Beobachtungen nicht abgedeckt. Die verlinkten Codepfade beschreiben den Bestand am genannten Commit. Native Parität ist für alle folgenden Schritte **nicht geprüft**. Offene Details sind vor ihrer Umsetzung am jeweiligen Build zu erheben.

## Vergleichsbasis und erste Änderungen

<a id="ts-00"></a>
### TS-00 – Vergleich vorbereiten

**REQ-TS-00** Für jeden Fall dieselbe lokale Datei in beiden Produkten verwenden. Eine Person annotiert Takte, Abschnittsgrenzen, Labels, Tonartwechsel und sinnvolle Übergänge unabhängig von den Produktergebnissen. Entwicklungs- und Abnahmetitel trennen. Vor jeder Algorithmusänderung Bestand, Referenz und unabhängige Annotation getrennt erfassen.

| Fall | Eingabe und Ausgangslage | Wofür sie gebraucht wird |
|---|---|---|
| F1 | 4/4, 120 BPM, Outro und Intro mit je 16 Takten, innere Grenze nach acht Takten | Zählung, Ausrichtung, vorgezogener oder verspäteter Start |
| F2 | Derselbe Titel auf A/B, getrennte Positionen, Sync aus, Tempo auf B variabel | Restzeit, Gleichlauf, Pause und Seek |
| F3 | Tempowechsel, korrigierter Downbeat, Abschnitte mit sieben und 13 Takten, Stille und angeschnittene Musik am Rand | Raster, Labels, Editor und ungleiche Längen |
| F4 | Titel mit Tonartwechsel und zwei unterschiedlich energiereichen Passagen, zusätzlich eine pegelveränderte Kopie | Lokale Werte, Gain, Ranking und Warnungen |
| F5 | Kleine Playlist mit manuellen Cues, einem vollen Pad-Satz, einem Titel ohne Analyse und einer fehlenden Datei | Regeln, Stapel, Neustart und Rückfall |
| F6 | Zwei laufbereite Decks, Loop endet vor dem Abschnittsende, Hot Cue und verfügbare Stems | Vormerkungen, Ketten, Abbruch und Übernahme |

**AC-TS-00** Pro Durchführung folgende Felder in einem versionierten Prüfprotokoll ausfüllen. Eine zweite Person muss den Fall anhand des Eintrags wiederholen können.

- Fall-ID, Datum, Dr.-DJ-Pro-Commit, Referenzprodukt mit exaktem Build, OS, Hardware, Audiogerät, Samplerate und Puffergröße.
- Datei-ID, Prüfsumme, Nutzungsrecht, Annotation und Zuordnung zum Entwicklungs- oder Abnahmesatz. Keine privaten Audioquellen ins Repository übernehmen.
- Einstellungen, Grid- und Analyseversion, Startpositionen, Deckzustände, Bedienfolge und erwartetes beobachtbares Ergebnis.
- Tatsächliche Werte beider Produkte, Messauflösung, Abweichung zur Annotation, Regression gegenüber dem bisherigen Stand und Beleg.
- Ergebnis je Plattform und Fall als **bestätigt**, **abweichend**, **nicht geprüft**, **Referenzverhalten offen** oder **außerhalb der lokalen Ausbaustufe**.

**15. Dezember 2026.** Der [lokale F2-Versuch mit Prüfprotokoll](TS-00-F2.md) reproduziert die Abweichung der Restsekunden auf B bei unveränderten Resttakten. F1 und F3–F6 sowie die nativen Referenz-Builds und Messwerte bleiben offen. Das [Mac-Handbuch](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/song-sections) und die [Windows-Versionshinweise](https://www.algoriddim.com/djay-pro-windows/releasenotes) liefern die Ausgangshypothesen.

<a id="ts-01"></a>
### TS-01 – Restsekunden im Phrase Guide an das Tempo anpassen

**Abnahme am 15. Dezember 2026 bestanden.** Im [Prüfprotokoll F2](TS-00-F2.md) sind die exakten Messpunkte im Softwaremixer und die im Windows-Fenster beobachteten Werte für Pause, Tempoänderung, Wiedergabe, Phrasenwechsel und Rücksprung getrennt dokumentiert.

**Bestand und Entscheidung · erweitern.** [Der Guide](../../../src/controller/phrase_guide.rs#L386) berechnet die Sekunden aus dem Abstand zur Phrasengrenze in der Quelldatei. Sein Aktualisierungsschlüssel enthält Phrase, Takt und Zeitfenster. Eine Tempoänderung bei gleicher Position kann deshalb unsichtbar bleiben. [Die Auto-Queue](../../../src/controller/auto_queue.rs#L105) nutzt bereits die effektive Geschwindigkeit.

**REQ-TS-01** Je Deck bei linearer Vorwärtswiedergabe die voraussichtliche Spielzeit am aktuellen Tempo anzeigen. Berechnung in Sekunden mit `(Phrasenende_ms − Position_ms) / (1000 × effective_speed)`, auf eine Nachkommastelle gerundet. Bei Pause gilt die Dauer ab Fortsetzen mit dem eingestellten wirksamen Tempo. Ein Wechsel der Rate oder des Transportmodus aktualisiert den Wert auch bei gleicher Position. Die bestehende Resttaktlogik, die Umschaltung und die Position des anderen Decks bleiben unverändert.

**AC-TS-01** F2 zehn Quellsekunden vor Phrasenende anhalten. A bleibt auf Normaltempo. B nacheinander umstellen und vor sowie nach Play vergleichen.

| Geschwindigkeit B | Sekunden A | Sekunden B | Resttakte am selben Quellpunkt |
|---:|---:|---:|---|
| 0,80× | 10,0 | 12,5 | Unverändert |
| 1,00× | 10,0 | 10,0 | Unverändert |
| 1,25× | 10,0 | 8,0 | Unverändert |

Zusätzlich in laufender Wiedergabe die Grenze überqueren, pausieren und zurückspringen. Am ersten Bild der Folgephrase gelten deren Daten. Ohne gültige Phrase, bei ungültiger Rate, Scratch oder einer Schleife, die das Ende verhindert, entfällt die Zeitprognose. Keine negativen, eingefrorenen oder erfundenen Zeiten anzeigen. Bei fehlender gültiger Pausenrate den Wert ebenfalls ausblenden.

**Grenze des Schritts.** Nur die Anzeige und ihre Aktualisierung in [phrase_guide.rs](../../../src/controller/phrase_guide.rs#L440) sowie bei Bedarf [Slint](../../../ui/phrase-guide.slint) und [Layouttests](../../../tests/ui_layout.rs#L293) ändern. Keine Eingriffe in Audio, Sync, Beatgrid oder gespeicherte Daten. Die Restsekunden sind ein Bedienziel von Dr. DJ Pro. Ein entsprechendes Detailverhalten in djay ist offen.

<a id="ts-02"></a>
### TS-02 – Aktualisierung unter Last eingrenzen

**REQ-TS-02** F2 mit 164,80 und 131,84 BPM wiederholen. Aufnahmezeit, UI-Aktualisierung, Quellposition je Deck, gerenderte Output-Frames und gemeldete Audioaussetzer auf eine gemeinsame Zeitachse legen. Zuerst vorhandene Messwerte nutzen. Erfassung und Auswertung außerhalb des Audiocallbacks durchführen.

**AC-TS-02** Für jede auffällige Pause Dauer und betroffene Ebene ausweisen. Läuft der Output weiter, getrennt prüfen, ob UI oder Aufzeichnung stehen blieb. Bei ausbleibender Wiederholung „nicht reproduziert“ mit Laufzeit und Anzahl der Versuche festhalten. Nur bei belegter Ursache eine gezielte Korrektur mit Regressionstest planen.

**15. Dezember 2026 · Lokal abgeschlossen.** In [drei Messfenstern über insgesamt 188,305 s](TS-02-F2.md) trat der frühere Stillstand von rund 5,5 s nicht erneut auf. Bei den längsten Abständen zwischen UI-Aktualisierungen (503 und 507 ms) liefen beide Deckpositionen und der Renderzähler weiter. Die automatische Textauslese hinkte den Fensterbildern zeitweise hinterher. Die Ursache des früheren Befunds bleibt offen.

<a id="ts-03"></a>
### TS-03 – Energie beim Übergang vergleichen

**Entscheidung.** Der [Energievergleich](../../../src/controller/phrase_guide/analysis.rs#L50) verwendet die Summen und Anzahlen der Spitzenwerte je Takt. Bei aktivem Filter lässt das [Ranking](../../../src/controller/phrase_guide/ranking.rs#L189) einen Abstand genau auf der Toleranzgrenze zu. Ab 40 Prozentpunkten erscheint bei einem zugelassenen Vorschlag eine [Einzelwarnung](../../../src/controller/phrase_guide/controls.rs#L639), bei einem wegen des Abstands verworfenen Vorschlag ein Sammelhinweis.

**REQ-TS-03** Für den gewählten Ausstieg auf A und Einstieg auf B dieselben lokalen Energiewerte in Kurve, Vorschlag und Warnung verwenden. Für den DJ muss ersichtlich sein, warum ein Kandidat ausscheidet. Energie, Lautheit und manuelles Gain getrennt behandeln.

**AC-TS-03** F4 mit Energieabgleich aus und an jeweils knapp unter, genau auf und knapp über der eingestellten Grenze vergleichen. Energiewerte, Reihenfolge, Filterergebnis und Warnung protokollieren. Dieselbe Prüfung um die feste Warnschwelle wiederholen. Ohne verlässliche Energie bleibt der Wert unbekannt. Das Ausschalten des Filters stellt die ungefilterte Auswahl wieder her. Keine Änderung des Audiogains.

**15. Dezember 2026 · Lokal bestanden.** Die [F4-Wiederholung](TS-03-F4.md) bestätigt 738 von 738 Entscheidungen bei 72 Einstellungen. Bei Toleranz 30 wird 40 → 70 % zugelassen, bei Toleranz 40 wird 40 → 80 % zugelassen und gewarnt. Unbekannte Werte, Rückkehr zur ungefilterten Auswahl und unveränderter manueller Gain sind mitgeprüft.

## Struktur, Analyse und Vorbereitung

<a id="ts-04"></a>
### TS-04 – Vom Beatgrid zur Songstruktur

**Bestand und Entscheidung · erweitern.** [BeatGrid](../../../src/beatgrid.rs#L394) liefert Taktanfang und Beat zur Quellzeit. Der [Guide](../../../src/controller/phrase_guide.rs#L190) berücksichtigt das aktive Deckgrid, das gespeicherte Raster und Analysehinweise. Die [Phrasenanalyse](../../../src/controller/phrase_guide/analysis.rs#L195) klassifiziert Intervalle. Die [Beschriftung](../../../src/controller/phrase_guide.rs#L51) zeigt `Break` als `Breakdown`. Damit sind die beiden Referenztypen dort nicht unterscheidbar.

**REQ-TS-04** Das maßgebliche Grid aus [Spec 17](../17-beat-grid-sync/spec.md) weiterverwenden. Herkunft von Beat, Downbeat, Taktart und Tempoänderungen festhalten. Geladene manuelle Korrekturen und Sperren haben Vorrang. Ein Analysekennzeichen allein ist kein gültiger Downbeat. Ein Abschnitt kann mehrere Phrasen enthalten. Die Grenzen liegen als Intervalle `[Anfang, Ende)` in Quellzeit vor. Länge und Nummer eines Taktes folgen dem Grid, auch bei Tempowechsel. Quantisierung verändert die gespeicherte musikalische Grenze nicht.

Die [Referenztypen](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/song-sections/sections-on-the-waveform) einzeln erfassen und bis zur Anzeige unterscheidbar halten. Vorgesehen sind `Intro`, `Outro`, `Break`, `Breakdown`, `Buildup`, `Drop`, `Groove`, `Verse`, `PreChorus`, `Chorus`, `PostChorus`, `Bridge`, `Instrumental` und `Trim`. Ein internes `Unknown` kennzeichnet unklare Fälle. Eigene Nutzerbezeichnungen bleiben erhalten.

**AC-TS-04** F1 und F3 vor und nach manueller Downbeat-Korrektur analysieren. Sieben und 13 Takte bleiben sieben und 13. Innere Phrasengrenzen teilen keinen zusammenhängenden Abschnitt allein aufgrund ihrer Länge. Im Testdatensatz jeden Typ einschließlich `Break` und `Breakdown` getrennt speichern, erneut laden und anzeigen. Ohne belastbares Raster keine präzise Taktzahl erfinden.

**15. Dezember 2026 · Lokal bestanden.** Die [Wiederholung mit denselben Testdateien](TS-04-F1-F3.md) ergab 47 von 47 Übereinstimmungen. Mit 500 ms Randstille endet der 13-taktige Drop bei 45,700 s. Ein echtes eintaktiges Outro bleibt erkennbar. Alle 16 gespeicherten Bezeichnungen wurden erneut geladen und angezeigt.

**Offene Referenzfrage.** Das Mac-Handbuch beschreibt `Trim` anhand von Randstille. Die [Produktbeschreibung](https://www.algoriddim.com/tracksense) schließt kurze musikalische Randfragmente ein. Beide Varianten am Anfang und Ende getrennt messen. Eine Kennzeichnung darf weder Audiodaten abschneiden noch einen vorhandenen Cue verschieben.

<a id="ts-05"></a>
### TS-05 – Tonart, Lautheit und Auswahl des Übergangs

**Bestand und Entscheidung · anbinden.** [Lokale Tonarten](../../../src/controller/local_keys.rs#L270) haben eine eigene Analyseversion. Das [Ranking](../../../src/controller/phrase_guide/ranking.rs#L105) greift zunächst auf die Tracktonart zu. [Lautheitsanalyse](../../../src/audio_analyzer.rs#L1015), [Passagen](../../../src/controller/passages.rs#L44) und [angewandtes Gain](../../../src/controller/track_gain.rs#L42) liefern unterschiedliche Informationen.

**REQ-TS-05** Am Ausstieg und Einstieg die jeweils gültige Tonart mit Herkunft verwenden. Globale Ersatzwerte explizit kennzeichnen und eine manuelle Vorgabe respektieren. Erkannten Wechsel, Camelot-Kompatibilität, Tonhöhenänderung und aktivierten Keylock getrennt berücksichtigen. Lautheit des Titels, Messwert der Passage, True Peak, vorgeschlagene Korrektur und tatsächlich angewandte Verstärkung getrennt ausweisen. Keine zweite Normalisierung beim Laden. Der [Funktionsüberblick zu djay Pro 6](https://help.algoriddim.com/topic/using-djay/whats-new-djay-pro-6) beschreibt die Erkennung von Tonartwechseln und die Lautheitsanalyse. Wie diese Werte in die Auswahl eines Übergangs eingehen, bleibt im Vergleich zu klären.

**AC-TS-05** In F4 einen Übergang vor und hinter den Tonartwechsel schieben. Bei aktivem Tonartabgleich müssen Anzeige und Bewertung zum gewählten Intervall passen. Abgleich abschalten und die übrigen Bewertungsanteile vergleichen. Bei gleicher Passage nur den manuellen Trim verändern. Die Analyse bleibt identisch, die Wiedergabe erhält die Korrektur genau einmal. Fehlende lokale Daten und manuelle Tonart separat prüfen. Bestehende Regeln aus [Spec 25](../25-enhanced-harmonic-mixing/spec.md) mit denselben Paaren gegenprüfen.

**[Lokaler Prüflauf vom 15. Dezember 2026](TS-05-F4.md) · bestanden.** In 86 Zuständen stimmen Tonart, Lautheit und Bewertung aller 1.212 angezeigten Vorschläge. Der Softwaremixer gibt den gespeicherten Trim von −6 dB auch nach dem Neuladen genau einmal aus. Die native Sicht- und Hörprüfung steht noch aus.

<a id="ts-06"></a>
### TS-06 – Abschnitte auf der Waveform und im Editor

**Bestand und Entscheidung · erweitern.** [Phrasenübersicht](../../../ui/phrase-guide.slint), [Takt-Sprung](../../../ui/section-jump.slint#L12) und [Sprungziele](../../../src/controller/section_jump.rs#L21) weiterverwenden. Die [gespeicherten Guide-Optionen](../../../src/library_store/phrase_guide.rs#L72) regeln die Ansicht. Eine manuelle Strukturkorrektur gehört dagegen zum Titel.

**REQ-TS-06** Abschnittstyp, aktuelle Position, Länge und Resttakte in Übersicht und Waveform auch ohne Farberkennung lesbar machen. Wie in der [Abschnittsübersicht](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/song-sections/sections-overview) den Zielabschnitt direkt oder mit der gewählten Quantisierung anspringen und vollständig loopen. Im [Struktureditor](https://help.algoriddim.com/user-manual/djay-pro-mac/preparing-your-music/track-analysis/song-structure-editor) Typ und Grenze ändern, teilen, zusammenführen, entfernen und bewusst zur erkannten Struktur zurückkehren. Die Reihenfolge und Behandlung gleichnamiger Nachbarn am Referenz-Build festhalten.

**AC-TS-06** In F3 eine Grenze verschieben, den Abschnitt teilen und umbenennen, Nachbarn wieder verbinden, speichern und neu öffnen. Waveform, Zähler, Sprungziele und Loop müssen denselben Stand zeigen. Anschließend [neu analysieren](https://help.algoriddim.com/user-manual/djay-pro-mac/preparing-your-music/track-analysis/analyze). Grid, BPM-Korrektur, eigene Abschnitte, Cues, gespeicherte Loops und Playlists bleiben erhalten. Einen Konflikt sichtbar machen. Gezieltes Zurücksetzen betrifft nur die ausgewählten Strukturkorrekturen. Nach TS-07 bis TS-12 dieselbe Änderung bis in Vorschläge und Automix verfolgen.

**[Prüflauf vom 15. Dezember 2026](TS-06-F1-F3.md) · lokal bestanden.** Bei 1.040 F3-Deckpositionen stimmen Abschnitt und Zähler. Die korrigierten Ziele, vollständigen Loops und die Speicherung nach erneuter Analyse sind bestätigt. Die letzte Taktzahl am Rand der F3-Waveform ist bei 1280 × 883 Pixeln abgeschnitten. Der Vergleich mit dem Referenzprodukt und die Folgeprüfung in Vorschlägen und Automix bleiben offen.

<a id="ts-07"></a>
### TS-07 – Automatische Cues neben den eigenen Hot Cues

**Bestand und Entscheidung · erweitern.** Der vorhandene Weg [Bibliothek](../../../ui/library.slint#L1018) → [Controller](../../../src/controller.rs#L2064) → [Bibliothekslogik](../../../src/library.rs#L1391) → [Phrasendetektor](../../../src/phrase_detection.rs#L17) legt für einen ausgewählten Titel echte [gespeicherte Cues](../../../src/library_store.rs#L750) in freien Plätzen an. Dieser bewusste Schreibvorgang bleibt eigenständig.

**REQ-TS-07** In drei getrennten Schritten umsetzen und abnehmen.

1. Beim Laden Vorschläge aus der gültigen Struktur berechnen. Je Deck zwischen eigenen und [automatischen Cues](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/cue-points/magic-cue-points) wechseln. Anzeige und Auslösung verwenden dieselbe Pad-Belegung. Der Wechsel schreibt keine manuellen Cues.
2. Benannte [Regeln und Presets](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/cue-points/custom-rules) für Abschnitt, Vorkommen und Position anbieten. Aus vorhandenen Playlist-Cues eine überprüfbare Regel ableiten. Vor dem Anwenden die Treffer zeigen.
3. Eine Playlist mit Fortschritt, Abbruch und Ergebnis pro Titel verarbeiten. Bei unveränderten Daten liefert ein zweiter Durchlauf dieselbe Belegung. Fehlende Dateien dürfen andere Titel nicht blockieren.

**AC-TS-07** F5 auf A und B laden, nur A umschalten, Pads auslösen, zurückschalten und neu laden. Je Modus Anzahl, Reihenfolge, Label, Farbe, Zielzeit, Kollisionen und Verhalten bei voller Belegung mit der Referenz vergleichen. Eigene Cue-IDs, Positionen und Namen vor und nach Umschalten, Stapelabbruch und Neustart vergleichen. Keine Überschreibung. Prüfen, ob beim bestehenden Einzelbefehl feste 4/4-Annahmen oder der Ausschluss naher Treffer die neue Auswahl beeinflussen. Die Regeln für automatische Pads erst nach dem Vergleich festlegen.

**[Prüflauf vom 15. Dezember 2026](TS-07-F5.md) · lokal bestanden.** Die automatischen Pads trafen die erwarteten Positionen. Die eigenen Hot Cues blieben auch bei vollständig belegtem Deck, Abbruch und Wiederholung erhalten. Bei ausstehender Bibliotheksanalyse kann die Listenvorschau noch leer sein, obwohl A und B schon Cues anzeigen. Der Vergleich mit dem Referenzprodukt bleibt offen.

## Gemeinsames Auflegen auf zwei Decks

<a id="ts-08"></a>
### TS-08 – Phrase Meter, Phrase Sync und Pre-Align

**Bestand und Entscheidung · erweitern.** [`apply_phrase`](../../../src/controller/phrase_guide/controls.rs#L218) setzt bei der Anwendung zwei laufende Decks voraus und übergibt die Startpunkte eines ausgewählten Phrasenpaars an [die Wiedergabe](../../../src/playback.rs#L1592). Für die relative Position in einem mehrteiligen Abschnitt braucht dieser Weg zusätzlich dessen aktuelle Grenzen und die Position beider Decks darin.

**REQ-TS-08** Die folgenden Bedienhandlungen unabhängig voneinander zugänglich und beobachtbar machen. Die Reihenfolge innerhalb dieses Schritts ist Anzeige, Ausrichtung, dann Pre-Align.

| Bedienhandlung | Erwartetes Ergebnis | Konkreter Versuch |
|---|---|---|
| Abschnittszähler umschalten | Beide Decks zeigen Abschnitt, Taktposition oder verbleibende Takte. Der vorhandene Phrasenmodus bleibt nutzbar. | F1 von Takt 8 zu 9 spielen. Im Abschnittsmodus `−9 → −8`, im Phrasenmodus `−1 → −8`. |
| [Phrase Sync](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/song-sections/phrase-sync) | Tempo, Beat, Takt und relative Position werden anhand der musikalischen Grenzen zusammengeführt. | A am Beginn von Takt 9/16 im Outro, B im gleich langen Intro. Bei identischem Raster auf B Takt 9/16 und gemeinsames Ende nach acht Takten prüfen. |
| Pausiert ausrichten | Ausrichten und Starten bleiben getrennte Aktionen. | Den Versuch mit beiden pausiert und mit nur einem laufenden Deck wiederholen. Keine unbeabsichtigte Wiedergabe. Position vor und nach gemeinsamem Start protokollieren. |
| [Pre-Align](https://help.algoriddim.com/user-manual/djay-pro-mac/performance-tools/pre-triggering/pre-triggering-sections) | Das Zieldeck wird sofort so positioniert, dass der gewählte Abschnitt beim nächsten Abschnitt des anderen Decks beginnt. | A hat acht Takte übrig. Auf B einen späteren Drop auswählen. Bei gleichem Raster liegt die Zielposition acht Takte **vor** dem Drop. Position, Startstatus und späteren Grenzübertritt einzeln erfassen. |
| Um einen Takt korrigieren | Die Anzeige folgt der Korrektur auf dem gewählten Deck. | Je einen Takt vor und zurück versetzen. Das andere Deck behält seinen Transportzustand. |

**AC-TS-08** Die Versuche mit vertauschten Deckrollen, ungleichen Längen aus F3 und abweichenden BPM wiederholen. Für zu kurzen Vorlauf, versetzte Downbeats und ungleiche Abschnitte die tatsächliche Referenzentscheidung dokumentieren, bevor eine Regel implementiert wird. Kein stiller Sprung auf den ersten Beat. Beat- und Tempo-Sync ohne Abschnittsanalyse bleiben verfügbar.

Für die Vorschläge aus Spec 22 getrennt prüfen, wie Abschnittspaar, Downbeat, harmonische Beziehung, Übergangsverlauf und vorhandene Historie die Rangfolge beeinflussen. Energie-, Tonart-, Phrasen- und Gesamttoleranz einzeln mit 0, 50 und 100 % durchlaufen. Eine gelockerte Toleranz darf bei gleichen übrigen Eingaben keinen zulässigen Treffer ausschließen. Keine unbekannte Bewertungsformel der Referenz unterstellen.

**[Nachprüfung vom 16. Dezember 2026](TS-08-F1-F3.md) · lokal automatisiert bestanden.** Nach der Korrektur waren alle acht sofortigen und vier verzögerten Öffnungen erfolgreich. Zähler, Ausrichtung, Pre-Align, Rangfolge und Toleranzen lieferten in beiden Läufen die erwarteten Ergebnisse. Die erneute Windows-Sichtprüfung und der Vergleich mit dem Referenzprodukt bleiben offen.

<a id="ts-09"></a>
### TS-09 – Aktionen vormerken und stornieren

**Bestand und Entscheidung · erweitern.** [Takt-Sprung](../../../src/controller/section_jump.rs#L190) nutzt die [nächste Taktgrenze](../../../src/playback.rs#L1532) mit Einschränkungen bei Loop, Scratch und Sync. [Der Renderer](../../../src/deck_render.rs#L515) verwaltet einen einzelnen Sprung mit Status. [Quantisierter Start](../../../src/playback/quantized_start.rs#L23) und [Stem-Steuerung](../../../src/controller/stem_mixer.rs#L185) sind weitere Verbraucher. Zuerst den bestehenden Ausführungsweg je Aktion verfolgen. Nur die fehlenden Ziel- und Zustandsinformationen ergänzen.

**REQ-TS-09** Für jede Aktion Zieldeck, auslösendes Deck, musikalische Grenze und Wartestatus anzeigen. Ein zweiter Bedienvorgang muss die Vormerkung gezielt stornieren können. Die dokumentierten Fälle in dieser Reihenfolge jeweils separat abnehmen.

| Aktion | Ohne Loop | Mit aktivem Loop |
|---|---|---|
| [Abschnittssprung oder Kette](https://help.algoriddim.com/user-manual/djay-pro-mac/performance-tools/pre-triggering/pre-triggering-sections) | Am Ende des laufenden Abschnitts zum gewählten Abschnitt springen | Am Loop-Ende springen |
| [Hot Cue](https://help.algoriddim.com/user-manual/djay-pro-mac/performance-tools/pre-triggering/cue-points-play-loops) | Am Abschnittsende zum Cue springen | Am Loop-Ende zum Cue springen |
| Pause auf A und Play auf B | Am selben Abschnittsende A stoppen und B starten | Auslöser je Deckzustand nativ ermitteln |
| Loop aktivieren | Am Abschnittsende die gewählte Länge oder den gesamten nächsten Abschnitt loopen | Vorrang, Austausch und Ende des bisherigen Loops ermitteln |
| [Stem stumm, wieder hörbar oder solo](https://help.algoriddim.com/user-manual/djay-pro-mac/performance-tools/pre-triggering/pre-triggering-stems) | Zum Start des nächsten Abschnitts umschalten | Auslöser separat ermitteln |

**AC-TS-09** F1 in Takt 6 vormerken. Den Beginn von Takt 9 ohne Auslösung passieren und die Aktion erst an der Grenze nach Takt 16 beobachten. Für F6 den Loop so setzen, dass er bereits nach Takt 7 endet. Sprung und Hot Cue jeweils am früheren Loop-Ende prüfen. Den Versuch mit Storno, mehreren gleichzeitigen und widersprüchlichen Aktionen, Seek über das Ziel, Scratch, Loop-Ausstieg, verspäteter Anforderung und Titelwechsel wiederholen. Für jeden Versuch Reihenfolge, Priorität, tatsächlichen Output-Frame und Endzustand festhalten. Eine stornierte oder zum alten Titel gehörende Aktion darf nie nachträglich auslösen. Sofortsprung, Beat-Quantisierung, Sync und Pre-Align bleiben getrennt bedienbar.

**[Prüflauf vom 16. Dezember 2026](TS-09-F1-F6.md) · lokal bestanden.** 161 Messfälle und 22 ausgewählte Rust-Tests bestanden. Die Windows-Stichprobe bestätigte den Hot Cue und beide Stornowege. Das Bedienfeld verschob sich zeitweise beim Vormerken. Die App lehnte auch genau 5 ms Vorlauf ab. Der Vergleich mit djay Pro sowie die Hardware- und Hörprüfung bleiben offen.

## Live-Remix, Bibliothek und Automix

<a id="ts-10"></a>
### TS-10 – Live-Edits, Track Slicer und Loops

**Bestand und Entscheidung · anbinden.** [Live Remix](../../../ui/live-remix.slint#L155) nutzt [Phrasenstarts und Ersatzlängen](../../../src/controller/remix/edit.rs#L204). Der [Performance-Slicer](../../../src/beatgrid.rs#L354) teilt einen Takt in acht Teile. Seine Pad-Funktion bleibt erhalten.

**REQ-TS-10** Die Abschnittsauswahl in den vorhandenen [Remix-Ablauf](../18-live-remix-engine/spec.md) einbinden. Abschnitte einzeln auslösen, mehrfach auswählen, in der Warteliste umordnen und als Kette spielen. Aktiver Abschnitt, nächstes Ziel, Wiederholung und Ausstieg bleiben erkennbar. Ein [Loop über den ganzen Abschnitt](https://help.algoriddim.com/user-manual/djay-pro-mac/performance-tools/tools-bar/loops) übernimmt dessen echte Länge. Ein Loop mit fester Beatlänge und Phrasenquantisierung behält die gewählte Länge.

**AC-TS-10** In F3 die Abschnittsfolge Intro → Drop → Drop → Break wählen und vor dem ersten Wechsel zu Intro → Break → Drop → Drop umordnen. Einmal durchspielen und im zweiten Durchlauf vor der Wiederholung abbrechen. Reihenfolge, Wiederholungen, Einstieg und Weiterlauf nach dem Ausstieg mit der Referenz vergleichen. Einen Abschnitt mit sieben Takten einmal vollständig und einmal als quantisierten Zwei-Beat-Loop spielen. Abschnittsgrenzen, gespeicherte Loops und Quelldatei bleiben unverändert.

**[Nachprüfung vom 16. Dezember 2026](TS-10-F3-F6.md) · lokal bestanden.** Alle 24 zuvor falschen Anzeigen wurden korrigiert. Bei 40 Sprüngen im Hauptlauf und zwölf in der 48-kHz-Kontrolle stimmten Anzeige und Ausgabe. Auch Umordnen, Wiederholen, Abbrechen, Loops, Slicer und Datenerhalt bestanden die erneute Prüfung. Der Vergleich mit djay Pro sowie die Hardware- und Hörprüfung bleiben offen.

<a id="ts-11"></a>
### TS-11 – Vorhören, Ähnlichkeit und nächster Titel

**Bestand und Entscheidung · anbinden.** [Hook-Marken](../../../src/controller/hook_marks.rs#L323) nutzen bereits die Kopfhörervorschau. Die [Bibliotheksaktion](../../../src/controller.rs#L2088) kann den [optionalen lokalen Assistenten](../../../src/assistant_ui.rs#L9) abfragen. Die [Setplanung](../../../src/controller/set_planning/playlist/recommendations.rs#L25) bewertet mehrere Kandidaten unter anderem nach Tonart, Tempo, Energie, Genre und Bewertung.

**REQ-TS-11** Aus der [Bibliotheksvorschau](https://help.algoriddim.com/user-manual/djay-pro-mac/preparing-your-music/finding-tracks/preview) einen hervorgehobenen oder frei gewählten Ausschnitt über den Vorhörweg abspielen. Die Sortierung nach Ähnlichkeit zu einem ausgewählten Titel und die Empfehlung für den nächsten Übergang aus dem laufenden Set sind eigene Bedienhandlungen. Ergebnisse auf die verfügbare lokale Bibliothek begrenzen. Ohne optionalen Assistenten die lokal verfügbaren Funktionen weiter anbieten.

**AC-TS-11** Mit A und B in Wiedergabe in F5 nacheinander zwei Titel vorhören und die Position wechseln. Kein Deck lädt neu. Den Preview-Ausgang separat abhören und prüfen, dass das Mastersignal frei von der Vorschau bleibt. Bei fehlendem Vorhörgerät keine automatische Ausgabe auf dem Master. Mit gleichem Bestand und gleicher Historie die ersten zehn verfügbaren Treffer, ihre Reihenfolge und die Begründungen vergleichen. Sortierung zurücksetzen, Bibliotheksreihenfolge wiederherstellen und ausgeschlossene oder fehlende Titel kontrollieren. Externe Katalogtreffer getrennt ausweisen.

**[Nachprüfung vom 16. Dezember 2026](TS-11-F5.md) · lokal bestanden.** Alle 54 Ausschnitte bei 44,1, 48 und 96 kHz beginnen und enden am erwarteten Frame. Die sieben Vorhörabschnitte stimmen mit dem Quellsignal überein. Beide Decks spielten weiter, der Master blieb frei von der Vorschau und alle drei Trefferlisten blieben unverändert.

<a id="ts-12"></a>
### TS-12 – Automix mit zwei musikalischen Übergangspunkten

**Bestand und Entscheidung · erweitern.** [Set-Planner](../../../src/set_planner.rs#L211), [Automix](../../../src/automix.rs#L546) und [Playlist-Vorschau](../../../src/controller/set_planning/playlist/ordering.rs#L188) planen bereits Reihenfolgen. Die [Live-Queue](../../../src/controller/auto_queue.rs#L499) arbeitet mit Vorladen, tempoabhängiger Restlaufzeit und Überblenddauer. Die Auswahl von Ausstieg **und** Einstieg anhand beider Songstrukturen ist dort noch nachzuweisen.

**REQ-TS-12** Die [Automix-Bedienung](https://help.algoriddim.com/user-manual/djay-pro-mac/mixing/automix/using-automix) in drei aufeinanderfolgenden Teilen an [Spec 9](../9-ai-automix/spec.md) anschließen.

1. **Quelle und Reihenfolge.** Aktuelle Playlist, lokale passende Titel, Warteschlange und manuelle Auswahl getrennt behandeln. Geplante Reihenfolge vor Übernahme anzeigen. Änderungen an der Playlist anhand ihrer Revision erkennen.
2. **Übergang.** Im DJ-Mix den Ausstieg auf A, den Einstieg auf B, Tempoverlauf und Dauer gemeinsam planen und sichtbar machen. Einmalig geänderte Mixpunkte gelten für diesen Übergang. Bei einfacher Wiedergabe die Titel im Originaltempo mit der gewählten kurzen oder ohne Überblendung spielen. Tempooption, Trim-Behandlung, Zeitlimit und Dauer je Modus dokumentieren.
3. **Live-Betrieb.** Vorladen, „Jetzt mischen“, Abbruch und manuelle Übernahme über die bestehende Queue ausführen. Bei fehlender Analyse transparent auf eine unterstützte zeitbasierte Überblendung zurückfallen. Bei fehlender Datei oder ungültigem Ziel den laufenden Titel nicht unerwartet stoppen.

**AC-TS-12** F1, F3 und F5 in beiden Modi mit jeder verfügbaren lokalen Quelle spielen. Pro Übergang Reihenfolge, beide Quellpositionen, BPM-Verlauf, tatsächlichen Start und Ende der Blende sowie Faderstellung erfassen. Einen Mixpunkt ändern und denselben Titel erneut laden. Die einmalige Änderung darf nicht zur Titelvorgabe werden. Vor dem Vorladen, während des Übergangs und danach manuell übernehmen. Nach Übernahme darf kein alter Auftrag den Fader bewegen oder ein Deck starten. Reihenfolge und Übergangspunkte getrennt bewerten.

## Gemeinsame Daten und sichere Ausführung

| Maßgebliche Daten | Abgeleitete Werte und Verbraucher | Wann neu berechnen oder verwerfen |
|---|---|---|
| Titelidentität, Audioquelle, [gespeichertes Grid und Sperren](../../../src/library_store.rs#L418), aktive Deckkorrektur | Beat, Takt, Phrase, Abschnitt, Waveform, Sprungziele | Datei, Grid, Downbeat oder Analyseversion geändert |
| Erkannte Struktur mit separat gespeicherten manuellen Änderungen | Effektive Abschnittsfolge für Guide, Editor, Cues, Remix und Automix | Bearbeiten, Zurücksetzen oder Neuanalyse. Konflikte sichtbar erhalten |
| Lokale Tonart-, Energie- und Lautheitsdaten sowie manuelle Vorgaben | Bewertung eines konkreten Ein- und Ausstiegs, Warnungen und Vorhörmarken | Andere Passage, geänderte Quelle, Analyse, Toleranz oder wirksame Tonhöhe |
| Gespeicherte Hot Cues und Regelversion | Automatische Vorschläge und derzeit sichtbare Pads pro Deck | Titel, Struktur, Regel oder eigener Cue geändert |
| Deckzustand, Quellposition, effektive Rate, Abschnitts- und Loopgrenzen | Restzeit, Zielgrenze und geplanter Output-Frame | Tempo, Seek, Loop, Scratch, Deckwechsel oder neue Strukturrevision |
| [Playlist-ID und Revision](../../../src/controller/set_planning/playlist/deck_load.rs#L23), Queue und aktuelle Bedienhoheit | Vorschau, nächster Titel, Mixpunkte und laufende Blende | Umsortierung, Titelwechsel, Abbruch oder manuelle Übernahme |

**Datenhaltung.** Eine musikalische Position hat eine gemeinsame Quellzeit. Millisekunden der Datei, verbleibende Spielzeit und Output-Frames dürfen nicht gleichgesetzt werden. Analyseversion, Dateiidentität und betroffene Revisionen beim Laden prüfen. Unlesbare Analyse-Caches verwerfen und neu berechnen. Bei einer Schemaänderung zuerst die verlustfreie Übernahme bestehender Nutzerwerte und einen Rückweg belegen. Eigene Korrekturen bleiben von der Lebensdauer des Caches unabhängig.

**Ausführung.** Rust bereitet Analyse und Aktionen außerhalb des Audiothreads vor. Slint stellt den Zustand dar. Der bestehende Wiedergabepfad übernimmt vorbereitete Daten nur für das aktuelle Deck, den geladenen Titel und die gültige Auftragsgeneration. Veraltete Ergebnisse ignorieren. Übergabe, Austausch und spätere Speicherfreigabe außerhalb des Callbacks nachweisen. Dort sind blockierende Aufrufe, Locks, I/O, Allokationen und nicht triviale Freigaben ausgeschlossen. Keine parallelen Beatgrids, Scheduler, Cue-Busse oder Automix-Pfade einführen.

<a id="ts-13"></a>
### TS-13 – Abnahme und Abschluss

**REQ-TS-13** Jeder Schritt erhält zwei getrennte Nachweise. Der Vergleich dokumentiert das Ergebnis gegenüber der Referenz. Die Regression zeigt, was bei unveränderten Bedienabläufen und gespeicherten Daten erhalten blieb. Eine bestandene automatisierte Prüfung ersetzt keine native Sicht- oder Hörprobe.

| Bereich | Messung und Entscheidung |
|---|---|
| Beatgrid und Analyse | Fehler von Beats, Downbeats, Tempo- und Tonartwechseln gegen unabhängige Annotation und Referenz getrennt erfassen. Für Abschnittsgrenzen Precision, Recall und F1 mit eindeutiger 1:1-Zuordnung bei ±0,5 s und ±3 s jeweils vor und nach Quantisierung berichten. Trackanfang und -ende separat auswerten. Fallzahlen, Label-Verwechslungen und `Unknown` offenlegen. Die Fenster dienen der Auswertung. Zulässige Abweichungen vor der Abnahme begründen. |
| Bedienung und Timing | Position, Zustand, Reihenfolge und Zahl der ausgelösten Aktionen vergleichen. Erst die richtige musikalische Grenze prüfen, dann die Differenz zwischen geplantem und tatsächlichem Output-Frame messen. Auflösung der Referenzaufnahme angeben. Puffergrößen variieren und Tempoänderungen, Seek, Loop und verspätete Aufträge einschließen. |
| Leistung und Speicherplatz | Auf dem MacBook Pro Retina 13 Zoll, Mitte 2014, Intel, Analysezeit pro Track relativ zur Dauer, Spitzen-RAM, Cache-Wachstum und Audioaussetzer bei parallelem Abspielen messen. Budget aus TS-00 ableiten. Vor großen Läufen freien Speicher erfassen und nur benötigte Testdaten vorhalten. Ohne Messung auf diesem Gerät bleibt das Budget offen. |
| Bedienoberfläche | Auf Deutsch, Englisch und Spanisch im Zwei- und Vier-Deck-Layout sowie bei 850 × 600 prüfen. Bibliothek und aktive Bedienelemente bleiben erreichbar. Für A/B Zähler, Markierungen, Playhead, Downbeats und Beschriftung kontrollieren. Sichtbare Änderungen im [Handbuch](../../handbuch/README.md) mit einem realen Beispiel ergänzen. |
| Spec 22 | Analysezeit, Phrasen- und Vorschlagszahl, Erfolgsquote und mittlere Konfidenz mit bekannten Fällen abgleichen. Nach Neustart Modus, Filter und Toleranzen prüfen. Die Umschaltung auf Resttakte bleibt wie in FR-022-008 auf die Sitzung beschränkt. |

**AC-TS-13** Zu jedem TS-Schritt liegen der konkrete Stand, die betroffenen Dateien, die Vergleichsfälle, Regressionsergebnisse und verbleibende Unterschiede vor. Bei Widersprüchen zwischen Handbuch, Mac und Windows ist die betroffene Variante mit Build und Entscheidung festgehalten. Für eine Aussage über lokale Parität müssen alle eingeschlossenen Fälle auf der genannten Plattform belegt sein.

**Ablauf pro Implementierungsschritt.** Den kleinsten noch offenen Fall mit Umfang, ausgeschlossenen Änderungen, Dateien und Tests festlegen. Vorhandenes Verhalten zuerst messen. Bei belegter Lücke gezielt ändern und die betroffenen Tests, Formatierung, Clippy und Factory-Prüfungen durchführen. Unabhängiges Review und Behebung der Befunde vor Veröffentlichung dokumentieren. Jede Freigabe mit Commit und Prüfprotokoll in der Fortschrittstabelle nachtragen. Offene Hardware-, Hör- und Referenzprüfungen bleiben sichtbar.
