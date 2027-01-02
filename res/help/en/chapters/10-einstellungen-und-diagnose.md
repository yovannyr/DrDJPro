# Settings, Help, and Troubleshooting

## Customize Decks and Library

Open Settings → All Settings.... You can access the individual areas via the tabs Decks, Audio, Mixer, Library & View, Controller, and AI. Press Esc or Back to return to the decks and the workspace.

- Decks. If an MC4000 is connected, you can switch between Training and Virtual Decks under View. For the quantization grid, you first load a track and activate QUANTIZE on the right in the header bar. Select the grid resolution for A or B. With an active beatgrid, snapping causes newly set cues to land on the grid. Cue at grid start controls the timing of the cue jump. Snap loops aligns auto-loops to the grid.
- Library & View. Fluid is the default. Under Settings → All Settings… → Library & View, Layout switches the current view. Startup view saves Classic, Modern, Performance or Fluid for the next launch. Switching views from View leaves that preference unchanged. Use the checkboxes to show or hide the desired table columns. Show key and energy on covers displays the key and energy directly on the covers if the data is available. REMOTE opens the separate display window.

## Manual, Keyboard Shortcuts, and Version Number

Press F1 or Help → Manual to read the included manual offline. Help → Show Keyboard Shortcuts opens the list of menu commands grouped by menu. On Windows and Linux, you can access the list with Ctrl+F1, and on Mac with Command+F1. The shortcuts are also displayed directly next to the menu entries.

Under Windows, you import music files using Ctrl+O. To load a title from the library, select it and press Shift+← for Deck A or Shift+→ for Deck B. The target deck must be paused. Help → About DrDJ Pro shows you the installed version, for example for an error message.

## Web browser under Windows

You can research websites during preparation by opening the web browser via View → Open Web Browser. For this, Windows requires WebView2 from version 102. Enter an HTTPS address and confirm with GO or the Enter key. BACK and NEXT navigate through the history, RELOAD refreshes the page, HOME opens the Beatport homepage again, and CLOSE closes the window.

Website audio is played outside the DJ mixer. Logging in to a music site does not load tracks into the decks. Use local audio files for Deck A and B.

## If a deck is running but nothing is heard

1. Check if the time display is running. Raise the channel fader of the deck and set the crossfader to the center for testing. Check the volume on the device.
2. Open Settings → Audio Output…. CURRENT shows the active interface. If the desired device is missing, connect it and press REFRESH.
3. Pause both decks, select the device, and click APPLY NOW. Check whether the master output matches the connected speakers. SAVE FOR NEXT START saves the selection for the next start.

## Missing Files and Storage Errors

If a track shows MISSING, first connect the drive containing the music. If you have moved the file, eject it from a deck using EJECT if necessary. Select the missing entry, choose Library → Search for Missing File… and open the same music file at the new location. This ensures that Crates, Hot Cues, and saved Loops remain associated with the track.

If the library reports a storage error, check the free disk space and write permissions in the library folder. Click Retry save as soon as the folder is writable again, and read the status message. With session only, changes may be lost upon exit. If the startup message SQLite library recovered from backup appears, the app has loaded an available backup. Check the most recently edited Crates and Cues.

## Back up the library before an update

1. Close the app normally and copy the entire library folder to another location, including the database library.sqlite3 and its companion files. Back up the music folders separately. The library references the original files.
2. On Windows, you can find the default folder in Explorer via %LOCALAPPDATA%\DrDJPro. On Mac, it is ~/Library/Application Support/DrDJPro, and on Linux usually ~/.local/share/DrDJPro. If you have configured a custom storage location, back it up.
3. In the project releases, select the package for your system. On Windows, open the MSI file; on Mac, replace the app in Applications or install the new DEB package on Ubuntu. Start the app and load a familiar track. You can check whether your preparation was preserved by looking at its cues and crate entry.

## Check and share crash reports

Open Help → Crash Reports… and select the report with the matching timestamp. The detail view shows, among other things, the app version and the cleaned call stack. Use REFRESH to update the list. CLOSE leaves a pending decision open.

- KEEP LOCAL keeps the report on your computer and stops further transmission attempts. DELETE LOCAL deletes the selected report and the associated memory dump on this computer.
- To share, enter the address of a compatible recipient under HTTPS destination and click SAVE SETTINGS. SEND TEXT sends the cleaned text of the selected report. Memory dumps remain local. Server confirmed confirms receipt.
- After a connection interruption, PROCESS QUEUE attempts to redeliver already shared reports. With Automatically send pending and future text crash reports and SAVE SETTINGS, you also allow the automatic sharing of pending and future text reports. Reports already queued retain their sharing status if you disable this option.

If you report an error yourself, mention the version from Help → About DrDJ Pro, operating system, audio or controller model, and the steps leading up to the error. Describe what you wanted to hear or see and what actually happened.

## Audio Preview and Start via Command Line

For a quick audio preview, you can play a file directly through the default audio output. Open Windows PowerShell in the installation folder, replace the example path with your file, and run the following command.

& ".\Dr. DJ Pro.exe" --play "D:\Music\Title A.wav"

- With --analyze and a file path, you can check if the track is readable without playback. The output specifies sample rate, channels, duration, as well as peak and RMS levels. Append | Out-Host in PowerShell if needed to view the measurements in the terminal.
- With --mix and two file paths, you play both tracks simultaneously through the default audio output. Enclose each path in separate quotes with spaces.
- With --gui, you open the user interface. If you specify exactly two file paths afterward, the app loads the first track onto A and the second onto B. With --demo, you can test the simulated interface without actual audio output.
