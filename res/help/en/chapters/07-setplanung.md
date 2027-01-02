# Plan, compare, and export sets

## Find harmonically compatible follow-up tracks
Open Set → Plan Set… and switch to Key variants. Select the source track in the library and load it as Anchor track using Use selected track. Enter a value for Max semitones to define the maximum number of semitones a candidate track may shift. Find variants displays matching tracks, their original key, and the suggested shift. Use Seed to repeat the search with the same starting value.
If you know both the starting and desired tracks, switch to Bridge tracks. Select the start track in the library and press Use selected track next to Start A. Then select the target track and press the same button next to Destination C. Limit the tempo and key distances as needed via Max BPM Δ and Max semitones. Find bridges suggests a track B for the transition. Select a result and listen to both transitions using Hear A → B and Hear B → C via the separate headphone output.

## Record wishes and rules for a gig
Open Prepare → Gig plan. Enter a name under New gig name and click Create, or select an existing gig. Select a library track. Must play marks a mandatory song, Request a wish, and Avoid tonight marks a track unwanted for this evening. You can add a reason. Only Save assigns the selection to the gig.
After a mandatory song starts, its status changes to fulfilled. For a track marked as Avoid tonight, a warning reminds you of your decision. Clear removes the saved rule.

## Vary the order of a crate
Select a regular crate with at least two tracks on the left and open Set → Generate Setlist…. Check Original order for the positions that should remain fixed, such as the opening track. Enter a Seed and click Generate variants. Select a variant and check its order. Under Difficult transitions, you can select a difficult transition and verify it via headphones using Hear transition. Apply order accepts the order for this crate. Discard discards the suggestion.

## Collect wordmarks for a transition
Open Set → Plan Set… → Wordplay. Select a library title and choose New mark on selected track. Use an existing Saved cue or enter the time of the sung phrase in Position (s). Enter the text in Word or phrase and click Save. This allows you to later find, for example, two titles that contain the same word.
Enter the exact phrase and click Search. An empty search field shows all marks. Next page scrolls further. Listen to a selected mark with Headphone preview. Under Cue practice, you can practice the planned entries derived from it.

## Compare loudness and vocals of two passages
Open Set → Plan Set… → Passages. Select the first title in the library and click Use selected as A. Select the second and click Use selected as B. Enter the start position for each title in Start (s) and a common duration of 1 to 16 seconds in Shared duration (s). Measure loudness shows the difference B minus A in LU. A positive value means that the second passage is louder. For the additional drum comparison, prepared Drum Stems must be available.
If you have Vocal Stems for both recordings, you can check whether two voices sing simultaneously during the transition. Set the two tempo factors and the time offset with B delay (s). Select Find vocal overlaps, select a hit, and listen to it with Hear overlap via headphones.

## Take a set to another computer
1. Open Set → Export Portable Set…, start with New and name the set. Add selected track adds the selected title, Add prep queue adds your preparation list, and Add crate adds a selected regular Crate. Remove removes the selected entry from the draft.
2. Select Include all originals or use Toggle full original for individual entries. Playback marks do not shorten the copied files.
3. Select Include prepared stems (local only) separately. Each track needs a v4 package. Choose Measure size, then Export package…. Copy the entire folder to its permanent location. Originals remain there. Saving to the catalog copies stems to the local cache. Four different four-minute tracks exceed its default 1024 MiB limit.
4. On the target computer, select Open package… and then the file set.json. If a referenced recording is missing, select a content-equivalent file with Match file…. Save the set with Save to catalog. You can retrieve it later via Open saved set.
5. In the opened set, mark an available entry and load it with Load A or Load B. If there are different cue allocations, first replace the conflicting library cues with the explicit action Apply this entry’s cue slots to the library track.

## Arrange clips on the set timeline
Open Set → Open set timeline… and start with New. Enter the project tempo in Project BPM and confirm with Set tempo. Mark a library title and add it with Add library track. Select the clip in the project. At (s) determines its start on the timeline, Source (s) the start within the recording, and Length (s) the duration in the mix. Add Source BPM and First beat (s) if necessary. Update clip applies the values.
For an automated fade, select the curve Level (dB), Low EQ (dB), or Crossfader (0–1). Set the desired points per clip with Clip time (s), Value, and Set point. Delete point removes the selected point. Save or Save as saves the editable project. Open loads it again. Check sources verifies the required recordings. Use Relink source to reassign a moved file.

## Export a mix as WAV or MP4
Limit the selection with Mix in (s) and Mix out (s). Mark clip adopts the boundaries of the selected clip, Mark overlap those of its transition. With Hear first 16 s, you can check the beginning of the marked selection via the separate headphone output.
Export WAV writes the audio file. Export video renders an MP4, optionally with Beat animation. For this, FFmpeg with libx264 and AAC must be accessible via the PATH search path. Stop / cancel ends the preview or cancels an ongoing export.
