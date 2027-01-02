# Decks, Beatgrid and Synchronization

## Loading a track and finding the right spot

Fluid uses the Performance colors for both the overview and the detailed waveform on decks A and B. C and D show peaks in their deck colors.

On deck A or B, click Bar jump beside the artist and choose a cue or phrase. With a valid beatgrid and the track playing, click Arm jump. The deck jumps to the marked target on the next bar. To cancel before then, reopen Bar jump and click Cancel jump.

LOAD on the deck opens the file selection. You can also drag a track from the library or a supported audio file onto Deck A or B. Pause the target deck before replacing. EJECT stops and unloads this deck. You can reload the track via its library entry.

The small overview shows the entire track. In the detailed waveform, you can see individual beats, Cue markers, and loop boundaries around the current position. Click in the waveform or use the position slider to jump to a spot. In Classic mode, + zooms in on the details and − shows a longer section. After clicking in the detailed waveform, the + and − keys also work for this. The time display helps you distinguish between elapsed time, remaining time, and total duration.

## Trying out an entry with CUE

PLAY starts and PAUSE interrupts playback at the current position. When loading, the temporary Cue point is at the beginning of the track. Pause at your desired entry point and press CUE to set it there. Hold CUE at the set point to listen to the entry. When you release it, the deck returns to the point and pauses. If you press PLAY during this preview, the track continues.

Press CUE during normal playback to return to the point and pause. In Classic, START jumps to the beginning of the track. STUTTER restarts at the temporary cue point.

## Eight Hot Cues per track

Tap a free pad to save the current position as a Hot Cue in the library. A occupied pad jumps to it during playback. With the deck paused, you can pre-listen to the cue by holding it. Use PLAY to take over the entry. For the first five pads of A, keys 1 to 5 work; for the first five of B, keys 6, 7, 8, 9, and 0. Outside text fields, you can play both decks this way without switching the mouse. Pads 6 to 8 are accessible per deck on the screen.

In Classic, select the desired number under SLOT in the Cue tool. Use EDIT to modify names and colors, and SAVE to save the marker. DELETE clears the selected slot. The small switch next to RELOOP shows the next tool. With multiple clicks, you can navigate back to CUES via SLOTS, AUTO, PITCH, and NUDGE.

## Set a beatgrid and adjust to changing tempo

A beatgrid connects audible beats with bar numbers. It serves as the basis for Auto-Loops, quantized cues, and Sync. Check it at the beginning and later in the track before relying on it for the transition.

1. Open EDIT GRID in the Classic detail waveform or EDIT on the deck in Modern mode. Enter the BPM and the base time signature. Press USE ~ to accept an available tempo suggestion into the draft.
2. Go to the first clear downbeat and click SET 1. Compare the grid lines with the transients of the waveform. If there is a uniform offset, shift the grid by −10ms or +10ms.
3. To change the time signature, enter the bar under At bar and the new time signature under Signature. SET METER applies the change. For a tempo change, enter the beat number under At beat and the new BPM, then click SET TEMPO.
4. If a specific beat should align exactly with the playback position, enter its beat number in the row with SET WARP and set the marker there. REMOVE deletes the entry of the respective row. SAVE saves the checked draft, CANCEL discards it.

## Snap Cues and Loops to the Grid

QUANTIZE in the top right corner activates the selected grid functions for both decks simultaneously. Under Settings → All Settings… → Decks, you select the grid step and desired functions for each deck. "Snap cues" places new Hot Cues on the nearest grid step. "Start cue on grid" waits until the next step when recalling an occupied Hot Cue during playback. "Snap loops" sets the start of an Auto-Loop to the temporally nearest beat. In Classic mode, these options are called Snap cues, Next grid, and BEAT SNAP on the deck.

## Play, modify, and cancel a loop

In Classic mode, first set IN, then later in the track set OUT. Use LOOP to repeat the marked section, and ACTIVE to exit the loop. RELOOP jumps to the beginning of the last defined region and reactivates it.

Open with the AUTO tool switch. For example, select 4 beats when a grid is saved and press AUTO LOOP. ½ halves and ×2 doubles the length. If you want to track a boundary with the controller, switch JOG OFF to JOG IN or JOG OUT and turn the jog wheel. Then return to JOG OFF.

For a later performance, open SLOTS. Select one of the eight free slots, enter a name if necessary, and save the defined loop with SAVE. RECALL loads its boundaries later. Press LOOP to start the repetition. DELETE frees the slot again.

## Match tempo and stay in time

Under PITCH, you set the speed using the knob or fine-tuning keys. 1× sets the original tempo. Activate KEYLOCK if the pitch should remain unchanged when changing the tempo. MATCH takes over the tempo of the other deck once on the operated deck. Both tracks require saved grids with constant tempo and the pitch range must allow the change.

Under NUDGE, HOLD +2% briefly accelerates the current deck. HOLD −2% slows it down. Release the button as soon as the kicks align. For automatic alignment, let both decks play with suitable grids and end active loops. Select Beat for individual beats or, for example, Bar 4/4 for beat starts on the deck that should follow. PHASE aligns once. SYNC lets this deck continue to follow the other. With SYNC ON, you end the following again.

## Jump to the chorus at the next bar boundary

If a track with a saved beat grid is playing, open the Jump bar on the deck. Select a saved Hot Cue or an analyzed phrase boundary as the target. With Arm Jump enabled, you can preview the jump. At the next beat start, the track will cue at the selected position. Until then, you can cancel it with Cancel Jump. If Arm Jump is locked, check the target point and close an open grid draft or active Sync.

## Read the bars left in a phrase

Open Bar jump on a deck and choose Phrase guide. A reading of 9/16 means the ninth bar of a 16-bar phrase is playing. Select Remaining bars to see the countdown on decks A and B. The value −8 includes the current bar. You can switch the display even while paused. The setting lasts for this session and leaves playback position and sync unchanged. The counter stays hidden outside a detected phrase.
