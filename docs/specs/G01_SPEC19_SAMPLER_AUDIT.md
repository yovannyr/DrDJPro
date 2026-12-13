# G01 – Einzelabgleich Spec 19: Sampler

Quellstand `7928de5`, statischer Abgleich am 08.11.2026. [Spec 19](19-sampler-section/spec.md) und [Register](SPEC_REQUIREMENTS_MATRIX.md) enthalten den vollständigen Wortlaut. Der letzte dokumentierte Workspace-Test lief auf `b783a98` mit 504 bestandenen und sechs ignorierten Tests; spätere Commits änderten Dokumente. Das Ergebnis ist weder eine erneute Prüfung dieses HEAD noch eine Hardware-/Hörabnahme.

Arbeitsstand der Desktop-Implementierung für FR-001/005/012/014: Acht PCM-Bänke, acht unabhängige Live-Stimmen und acht scrollbare Slotzeilen sind angeschlossen. Viererprofile werden beim Einlesen mit vier leeren Slots ergänzt. Die Sampler-Phrasen können alle acht Pads adressieren. Das tonale Viernotenlayout belegt die ersten vier Pads, und die vorhandene MC4000-Zuordnung bleibt bei vier physischen Pads. Der reine PCM-Speicher pro Engine steigt von 15,36 auf 30,72 MB. Die ergänzten Regressionen für acht Stimmen, Profilübernahme und GUI-Geometrie sind noch auszuführen. Laufzeit-, Hör- und Latenzabnahme stehen aus.

Arbeitsstand FR-002/003/009/012: Jede Padzeile steuert ihren Pegel (0–100 %) und ihren Loopmodus. „Alle Pads loopen“ aktiviert die Schleife für alle acht Plätze. Pegeländerungen und Stummschalten verwenden denselben linearen Fünf-Millisekunden-Verlauf. Die Audiostimme liest beide Einstellungen zusammen aus einem atomaren Wort. Pegel und Modus werden mit dem Profil gespeichert und beim Öffnen, auch nach einem Ausgabewechsel, ohne Wiedergabestart wiederhergestellt. Ältere Profile starten bei 100 % im One-Shot-Modus. Hörprüfung von Pegelverlauf und Loopübergängen, Profilwechsel und automatisierte Regressionen sind offen.

Arbeitsstand FR-006, User Story 2: Der lokale Sample-Browser filtert Dateinamen unabhängig von Groß- und Kleinschreibung. Auswahl, Kopfhörervorschau und Zuweisung verwenden weiterhin denselben Quelldateipfad. Verschwindet die Auswahl aus den Treffern, endet die Vorschau und die Zuweisung bleibt bis zur nächsten Auswahl gesperrt. Der vorhandene Ordnereinstieg bleibt auf 4096 Audiodateien begrenzt. Ein nachgelagerter Worker liest Dauer und Kategorie aus den Containerdaten. Kategorie- und Gruppentags haben Vorrang. Ein alternativ vorhandenes Genre wird als Genre gekennzeichnet. Die Liste zeigt eingelesene Angaben, fehlende Angaben und laufendes Einlesen getrennt. Der Worker untersucht reguläre Dateien bis 32 MiB nacheinander. Der Ergebnispuffer und die Übernahme pro UI-Tick sind jeweils auf 16 Zeilen begrenzt. Opus-Zeiten verwenden die Granulenposition und den Vorlauf des Streams. Die Regression für Filterwechsel und Zuweisung ist vorbereitet.

### Aktueller kumulierter Desktop-Stand

| Anforderungen | Implementierter Pfad und offene Abnahme |
|---|---|
| FR-001/002/003/005/008/009/012/014 | Acht unabhängige Bänke und Stimmen, individueller Pegel und Loopmodus, Stop All, Loop All, Clear sowie kompatible Wiederherstellung. Gemeinsamer Laufzeit- und Persistenztest steht aus. |
| FR-006/013/017 | LOAD und Rechtsklick öffnen den Ordnerbrowser. Auswahl startet die verfügbare Kopfhörervorschau, Assign übernimmt die Datei. Die direkte Dateiauswahl bleibt über „Datei importieren“ erreichbar. Namens- und Kategoriefilter lassen sich kombinieren. Kategorie/Gruppierung hat vor tatsächlich vorhandenen Genre-Tags Vorrang. Ungetaggte Dateien bleiben erkennbar. Kein Starter-Samplepack geprüft. |
| FR-007/010/011 | Der Padname zeigt die Dauer des tatsächlich vorbereiteten PCM-Clips (bei kombinierten Ebenen die gerenderte Dauer). Bei Transposition ist dies die Quelllänge. Ein Tooltip enthält den vollständigen Namen und verfügbare Tagangaben. Farben kennzeichnen getaggte Drums, Vocals, FX und Percussion, andere Tags erhalten eine stabile Palette. Unklassifizierte Slots bleiben neutral, leere Slots erhalten eine gestrichelte Kontur. Erfolgreich ausgelöste kurze Samples erhalten einen 180-ms-Impuls, laufende Stimmen einen Leuchtrand. Sichtprüfung einschließlich schmaler Fenster ausstehend. |
| FR-015 | Der Stereo-Samplerbus begrenzt gemeinsame Spitzen aus Live-Pads und Phrasen am Ausgang auf Vollaussteuerung. Beide Kanäle erhalten denselben Faktor, der sich nach Übersteuerungen innerhalb von bis zu 50 ms erholt. Der Sampler verändert die getrennte Deck-/Mastersumme nicht. Hörprüfung von Pegelverlauf und gemeinsamem Master mit Decksignalen steht aus. |
| FR-016 | Unmodifizierte Zifferntasten 1–8 spielen die zugeordneten Pads bei geöffnetem Sampler. Autorepeat ist gesperrt. Browser, Eingabedialoge und die Hot-Cues außerhalb des Samplers behalten ihre Bedienung. Nativer Tastaturtest offen. |
| FR-004 und SC-001–008 | Es fehlt die Abnahme auf dem Zielgerät, insbesondere für die Triggerlatenz unter 10 ms, Stopzeiten, Speicher, Filter-/Ladezeiten und acht gleichzeitig klingende Samples. Angelegte Regressionen wurden in dieser Arbeitsphase nicht ausgeführt. |

