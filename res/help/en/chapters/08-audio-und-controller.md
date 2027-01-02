# Audio, Controller and External Display

## Set Up Speakers and Audio Output

1. Connect speakers or amplifier to the Master Output of your interface. Start with low volume. Open Settings → Audio Output… and click REFRESH so the app displays available devices.
2. Select the device, pause both decks and press APPLY NOW. Under CURRENT you can see which device is active. SAVE FOR NEXT START saves the device for the next start.
3. Set the Master Output to the channel pair where the speakers are connected. For an interface with four channels and separate cueing, select OUT 1/2 for the Master. The cue signal is on OUT 3/4. The channels that offer the same device in the app are decisive.

The app remembers the output pair and monitor settings per audio device if the profile can be saved. Session only marks settings that only apply until exit. If the interface was disconnected during operation, reconnect it and select REOPEN CURRENT.

## Cue tracks independently of the Master

1. Start track A on the Master. Lower channel fader B and start a second track there. Use a mono or stereo track for this test so that the additional outputs for the headphones remain free.
2. Open Settings → Headphones and Cue… or MON in the mixer bar and activate CUE B (pre-fader). Turn HEADPHONE LEVEL carefully up and slide the mix control towards CUE. You can now cue B while A is playing on the system.
3. Slide the control towards MASTER to hear the ongoing mix. With SPLIT CUE you hear the cue signal on the left and the Master on the right, each in mono. In the center position you hear both sides. HEADPHONE LEVEL controls the overall volume.

You can view the ongoing analysis for Deck A, Deck B, or Master via Source monitor. The decks are evaluated before the channel fader. If there is silence, the window displays unknown values.

## Connect Denon DJ MC4000

Connect the controller via USB and start the app in audio mode. Move a channel fader and observe the control on the screen. Under Settings → MIDI Controller…, MC4000 input + LEDs connected indicates that MIDI input and LED feedback are connected. If the app reports LEDs unavailable, the input may already be functioning.

If you encounter connection problems, select RECONNECT MIDI. If the app reports multiple ports with the same name, check whether the operating system provides the MIDI input MC4000 uniquely. For audio playback, select the audio device separately in the Audio tab.

## Operating the MC4000 in a Set

- Music selection. Turn the Browse encoder to select tracks or hold SHIFT for steps of ten. Pressing the encoder switches between Tracks and Crates. BACK displays the Crates. LOAD loads the track onto the selected paused deck. With LOAD PREP you cue the track, with SHIFT+LOAD PREP you open the cue preparation list.
- Instant Doubles. Press LOAD on the same paused target deck twice within 350 milliseconds. The first press starts normal loading. On a successful double press, the target takes over the title, position, tempo, and play state of the other deck. This allows you to make space on the current deck for the next track.
- Transport and Jogwheel. In the paused deck, CUE sets a temporary entry point and pauses playback when held. SHIFT+CUE jumps to the beginning of the track, SHIFT+PLAY starts at the temporary cue. With VINYL you can turn the touched platter for scratching. Holding SHIFT and turning searches faster. Hold SHIFT+VINYL during playback for the reverse effect. Upon release, you hear the normal play position reached in the meantime.
- Tempo. After a change on the screen, move the Pitch fader to the current value. From there, the hardware fader takes over. SHIFT+KEYLOCK switches the control range. With PITCH BEND + or − you correct the tempo as long as you hold the key. SYNC lets one deck follow the other, SHIFT+SYNC releases the binding.
- Loops. AUTO switches on the Auto-Loop. Use the buttons to halve and double its length. SHIFT+AUTO sets four bars. For a manual loop, set the start with SHIFT and the halve button, and the end with SHIFT and the double button. With an active loop, you can choose the boundary for fine correction on the jogwheel with IN or OUT.
- Pads. In Classic, the MC: HOT CUES or MC: SAMPLER button shows the mode of the four hardware pads for each deck. Press it to switch. In Hot Cue mode, the pads set or play cues 1 to 4. With SHIFT you delete the respective point. In Sampler mode, the pads start the four samples of the shared bank. With SHIFT you stop the respective clip.
- Effects. The three FX buttons switch the effect slots of the deck. As long as the option Legacy knobs: Wet / Feedback / Time is active in FX, the three knobs control the delay parameters of the first slot. Switch off the option so that each control changes the intensity of its own effect slot.

## Prepared stems on decks A and B
Outside the mixer dialog, F5 through F8 toggle vocals, drums, bass and other on deck A. With solo active, they change the solo group. F9 restores the original. Hold Shift for deck B. Decks C and D play regular audio.
Release all pads on the DN-MC4000. Select MC on the deck’s stem bar. Pads 1 to 4 follow the same order. Select MC ✓ to restore the previous bank. Check SHIFT, LEDs, reconnection, headphones and PA on the device. Hardware acceptance is pending. On load and On demand stay locked without device approval.

## Identify USB device and load HID profile

Open Settings → MIDI Controller.... In the USB DEVICE FINDER, press REFRESH and locate the device using the manufacturer and product identifiers as well as the bus address. READ DEVICE STRINGS queries additional information. This allows you to distinguish between two similarly named devices.

For a HID control device, select HID, the corresponding device entry, and LOAD MAPPING. Open the JSON profile associated with this device. Check the name under PROFILE and press ENABLE. Release the keys once before triggering an assigned action. The app accepts an active HID device and locks system keyboards and mice in this selection. STOP ends the control. USB LIST returns to the device list.

## Mixing with Timecode

The DVS AUDIO button in the USB DEVICE FINDER appears in outputs with DVS support. For timecode control, connect the player to stereo input 1/2 and load a title onto the target deck.

1. Open DVS AUDIO and select the audio input and the appropriate timecode edition. For a weak phono signal, select Low-level phono signal. OFFSET ms corrects a known time offset.
2. Press ARM A or ARM B, start the player, and observe the status on the respective deck. After signal loss or manual transport intervention, you must re-enable control with ARM. Changed phono, edition, and offset settings take effect on the next ARM.
3. STOP A or STOP B ends the timecode control for the respective deck. The xwax license button displays the license and origin of the DVS component.

## Second Display and Additional MIDI Pads

Choose View → Open external display (Alt+Shift+D) to show deck A, deck B or Both decks. Choose the same command again to restore the toolbar. Ctrl+Shift+D toggles it while the window is open.

Press Alt+Shift+V to open the preset manager. Choose Open display if needed, then Visualizer (projectM). Select a preset and click Take live. For a TV on your private network, choose Display → Windows · device name · DLNA → Send live on Windows. Disconnect ends the stream. Audio stays on the computer. Casting requires FFmpeg with libx264. Windows checks PATH first, then %LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe. The app does not change firewall rules.

With Track, Loop, Cues, Levels, EQ or Crossfader you configure the display for your position at the console. At 128 x 32, Transport page (32px) switches to the transport page. 128 x 64 offers more space. CLOSE closes the display, the decks continue playing.

For an additional MIDI pad controller, you press REFRESH in the display window and select the input port, Channel, First note and the strike curve. OPEN PADS connects 16 consecutive notes to the Hot Cues. If the count starts at 36, notes 36 to 43 trigger the eight cues on A and 44 to 51 trigger those on B. Check the strike strength in the status display. After changes, you reopen the input with OPEN PADS. STOP PADS releases the port.
