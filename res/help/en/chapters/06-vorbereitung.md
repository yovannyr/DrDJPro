# Analyze and prepare tracks

## Determine tempo, key, and energy
Open Library → Analyze Library or click Analyze Files. DrDJ Pro switches to Prepare and processes all tracks in the library that have missing or failed analysis or missing energy estimation. The progress bar shows the status. Cancel interrupts the process. With Re-analyze all, you recalculate the values for all available recordings.
Select a track in Prepare. Next to the waveform, you see the BPM estimate, the key in Camelot notation, and the recommended level correction in dB. The Energy column ranges from 1 for calm to 10 for driving. Unavailable marks a value that the analysis could not determine. Percussive / tonal separates the display of rhythmic and tonal energy. Regular waveform switches back to the normal waveform.

## Mark section changes as Hot Cues
Select an analyzed track and click Add phrase cues. The app sets suggestions for section changes in free Hot Cue slots. Check the cues while previewing. The suggestions use a saved constant 4/4 beat grid or, if none is saved, the analyzed tempo. In the case of a saved grid with time signature changes, tempo changes, or warp markers, you set the Hot Cues manually.

## Decide between half-time and double-time
If a track could have approximately 70 or 140 BPM depending on the counting method, open the Compare BPM function in Prepare. Select the two BPM values one after the other and compare the bar lines with the cues. You hear a snippet with bar signals via a separate headphone output. Apply grid saves the selected interpretation. Lock grid protects the saved grid. Unlock grid makes it available for changes.
Under BPM / key info, you can check which value comes from the file tags, the analysis, or the catalog in case of conflicting displays.

## Confirm Key and Energy Yourself
Open Cover labels / Piano for the selected track. Enter a key such as 8A in Camelot and your energy assessment between 1 and 10 in Energy. To check the key, select a suitable passage in Start (s). With Root you hear the root note, with Chord the chord at the separate headphone output. Stop ends the preview.
Save saves your entries. The manual energy assessment takes precedence even after a new analysis. Reset key restores the analyzed key. Activate the option Show key and energy on covers under Columns to display the available cover labels.

## Listen to Clipped Sections
Open Clip check in Prepare for the selected track. After the scan, you can select a suspicious section from the list. Compare Original and Processed at separate headphone output 3/4 with matched loudness. If you like the processing, select Export WAV copy to choose a target folder for a separate WAV file.

## Use Optional Beat Models and Stems
A build with ml-import can suggest a model-based beat grid during import or analysis. For this, FFmpeg, the ONNX runtime under DRDJ_ORT_LIBRARY, and the beat models under DRDJ_BEAT_MODELS must be configured. If Neural grid BPM proposal appears, check the suggestion in the Deck's Grid Editor and save the grid if the downbeats are correct.
Mark tracks in Prepare before opening Tools → Stem mixer. Select Prepared only, then Prepare queue → Marked tracks → Check cache. Playback requires the unchanged original and a matching package. The desktop installer includes no AI model. Routine analysis and import do not create stems.
Creating stems requires a reviewed ML build, approved models, runtime and FFmpeg. Load a track on deck A or B, select that deck and Automatic, then choose Prepare stems. For a batch, choose Prepare all in the queue. Approval for the weights is pending.

## Find next tracks with the local assistant
Once the library assistant is set up, the Similar and Transition actions appear in Prepare. Select an analyzed track and choose Similar for a similar track or Transition for a transition suggestion. Read the reasoning in the status bar and load your favorite for preview.
You need Python 3.11 or higher for the setup. Place library_assistant.py and library_similarity.py side by side and set DRDJ_LIBRARY_ASSISTANT to the absolute path of library_assistant.py before starting. Without an additional feature dictionary, Similar compares the tempo. You provide a prepared dictionary via DRDJ_EMBEDDING_DICTIONARY. The same assistant can provide a connected client with read-only access to track search, track details, and suggestions as a local MCP service.