Historischer Vergleichsstand vom 08.11.2026:

| ID | Status | Nachweis und verbleibende Arbeit |
|---|---|---|
| FR-001 | Teilweise | [sampler.rs](../../src/sampler.rs) enthält vier Banken, [app.slint](../../ui/app.slint) beschreibt einen Vier-Slot-Sampler; acht Pads fehlen. |
| FR-002 | Teilweise | One-Shot und Retrigger sind in GUI/Engine vorhanden; ein Loopmodus pro Pad ist nicht nachgewiesen. |
| FR-003 | Offen | `set_gain` und GUI-Slider steuern den gemeinsamen Samplerpegel; Einzelpegel je Slot sind nicht nachgewiesen. |
| FR-004 | Offen | Die spezifizierte Trigger-Latenz unter 10 ms ist mit realer Eingabe, Audioausgang und dokumentiertem Buffer zu messen. |
| FR-005 | Teilweise | `sampler_four_voices_headroom_routes_retrigger_stop_eof_and_level` prüft vier Stimmen; acht gleichzeitige Stimmen sind nicht vorhanden. |
| FR-006 | Offen | Die Ladeaktion ist kein nachgewiesener Samplebibliotheks-Browser mit den Funktionen der Spec. |
| FR-007 | Teilweise | Slotdarstellung und Ladepfade sind vorhanden; die vollständige Anzeige von Sample-Namen und Dauer für jedes Pad ist nicht belegt. |
| FR-008 | Teilweise | `stop_all` und GUI-Button STOP ALL existieren; Verhalten und Verzögerung auf echter Ausgabe separat messen. |
| FR-009 | Offen | Loop All ist nicht als Funktion nachgewiesen. |
| FR-010 | Offen | Farbzuordnung nach Sampleeigenschaften ist nicht als vollständiger Padvertrag nachgewiesen. |
| FR-011 | Offen | Ein Trigger-Animations-/Glow-Vertrag und dessen Reaktionszeit sind nicht nachgewiesen. |
| FR-012 | Teilweise | `restore_sampler`, Speicherpfad und Test `sampler_gui_midi_recovery_persistence_missing_and_geometry` in [controller.rs](../../src/controller.rs) zeigen Persistenzpfade für die bestehende Viererbank. Fehlende Dateien und Neustartfälle gesondert abnehmen. |
| FR-013 | Offen | Kategorien für Samples sind nicht als Bibliotheksfunktion nachgewiesen. |
| FR-014 | Teilweise | `clear` und GUI CLEAR existieren für die bestehende Bank; alle acht geforderten Pads sind noch nicht vorhanden. |
| FR-015 | Teilweise | Fester Headroom je Stimme ist im bestehenden Bus vorgesehen; damit ist Clippingfreiheit des gesamten Masters unter beliebiger gleichzeitiger Deck-/Samplerlast nicht bewiesen. |
| FR-016 | Offen | Acht Sampler-Shortcuts 1–8 sind nicht als Funktion nachgewiesen; bestehende Hot-Cue-Shortcuts nicht damit gleichsetzen. |
| FR-017 | Teilweise | LOAD erlaubt lokale Dateien; Format-, Größen- und Sampleratenbeschränkungen sowie die Spec-Bedienung bleiben zu prüfen. |

Alle acht Erfolgskriterien **SC-001–008 bleiben offen**: echte Trigger-/Stop-Latenz, Lade-/Pegel- und GUI-Reaktionszeiten, acht gleichzeitige Samples und Last mit 500+ Bibliothekseinträgen sind nicht mit passenden Daten und Zielhardware belegt. Die bisherigen Tests ersetzen die Messungen nicht.

Der [Messplan](G01_SPEC19_20_21_MEASUREMENT_PLAN.md) konkretisiert die acht Sampler-Kriterien.
