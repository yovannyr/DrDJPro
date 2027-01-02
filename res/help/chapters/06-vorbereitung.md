# Titel analysieren und vorbereiten

## Tempo, Tonart und Energie bestimmen
Öffne Bibliothek → Bibliothek analysieren oder klicke auf Dateien analysieren. DrDJ Pro wechselt zu Vorbereiten und bearbeitet in der gesamten Bibliothek verfügbare Titel mit fehlender oder fehlgeschlagener Analyse sowie fehlender Energieschätzung. Die Fortschrittszeile zeigt den Stand. Cancel unterbricht den Durchlauf. Mit Alle neu analysieren berechnest du die Werte für alle verfügbaren Aufnahmen erneut.
Markiere in Vorbereiten einen Titel. Neben der Wellenform siehst du die BPM-Schätzung, die Tonart in Camelot-Schreibweise und die empfohlene Pegelkorrektur in dB. Die Spalte Energy reicht von 1 für ruhig bis 10 für treibend. Unavailable kennzeichnet einen Wert, den die Analyse nicht bestimmen konnte. Percussive / tonal trennt die Darstellung der rhythmischen und tonalen Energie. Reguläre Wellenform schaltet zur normalen Wellenform zurück.

## Abschnittswechsel als Hot Cues markieren
Wähle einen analysierten Titel und klicke auf Phrase-Cues hinzufügen. Die App setzt Vorschläge für Abschnittswechsel in freie Hot-Cue-Slots. Prüfe die Einsätze beim Vorhören. Die Vorschläge verwenden ein gespeichertes konstantes 4/4-Beatgrid oder, wenn keines gespeichert ist, das analysierte Tempo. Bei einem gespeicherten Grid mit Taktwechseln, Tempowechseln oder Warp-Markern setzt du die Hot Cues von Hand.

## Zwischen halbem und doppeltem Tempo entscheiden
Falls ein Titel je nach Zählweise etwa 70 oder 140 BPM haben könnte, öffne in Vorbereiten die Funktion BPM vergleichen. Wähle nacheinander die beiden BPM-Werte und vergleiche die Taktstriche mit den Einsätzen. Über einen getrennten Kopfhörerausgang hörst du einen Ausschnitt mit Taktsignal. Grid anwenden speichert die gewählte Interpretation. Mit Raster sperren schützt du das gespeicherte Raster. Raster entsperren gibt es für Änderungen frei.
Unter BPM / key info kannst du bei widersprüchlichen Anzeigen nachsehen, welcher Wert aus den Datei-Tags, aus der Analyse oder aus dem Katalog kommt.

## Tonart und Energie selbst bestätigen
Öffne für den markierten Titel Cover labels / Piano. Gib bei Camelot eine Tonart wie 8A und bei Energy deine Einschätzung zwischen 1 und 10 ein. Um die Tonart zu prüfen, wähle bei Start (s) eine geeignete Passage. Mit Root hörst du den Grundton, mit Chord den Akkord am getrennten Kopfhörerausgang. Stop beendet die Vorschau.
Save speichert deine Angaben. Die eigene Energiebewertung hat auch nach einer neuen Analyse Vorrang. Key zurücksetzen stellt die analysierte Tonart wieder her. Aktiviere unter Columns die Option Show key and energy on covers, um die verfügbaren Cover-Beschriftungen einzublenden.

## Übersteuerte Stellen anhören
Öffne in Vorbereiten für den ausgewählten Titel Clip-Prüfung. Nach dem Scan kannst du eine verdächtige Stelle aus der Liste wählen. Vergleiche Original und Processed am separaten Kopfhörerausgang 3/4 bei angeglichener Lautheit. Gefällt dir die Bearbeitung, wähle mit Export WAV copy einen Zielordner für eine separate WAV-Datei.

## Optionale Beat-Modelle und Stems nutzen
Ein Build mit ml-import kann beim Import oder der Analyse ein modellgestütztes Beatgrid vorschlagen. Dafür müssen FFmpeg, die ONNX-Laufzeit unter DRDJ_ORT_LIBRARY und die Beat-Modelle unter DRDJ_BEAT_MODELS eingerichtet sein. Erscheint Neural grid BPM proposal, prüfe den Vorschlag im Grid-Editor des Decks und speichere das Raster, wenn die Einsätze stimmen.
Markiere in Vorbereiten die Titel, bevor du Werkzeuge → Stem-Mixer öffnest. Wähle Nur vorbereitet und dann Warteschlange vorbereiten → Markierte Titel → Cache prüfen. Abspielen erfordert das unveränderte Original und ein passendes Paket. Das Desktop-Paket enthält kein KI-Modell. Reguläre Titelanalyse und Import erstellen keine Stems.
Nur mit geprüftem ML-Build, freigegebenen Modellen, Laufzeit und FFmpeg kannst du neue Spuren berechnen. Lade für Stems vorbereiten einen Titel auf Deck A oder B, wähle das Deck und Automatisch. Für mehrere Titel wähle in der Warteschlange Alle vorbereiten. Eine Freigabe für die Gewichte steht aus.

## Folgetitel mit dem lokalen Assistenten finden
Ist der Bibliotheksassistent eingerichtet, erscheinen in Vorbereiten die Aktionen Similar und Transition. Markiere einen analysierten Titel und wähle Similar für einen ähnlichen Titel oder Transition für einen Übergangsvorschlag. Lies die Begründung in der Statuszeile und lade deinen Favoriten zum Vorhören.
Für die Einrichtung benötigst du Python ab 3.11. Lege library_assistant.py und library_similarity.py nebeneinander und setze vor dem Start DRDJ_LIBRARY_ASSISTANT auf den absoluten Pfad zu library_assistant.py. Ohne zusätzliches Merkmalswörterbuch vergleicht Similar das Tempo. Ein vorbereitetes Wörterbuch gibst du über DRDJ_EMBEDDING_DICTIONARY an. Derselbe Assistent kann als lokaler MCP-Dienst einem verbundenen Client lesenden Zugriff auf Titelsuche, Trackdetails und Vorschläge geben.
