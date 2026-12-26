# Changelog

Kumi's releases. The Ableton bridge (`crates/ableton-mcp-server`) is versioned on its own;
each Kumi release names the bridge it ships with.

## 1.24.92 — 2026-12-26

Ships with bridge 1.0.112, as 1.24.91 did.

- Kumi can check Live device settings faster by reading the units shown on the device.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.91 — 2026-12-26

Ships with bridge 1.0.112, as 1.24.90 did.

- Kumi can scan large groups of tracks, clips and slots faster in Live.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.90 — 2026-12-26

Ships with bridge 1.0.112, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Kumi can use a copied Live track or scene, or a new return track, in the same plan without stopping
  to look it up again.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.112

- Live skips unrelated tracks and scenes when Kumi writes Session MIDI clips or loads devices.

## 1.24.89 — 2026-12-26

Ships with bridge 1.0.111, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.16, which REAPER loads when it restarts; `kumi update` puts it in.

- Kumi can read many tracks together in Live and skips repeated lookups when working with MIDI clips
  and common stock devices.
- Simple commands such as “set the tempo to 128” and “turn off the metronome” can run immediately when
  instant phrases are enabled.
- On Windows, scripts can receive Kumi’s full output without waiting for Live’s background helper to
  exit.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.111

- Adding tracks and scenes needs fewer Set scans, and Live checks new Arrangement MIDI clips on the
  same track together.

## 1.24.88 — 2026-12-26

Ships with bridge 1.0.110, as 1.24.87 did.

- Save your own project decisions, corrections and comparisons with /memory, set defaults across
  projects, and check what Kumi selected with /memory why.
- Use /study to save an inspection and /study keep to preserve a complete earlier discussion,
  including your corrections. Kumi checks the open project before saving.
- Kumi is more careful about which effect chains, feedback and techniques it learns from, and drops
  forgotten preferences from the next request.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.87 — 2026-12-20

Ships with bridge 1.0.110, as 1.24.86 did.

- Press F2 or type /settings to change themes, progress, notifications and more. Type to filter and
  see what each option does. F2 keeps your draft intact.
- Return to the same setting after choosing a model or changing voice and audio options.
- Queue a follow-up with Tab and Kumi keeps its files and pinned target. Click a waiting message to
  edit it, or press Alt-↑ for the last one.
- If Kumi can’t take a request, its words and files come back above your new draft.
- Answer choices and retries leave you alone while you’re typing, looking through history or recording
  a message.
- Click a suggestion to fill the box, or use the wheel and Page Up/Down to browse commands and @
  references.
- When you type a track or device name quickly after @, Kumi waits for matches to that name before you
  can choose one.
- You can stop or queue a follow-up as soon as you send a request, even while Kumi is reading its
  files.
- Stopping a quick command or losing the connection during it keeps Kumi from retrying it through the
  model. Waiting messages come back to the box.
- Kumi warns before a quit shortcut would discard unsent files or a draft you put aside.
- In lists like /model and /resume, click to highlight a row and press Enter to choose it. The wheel
  and page keys move through long lists. Ctrl+U clears the filter.
- Models arriving late keep your selection in place. List shortcuts and the timer for a recommended
  answer fit smaller windows.
- An extra Enter at a Delete, Forget or Sign out confirmation keeps your data.
- Ctrl-O follows Kumi's work live. Scroll up or search to hold your place, then press End to follow
  again.
- The conversation search keeps the end of long queries visible and handles resizing while reading
  long step results.
- F1 opens help without losing your draft. Press Ctrl-F to search shortcuts and commands, or go
  straight to a topic with `/help undo` in the terminal or plain mode.
- Ctrl-R shows matching lines inside long requests and pastes. Move both ways with ↑↓, clear with
  Ctrl-U or return to your draft with Esc.
- History recall keeps redacted text hidden even when a request included a pasted block.
- Press F3 or click +N more to review the files attached to your draft. Search by folder, name or size
  and press Enter to detach just that file.
- On long requests, see what just finished beside what’s still running. Kumi points out live details
  and when you can move work to a background job.
- Small terminals keep failed-step counts and the keys to queue a follow-up visible.
- Click a welcome example to edit it before sending, or use the shortcuts there for help, settings,
  commands and tracks.
- Find settings by what they do. Clearing a search keeps your selection in view, and small terminals
  show when a change takes effect.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.86 — 2026-12-20

Ships with bridge 1.0.110, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Long tasks show progress between replies. Updates and steps stay in order, with the final answer
  below them and ready for /copy.
- /effort shows the levels available for your model and provider. Kumi checks saved choices again when
  models change.
- Use /readonly to inspect a project without edits or audio capture. Use /study to keep the report and
  searchable observations with the project.
- Use /study keep to remember an earlier conversation, /study show to read it back and /memory to
  forget it.
- In Live, Kumi stops before recording when it cannot safely remove its listening devices and tells
  you what to check.
- Kumi checks variation takes again before changing them and recognizes a successful undo, even during
  a listening pass.
- Live keeps the previous winner until the next one is ready. Kumi checks for your knob edits first
  and warns about copies you may need to inspect.
- Match tells you when the DAW could not keep the winning settings.
- REAPER and Renoise keep listening trials separate even when their names match.
- Long project reads keep the latest question and answer even when the tool results are too large to
  reopen. Kumi warns when it cannot save a conversation.
- Requests typed during startup or pasted while Kumi is working reach the right turn once.
- Finished replies survive a late disconnect, and streamed tool calls stay separate when a provider
  splits their names and IDs.
- Markdown exports keep report headings under the right speaker. Imports preserve conversation titles
  and avoid overwriting unreadable conversations or an import still in progress.
- Kumi protects the library index during interrupted writes and keeps a copy to roll back to if an
  update stops partway.
- Max device layout notes can appear when Live's browser leaves off the file extension.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.110

- Reading track routing and mixer settings in large Sets no longer loads every clip and device on
  those tracks.
- Live blocks unsafe Main input routes even when the track has a translated name.
- Undoing a device move in Live checks the original position and leaves later edits in place.

## 1.24.85 — 2026-12-17

Ships with bridge 1.0.109, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.109

- Kumi skips unsupported Willington components before loading them, preventing a startup freeze on
  Live 13.0b31 for macOS.

## 1.24.84 — 2026-12-14

Ships with bridge 1.0.108, as 1.24.83 did.

- Scheduled library scans wait while playback has paused learning. Kumi builds the sound index when
  you need it.
- Library searches use less memory and no longer miss entries after an interrupted refresh.
- Conversation lists pick up renamed projects even when another window saved the name.
- Kumi does less disk work while following playback in REAPER and Renoise.
- Closing Kumi stops outstanding sign-in and listening checks and lets the sound and music learners
  finish together.
- The Hermes plugin now installs Kumi 1.24.83, which warns when only an older Live is installed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.83 — 2026-12-14

Ships with bridge 1.0.108, as 1.24.82 did.

- Ask Kumi to describe a mix or track at the start of a judged run. Meters decide what stays, without
  sending audio for each change.
- Kumi can check up to four tracks for the likely source of a harsh or resonant peak.
- Live's judged runs steer edits into undoable tools and check for missing clip backups before
  cutting.
- Kumi can recover a stale Live reference when it finds one exact match, and suggests loadable Browser
  items when a device can't be found.
- Set rack chain levels in dB and single device parameters in the units Live displays.
- Setup explains when only an older Live is installed and stops before installing the Remote Script.
- Kumi reads plans a model sends as a JSON list inside a string.
- A masking estimate stays between 0% and 100%.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.82 — 2026-12-10

Ships with bridge 1.0.108, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.15 and Renoise tool 1.0.21, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- In Kumi for Hermes, a sound map of a very large library (160,000 sounds) stays quick to hover, pan
  and search with the whole map in view: a redraw took over half a second and now takes about a
  thirtieth.
- In Hermes, every script and every Max for Live device is asked first.
- A button that sends a request to Kumi's chat holds while it goes and never sends it twice.
- Kumi's views say when they're still reading or can't read, and a sound map that failed to load
  offers Try again.
- Nothing in Kumi for Hermes is cut off without a way to read it, and on a small map a find's card,
  the picks and the corner keep out of each other's way.
- The sound map follows a light or dark switch at once and Reduce motion while it's open, and an idle
  window redraws nothing.
- Make and the sound map answer the keyboard: arrows in radio groups, Escape to close Make, Enter to
  pick a sound.
- The status line says when Live is closed, and a job that can't say how far it is shows a moving bar.
- Kumi for Hermes's pane, sound map and Make use Hermes's own buttons, badges and tooltips, in its
  light and dark themes.
- HISTORY groups each change's steps under it, with one Undo for the change.
- Make names what it made by how and from what, never its seed, keeps its Make button in view, and
  offers only what it can do.
- A find's list says once what its sounds share, and on a short map it folds so the found sounds stay
  in view.
- On the sound map, Enter and Space pick the sound the arrows reach, and the keyboard stays on the
  map.
- Kumi's pane keeps its column on a 1024 px window.
- Kumi for Hermes: a reference comparison on a listen card shows the target, its spread and where your
  sound sits, in plain words.
- Kumi for Hermes: the sound map's find card reads at a glance: the kind once, the closeness range
  whole, and Zoom to them at its foot.
- Kumi for Hermes: the palette's ⋯ menu is Hermes's own menu.
- Kumi for Hermes: a sample folder that's no longer there is marked not found.
- Kumi for Hermes: lists fade at the edge that has more to scroll.
- Kumi for Hermes: two kept variations of one recipe are numbered in the palette, so they never read
  alike.
- Kumi for Hermes checks on Kumi less often while only the composer chip shows it.
- Kumi for Hermes: Kumi's pane stays readable in narrower windows, and slides in from the edge in very
  narrow ones.
- Kumi for Hermes: in a narrow window, finds and measurements wait in Kumi's pane instead of opening a
  tab beside the chat.
- Kumi for Hermes: screen readers say each sound as the arrow keys move over the sound map.
- In a narrow Hermes Desktop window with Kumi's pane in view, a sound search no longer opens a tab by
  itself: the pane offers it at its top (Show on the map).
- Kumi's pane keeps its status, FOCUS and HISTORY on screen when Hermes Desktop runs its column past
  the window's edge.
- Kumi's hints in Hermes Desktop use Hermes's own tooltips.
- Kumi for Hermes installs from git again on Hermes v0.22.7 and v0.23.0: Hermes's install scan no
  longer stops it.
- Kumi's HISTORY shows a project's path on whole lines, broken between folders, in Hermes Desktop's
  pane and on the dashboard.
- A loop made in Kumi says its bars and tempo on its card.
- Kumi answers questions about a whole project faster: it reads many tracks, devices and settings with
  one script and keeps only what the answer needs (Live, REAPER and Renoise).
- Kumi for Hermes no longer lists a sample folder twice on macOS when typed in another letter case,
  nor lets it be added again under the disk's spelling.
- Kumi for Hermes now locks its chat script-trust record across concurrent Hermes processes (failing
  closed without overwriting unreadable records) and no longer leaves its runtime stuck settling when
  a reply arrives right at a timeout or stop.
- Kumi for Hermes keeps at most one parsed sound map in memory across the dashboard and chat tools,
  frees the previous map before parsing a new scan, and no longer pins a map just to count sounds in
  /kumi doctor.
- Fixed compressed audio decoding (MP3, FLAC, Ogg, M4A) on Windows when Kumi hands canonicalized
  verbatim paths to ffmpeg.
- Refuse malformed AIFF and WAV files with invalid sample rates or channel counts before decoding them
  into memory.
- REAPER on Windows on Arm (ARM64EC) now accepts Kumi's x64 extension during setup and doctor checks.
- Bridge status and doctor checks now inspect the installed receipt's target and reference file
  instead of failing after a Renoise version bump or portable REAPER change.
- Scanning a music library no longer re-reads all pending style vectors from music.db for each of the
  first 1,000 songs.
- On Windows, Kumi's folder permission check for REAPER and Renoise bridges now rejects protected
  folders that grant access to other accounts or lack a single non-inherited full-control allow rule
  for the current user.
- Setting up Live through an agent host now never downgrades a newer Kumi Ears device when run from an
  older Kumi, and recovers cleanly if writing the Kumi Ears record is interrupted or obstructed.
- Adding up to 10,000 lassoed sounds to a palette from the browser map (`/map open`) now succeeds
  instead of failing past about 1,050 sounds.
- `kumi update` now verifies the downloaded bundle's SHA-256 checksum and checks its archive entries
  before extracting any files.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.108

- Kumi's Live extension now sends pointer events only to signed-in connections and closes unsigned
  connections that buffer oversized trailing data.
- Drum Rack pad load undo now refuses to clear a pad if its sample, device settings, parameters, chain
  mixer, or pad mute/solo changed since Kumi loaded it.

### REAPER extension 0.1.15

- On Windows, the REAPER bridge's folder permission check now verifies access rules instead of only
  owner and DACL protection.
- Enforce the four-connection authenticated client limit across concurrent handshakes instead of only
  at socket accept.

### Renoise tool 1.0.21

- The Renoise bridge enforces its four-client limit when concurrent handshakes finish, refusing excess
  connections cleanly.

## 1.24.81 — 2026-11-10

Ships with bridge 1.0.107, as 1.24.80 did.

- In Hermes, add a sample folder by its path: in the sound map's Sample folders (type, paste or choose
  it, then Add and scan), with `hermes kumi samples add <folder>` in a terminal, or with `/kumi
  samples add <folder>` in a chat.
- In Hermes, adding a sample folder and its first scan take one approval.
- In Hermes, a scan reads a sample folder you added from the terminal even when Kumi was already
  running, and says which folder it had to leave out (an unplugged drive, say).
- In Hermes, allowing scans for the session or for always covers the folders that approval named:
  after you add a folder, the next scan asks again.
- A sound library of up to about 290,000 sounds gets its map in Kumi for Hermes; before, one over
  about 134,000 sounds got no map or sound search.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.80 — 2026-11-10

Ships with bridge 1.0.107, as 1.24.79 did.

- On `/map` in the terminal, drag with the middle button to move around, and hold Shift (or Ctrl)
  while dragging a box to add more sounds to your picks; Esc or a click on empty space clears them.
- Drag a sound on `/map` to put it where you like; Kumi remembers, and Shift+R puts it back.
- `l` on `/map` lays your sounds out by character, texture, key, tempo, family, length or folder, and
  back to similarity.
- Sounds you make on `/map` are listed under it; press their numbers to make the next sound from them.
- `e` on `/map` opens every option for making a sound: steer it darker, punchier, repitched or
  reversed, and choose how Resonate pairs, how Modulate modulates and how a Loop plays (in your DAW's
  tempo).
- `v` on `/map` grows one sound toward another: seven sounds along the way, drawn as a path you can
  play, keep and make from.
- The browser's map (`/map open`) pans with the middle button, adds Shift-lasso picks together, lays
  sounds out other ways, and asks for more like the sounds you picked.
- `n` on `/map` picks more sounds like the ones you picked.
- In Kumi for Hermes, adding a sample folder and building the sound map work with no DAW open.
- The Hermes sound map fills its pane, with its tools, groups (each in its own shape), a player for
  the sound you click and your picks' actions floating over it.
- The Hermes map lays its sounds out by similarity, character, texture, keys, tempo, families, length
  or folders, and they move to their new places.
- Grow on the Hermes map: a vine from one sound toward another whose buds you hear, keep and make
  from, and a handle that grows any point between.
- The Hermes palette is a drawer of waveform cards, each with Use…, that folds to one row and resizes.
- On a wide Hermes map, the Make panel opens beside it.
- An empty Hermes sound map offers its next step, setting Kumi up or scanning your samples, and shows
  a scan's progress.
- When Hermes finds sounds, the map frames them once, then keeps the view you set as the palette or
  Make opens.
- The Hermes sound map glows: each family lights the map in its own colour, with its name and count
  over its sounds, and every sound has a soft halo under its shape.
- Zoomed in, sounds on the Hermes map carry their names where there is room.
- What plays on the Hermes map pulses as loud as it is, the label beside a sound shows its waveform,
  and with hover-to-play on the pointer leaves a trail in the colours of what it played.
- A sound keeps its colour and shape off the Hermes map: on palette cards, and a sound Kumi made wears
  the colours of the sounds it came from; point at it and the map rings them.
- The Hermes map's corner shows how many sounds it holds, the layout as a button, the zoom, and what
  the pointer and keys do right now; at first it also lists three first steps.
- On the Hermes map, a box counts the sounds it holds as you draw it, the sound under the pointer is
  joined to the five nearest it, and a new layout's sounds fly to their places as a swarm.
- Kumi's connection dot in Hermes pulses at your DAW's tempo while it plays.
- When nothing has changed yet, Kumi's pane in Hermes Desktop offers three requests to try.
- Kumi for Hermes can use the REAPER extension or Renoise tool that a standalone Kumi already put in,
  without replacing it, so both can be used on the same computer.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.79 — 2026-11-09

Ships with bridge 1.0.107, as 1.24.78 did.

- Kumi for Hermes can read a whole song's form in Live, playing the Arrangement once while you wait,
  as long as Hermes's tool deadline allows
- A sound Kumi made shows its waveform in the sound map's palette.
- "More like these" works with several sounds picked: Kumi finds sounds near each of them.
- Make a sound from as many sounds as you pick: the limit of 16 (8 for a stack) is gone.
- Steer any make before it renders: darker or brighter, punchier or softer, shorter or longer, a
  filter, drive, lo-fi, width and space, plus a pitch range, reverse, start, delay, pan and level
  drawn for each sound.
- Grow one sound toward another and hear the sounds in between; one seed is one path.
- Loops come as beats or melodies in any meter, steered by swing, density, fills, ghost notes, rolls,
  each drum's busyness and where the hits cluster; melodies take any key and scale, microtonal tunings
  included.
- Resonate lets you choose who rings through whom (in order, every other one, bright through dark, a
  chain…), and Modulate which sound is shaped and how.
- The Hermes Make panel gets a Loop tab (a beat or a melody, at your project's tempo), choices for
  Resonate and Modulate, and Steer with a Surprise button on every way of making a sound.
- Choose sounds you made and make new ones from them, generation after generation; Back returns to the
  sounds before.
- A modulate result shows each of its stages, so you can see how the sounds were shaped.
- Use… puts just the sound's name and id in the chat, so you say what to do with it.
- On the Hermes sound map, a left-drag draws a box that picks sounds, Shift adds another box, and the
  middle button (or a trackpad's two-finger scroll) moves the map.
- A sound on the Hermes map plays the moment the pointer reaches it.
- Esc, a click on empty map, or Clear lets go of the picked sounds.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.78 — 2026-11-09

Ships with bridge 1.0.107, as 1.24.77 did.

- Kumi's sound map in Hermes Desktop and the dashboard plays a sound as the pointer rests on it, picks
  sounds with a box, and keeps your palette under the map, where its sounds play, come out, move and
  load as a kit.
- Hermes can read and edit the same palette: "add these kicks to my palette", "what's in my palette?",
  "load my palette as a kit".
- Kumi's sound map in Hermes has a Tiles view: each sound becomes a square tile in its group's colour,
  and the dots morph into tiles and back.
- The sound map moves: sounds pop in, glow under the pointer, ripple while they play, and fly into
  your palette when you add them.
- Kumi for Hermes builds Serum 2 presets with mod-matrix routes, such as LFO 1 to the filter cutoff at
  a set depth.
- Kumi's sound map in Hermes makes new sounds: pick some (or use your palette), press Make…, and
  cross, fuse or stack them; reroll for another take, keep the ones you like in your palette, or use
  one on a pad or track.
- In Hermes, Kumi makes new sounds from yours: cross them (blend, attack, resonate, modulate), fuse
  them into a texture, a loop or a long smear, or stack them into one hit, and reroll for another
  take.
- Ask Hermes "blend these three kicks" or "make a texture from my palette", keep a result in your
  palette, and put it on a pad like any sound.
- Kumi for Hermes can measure several sounds at once, audition candidates against a reference, shape a
  part's groove and render a track's own audio in Live, as Kumi itself does
- The sound map's Make panel is compact enough to use beside the chat: pick Cross, Fuse or Stack, then
  a way, and each result has a play button by its waveform.
- On a large sound map, the sound under the pointer stands out with a ring and a readable name, and
  new palette sounds scroll into view as they land.
- The sound map's Make panel keeps showing the sounds it makes from once its results fill it.
- Kumi for Hermes can read a whole song's form in Live (its sections, energy and hooks), playing the
  Arrangement once while you wait: up to about 6½ minutes with Hermes's default tool deadline, or 15
  if you raise it

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.77 — 2026-11-08

Ships with bridge 1.0.107, as 1.24.76 did.

- Kumi for Hermes can measure your sounds in place, audition candidates against a reference and pick
  the best, compare a part's groove and tighten it, and render a track's clips to a file, as Kumi
  itself does (Live; a minute of listening at most)
- AIFF samples play on Kumi's sound map in Hermes Desktop and the dashboard.
- A sound whose file is gone, or that can't play there, leaves the map quietly instead of raising a
  notice for each one; one line counts them, with Show them and Rescan.
- Make new sounds from your own: cross samples into one (blend, attack, resonate, modulate), fuse them
  into a texture, a loop or a long smear, or stack them as one hit — on PALETTE, with `d` on the map's
  picks, or by asking Kumi; `r` rerolls a variation.
- `kumi design --json` renders one of these headless, for scripts and Kumi for Hermes.
- Kumi for Hermes can judge a change by ear against a reference, tune a plug-in toward it in rounds,
  and make a wavetable from one of your sounds (Live)

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.76 — 2026-11-08

Ships with bridge 1.0.107, as 1.24.75 did.

- Kumi can now set up Serum 2 modulation: an LFO, envelope, macro, velocity, note, mod wheel or pitch
  bend moving one of 163 controls at the depth you ask (LFO depth included), each measured in Serum
  2.1.5 itself.
- Kumi for Hermes can judge changes by ear against a goal in rounds, tune a plug-in toward it, and
  write wavetables from your sounds, as Kumi itself does (Live)
- Kumi never writes a new wavetable over a file that's already there, even when two are written at
  once
- Kumi for Hermes never downloads ffmpeg, and its judged listening plays at most a minute a pass,
  lead-in included, keeping what it hears in its own folder
- Kumi says where a wavetable it made really went: Vital's own folder, or the User Library's
  Kumi/Wavetables for Serum 2

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.75 — 2026-11-08

Ships with bridge 1.0.107, as 1.24.74 did.

- Kumi for Hermes makes the changes you ask for without an approval prompt by default; turn on "Ask
  before each change" in its settings to approve each one.
- Kumi for Hermes runs the scripts you ask for without an approval prompt by default; turn on Ask
  before each change to approve each one. A script in a chat that has read outside content is still
  asked every time, with its code.
- Kumi can now set Serum 2's oscillator unison, detune, blend, wavetable position and warp, filter
  type, cutoff, resonance and drive, envelope times and sustain, LFO rate, macros, routing levels and
  the other synth controls. Each was measured in Serum 2.1.5 itself, so a request like "make a Serum 2
  pad" now builds.
- Serum 2's arpeggiator controls and main tuning are linked to the fields they really change.
- Kumi for Hermes reads Kumi's recipes and the way to configure more knobs in a plug-in's guide, and
  can open a plug-in's window so you can click Configure, as Kumi itself does
- Kumi for Hermes builds a plug-in preset with up to 512 settings, as Kumi itself does

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.74 — 2026-11-06

Ships with bridge 1.0.107, as 1.24.73 did.

- Kumi for Hermes builds presets for Serum 2, Pro-Q 4 and Ozone 12, only for the exact version you
  have installed, and puts them in Live's User Library when you approve (Live only).

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.73 — 2026-11-06

Ships with bridge 1.0.107, as 1.24.72 did.

- In Kumi for Hermes on Live, a fader change's approval says what it changes from (for example "from
  -6.0 dB to -4 dB").

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.72 — 2026-11-06

Ships with bridge 1.0.107, as 1.24.71 did. Ships with REAPER extension 0.1.14, which REAPER loads when
it restarts; `kumi update` puts it in.

- Live listening warns that the Set may be modified without claiming Live confirmed its modified flag.
- Kumi for Hermes tells you when Kumi kept a copy of your project before a change, and why.
- Kumi in Hermes tells you when it kept a copy of your Live Set before a long or destructive plan,
  with the copy's file name.
- In Live, a fader change's approval says what the volume changes from as well as what it changes to.
- In Kumi for Hermes, approvals on Live name Main ("on Main"), FOCUS numbers tracks as the look does,
  and the clip FOCUS shows can be launched.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.14

- Kumi sets ReaComp's Threshold and Ratio by their text, so a mastering change's glue compression is
  set as asked.

## 1.24.71 — 2026-11-06

Ships with bridge 1.0.107, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- In Hermes, Kumi finds sounds by their tempo, key, length and type, and says why each one matched.
- Kumi in Hermes runs Python in Live and Lua in REAPER and Renoise, each script asked with its code,
  and asked every time once the chat has read web content.
- Kumi in Hermes makes variations of a clip, MIDI item or pattern, each take approved as drawn and
  undone by its own HISTORY id.
- Listening measures wide and opposite-polarity stereo audio accurately, including its spectral
  balance and crest factor.
- Compare approved reference-track excerpts and use up to five references as a measured target, with
  spreads, explicit missing-data coverage and reusable retained audio.
- Kumi for Hermes can measure an approved Live Arrangement track or mix window against a reference
  file after its devices and before its fader, using preinstalled Kumi Ears and verified cleanup.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.107

- Kumi can set where Live starts playing apart from the playhead, and its undo puts both back.
- After a listen in Live, Detail View shows the clip you had open again, not the device.

## 1.24.70 — 2026-11-05

Ships with bridge 1.0.106, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.13 and Renoise tool 1.0.20, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- In Hermes, a change of several steps shows as one change in HISTORY.
- Kumi for Hermes can build from a YouTube tutorial: Hermes reads its transcript and looks at the
  moments its values are shown, without downloading the video.
- In Hermes, when Kumi won't make a change in your DAW, it says why; asked to group tracks in Live, it
  says to select them and press Cmd+G.
- Kumi for Hermes has its own guide, in English, Japanese and Chinese.
- FOCUS shows a REAPER plug-in parameter's value as the plug-in prints it, not as a raw number.
- In Hermes, Kumi can route a Live track's output to a group, a bus or another track; it never changes
  a track's input, arms it, or changes its monitoring.
- In Hermes, one look at your project now puts what's selected, what Kumi changed and what changed
  since first, with the steps Kumi can take, so an ordinary request takes fewer calls.
- In Hermes, when the DAW isn't answering (a dialog open, say), Kumi says so at once instead of naming
  a pretend project.
- In Hermes, Kumi can add a chain to a Live rack. It says before you approve that only Live's own Undo
  (Cmd+Z) takes the change back.
- Sound searches can combine indexed tempo, key, duration, instrument class and loop or one-shot
  filters, with short reasons distinguishing name/folder matches from measured descriptors.
- Similar-sound results show closeness relative to the current sound map, alongside indexed tempo, key
  and note values.
- Kumi for Hermes can render an approved, bounded REAPER or Renoise track or mix and compare its
  measurements with a reference, reporting whether temporary rendering state was restored. Live
  continues to measure audio files; Live track listening is not yet available.
- Kumi for Hermes can start when Hermes is launched as administrator on Windows.
- In Hermes, moving a device on Live is its own change, approved knowing only Live's Undo takes it
  back, instead of an undo that came back unsure and left the device moved.
- In Hermes, an approval on Live names what each step works on ("on Main", "on EQ Eight (on Main)")
  instead of a bare ref.
- Kumi for Hermes explains how to ask for a new rack chain when a plan uses Live's other name for the
  action.
- In Hermes, Kumi never acts from Hermes's background review of a chat: only from your own turns,
  whatever you allowed for the session.
- In Hermes, Kumi starts and stops playback in your DAW, and never starts a play that would record.
- A Lua script in Renoise or REAPER that only reads, or that Kumi stops at its time limit, now gives
  its value or says it was stopped, instead of looking as if it ran with nothing to say.
- Hermes library scans read only audio files in approved folders, leaving presets, projects and
  existing learned nonaudio records untouched.
- In Hermes, place an approved sound in a new Simpler or an empty Drum Rack pad; pad loads explain how
  to take them back with Live's own Undo.
- Kumi can read a plug-in's guide, configured controls and verified format knowledge before planning a
  patch.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.106

- Support Live 12.4.25b1 on Apple silicon with Willington Follow Actions, device tools, rack zones and
  native editing.
- After Kumi undoes placing a sample, Live's own Undo brings the clip or Simpler back with its sample,
  no longer offline.

### REAPER extension 0.1.13

- Kumi's REAPER extension exposes an exact, read-only render preflight and refuses a guarded render
  whose tempo-map duration exceeds its approved window.
- Kumi's REAPER extension keeps a project's Kumi id only while a connected standalone Kumi asks it to.
  Kumi for Hermes never asks; a standalone Kumi connected beside it can still keep the id. Older Kumi
  versions never ask, so the newer extension names their projects by path.

### Renoise tool 1.0.20

- A script Kumi runs can't turn off its own time limit.
- Kumi's Renoise tool exposes an exact, read-only render preflight, refuses extra, clipped or
  irregular guarded windows, and restores a render-owned tempo only after rendering stops within the
  approved deadline; a different producer tempo is left unchanged and reported.
- Kumi's Renoise tool keeps a song's Kumi id in its tool_data on save only while a connected
  standalone Kumi asks it to. Kumi for Hermes never asks; a standalone Kumi connected beside it can
  still keep the id. Older Kumi versions never ask, so the newer tool names their songs by path.
- Guarded track listening restores the edit cursor after rendering without changing follow-player or
  overwriting a producer's changed selection.

## 1.24.69 — 2026-11-05

Ships with bridge 1.0.105, as 1.24.68 did.

- Kumi for Hermes gives clearer next steps when a listening model cannot interpret measurements or a
  sample folder cannot be used.
- Kumi no longer says a track with no name is selected in REAPER or Renoise when nothing is.
- Hermes can generate sound effects and transcribe approved audio with Mirelo, using exact quotes and
  a durable credit cap.
- Mirelo jobs keep their known charges through failed downloads and recover without creating a second
  paid job.
- `hermes kumi doctor` no longer asks you to check Hermes's default approvals, which still ask before
  each Kumi change.
- In Hermes, what changed while Kumi was away is still there after a look at your selection.
- In Hermes, Kumi no longer adds a Live rack chain it couldn't take back, and never drives Live's
  menus.
- In Hermes, Kumi's note-writing steps now explain Live's notation and Renoise's limits, so beats and
  basslines come out right the first time.
- In Live, pressing Cmd+Z after Kumi undid a device it loaded no longer crashes Live.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.68 — 2026-11-05

Ships with bridge 1.0.105, as 1.24.67 did.

- Kumi can set a Live track's volume, pan and sends to a level as Live shows it (-6 dB, 25L), placed
  exactly where Live shows that level; a level Live can't show is refused with the nearest ones it
  can.
- Hermes can scan approved sample folders, stop a scan, find similar sounds on their map, and measure
  or compare audio while keeping the exact files it heard for playback.
- Kumi for Hermes names your DAW as Live, REAPER or Renoise and says what to do next when it can't
  connect, set up or undo a change from before a restart.
- `hermes kumi doctor` checks Kumi's part in the DAW against the running runtime's own reading, names
  the DAW Kumi is actually connected to, and no longer creates Kumi's data folder in a profile Kumi
  never ran in.
- Kumi for Hermes won't undo a change to a Live track's mixer, the tempo or a device's parameters that
  you've since changed by hand; its undo preview shows each value as it is now and as the undo would
  put it back.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.67 — 2026-11-05

Ships with bridge 1.0.105, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Connect a Mirelo account for sound effects, audio extension and inpainting, and audio-to-MIDI;
  enable it separately for each task in /audio after explicit onboarding.
- Configure self-hosted audio alternatives and optional fallback, including native MuScriptor
  audio-to-MIDI servers.
- Removing Kumi, or `kumi bridge` updating its copy, now leaves alone a copy of REAPER's extension or
  Renoise's tool in another of the DAW's folders that another Kumi installation put in, or that no
  longer says which Kumi installation it belongs to.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.105

- On Windows, Live starts without waiting for AbletonMcpBridge's check of its files' permissions,
  which now runs beside it.

## 1.24.66 — 2026-11-04

Ships with bridge 1.0.104, as 1.24.65 did.

- After /map closes, the mouse works in Kumi again (clicks on the tabs and FOCUS, the wheel) in
  Ghostty, tmux and other terminals that keep one mouse mode.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.65 — 2026-11-04

Ships with bridge 1.0.104, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.12 and Renoise tool 1.0.19, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- Kumi learns your library about a fifth faster, using less CPU.
- A big sound library takes about a fifth less memory while Kumi runs.
- A big sound library's log takes less memory while Kumi runs.
- On Windows, setting up REAPER or Renoise, updating their bridges and `kumi doctor` finish sooner:
  Kumi sets and checks its files' permissions without starting PowerShell.
- When Live has AbletonMcpBridge as a Control Surface but couldn't start it, Kumi now says why (its
  port held by another program, say) and what fixes it, instead of asking you to choose it again.
- With the bridge already up to date, kumi bridge now puts back what keeps Live from starting it: its
  files' permissions, and its Remote Script's files.
- Kumi starts a little faster on macOS and Linux: it finds the open DAW without running ps.
- Kumi reconnects to Live sooner: at once when its link to Live drops, within a quarter second as Live
  comes back from opening another Set, and as soon as Live answers when it's still opening as Kumi
  starts.
- `kumi update` and `kumi update --check` find the newest release a little sooner.
- Kumi can now change a Max for Live device that's already there, its own or anyone's, into a new
  device beside it, without touching the original.
- A control written into a Max for Live device's patch is no longer made as a stray box off the face:
  Kumi asks for it as a control, which it places on the face and names.
- Undoing a clear of part of a clip works after Kumi's undo has brought back the rest of that clip,
  deleted since.
- The input box, the side pane and what opens over the conversation sit in rounded frames, with titles
  and the keys that apply in the frame's top edge; the frame with the keyboard is brighter, and a
  one-line message takes two rows instead of three.
- Each command has an icon in the `/` menu and the help, coloured by what it's about.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.104

- On macOS, with Kumi open, Live's UI no longer stalls briefly while you click through tracks.
- Kumi's Live bridge costs Live a little less while it waits, Kumi open or not.
- When AbletonMcpBridge can't start, it now says why in Live's status bar, and what it found wrong
  with Kumi's bridge files.
- Undoing a clip Kumi copied into the Arrangement works after a clip was added or removed before it on
  its track.

### Renoise tool 1.0.19

- In a big song, FOCUS's pattern costs Renoise much less to keep fresh, and in a dense song it shows
  the whole stretch around your cursor.
- FOCUS shows a Renoise song sooner at start: it no longer waits for Kumi's catch-up to finish reading
  the song.

## 1.24.64 — 2026-11-03

Ships with bridge 1.0.103, as 1.24.63 did. Ships with REAPER extension 0.1.11, which REAPER loads when
it restarts; `kumi update` puts it in.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.11

- With Kumi closed, its REAPER extension costs REAPER less.

## 1.24.63 — 2026-11-03

Ships with bridge 1.0.103, as 1.24.62 did.

- Kumi is ready sooner at start with /fast on: it no longer waits for your provider's model list, and
  a conversation you continue shows sooner.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.62 — 2026-11-03

Ships with bridge 1.0.103, as 1.24.61 did.

- Kumi learns short compressed sounds (OGG, MP3, FLAC) faster, on less CPU.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.61 — 2026-11-03

Ships with bridge 1.0.103, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with Renoise tool 1.0.18, which Renoise loads when it restarts; `kumi update` puts it in.

- With Claude models, Kumi marks where its last request ended for the prompt cache, as Anthropic
  advises for a step that makes many tool calls at once.
- With a ChatGPT sign-in, a message you type after a pause reaches the model sooner: Kumi checks or
  reopens its connection while you type.
- /map opens again at once: Kumi keeps the map it drew while your library and music stay the same.
- Starting Kumi without a DAW no longer says it's connecting to Live.
- A big map opens sooner the first time.
- `kumi update` is up to most of a second faster: it unpacks the new Kumi while it downloads.
- When you reopen REAPER or Renoise, Kumi reconnects and fills FOCUS a little sooner.
- On Windows, Kumi sees whether Live is open, and which program holds its ports, without starting
  PowerShell: `kumi doctor` and reconnecting after a Set switch are quicker.
- After installing, the first REAPER or Renoise connect is a little quicker on macOS.
- A big sound library takes about a quarter less memory while Kumi runs.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.103

- On Windows, Live's bridge starts faster: it checks its own files' permissions without starting
  PowerShell.

### Renoise tool 1.0.18

- Kumi's catch-up and big reads of a Renoise song finish sooner, about a fifth while stopped, and
  Renoise's screen stays smoother as Kumi reads.

## 1.24.60 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.59 did. Ships with Renoise tool 1.0.17, which Renoise loads when it
restarts; `kumi update` puts it in.

- When you start Kumi before REAPER or Renoise, it reads your project as soon as you open the DAW,
  instead of waiting for your first message.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.17

- Kumi's reads of a Renoise song answer about 20 ms sooner each, at connect, in FOCUS and during a
  turn.

## 1.24.59 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.58 did.

- The project's name, the connection light and FOCUS show a little sooner when Kumi connects to your
  DAW, and FOCUS follows your clicks in the DAW more closely.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.58 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.57 did.

- A message you type after a pause reaches a cloud model sooner: Kumi readies the connection and your
  sign-in while you type.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.57 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.56 did.

- On Windows, Kumi checks and protects its sign-in file itself instead of starting PowerShell, so it
  gets to its first answer sooner and saves a sign-in faster.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.56 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.55 did.

- In REAPER, FOCUS shows what you're working on as soon as Kumi has read your project, about a tenth
  of a second sooner at start.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.55 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.54 did.

- With an API key, the first message after Kumi starts reaches the model sooner: it reuses the
  connection Kumi opened to check the model, instead of opening another.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.54 — 2026-11-03

Ships with bridge 1.0.102, as 1.24.53 did. Ships with Renoise tool 1.0.16, which Renoise loads when it
restarts; `kumi update` puts it in.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.16

- Catch-up after connecting to Renoise reads the song's patterns faster.

## 1.24.53 — 2026-11-02

Ships with bridge 1.0.102, as 1.24.52 did. Ships with Renoise tool 1.0.15, which Renoise loads when it
restarts; `kumi update` puts it in.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.15

- Renoise's own undo and redo of a load or a kit into an empty instrument show in HISTORY, and Kumi's
  undo works after them.

## 1.24.52 — 2026-11-02

Ships with bridge 1.0.102, as 1.24.51 did.

- In Live, when a goal pauses or ends, each candidate goes back as the goal found it, without Kumi's
  limiter, apart from a knob you turned during the search.
- In Live, a goal replaces its last best only when it can tell you haven't changed it; otherwise the
  new best goes beside it, and Kumi says why there are two.
- In Live, a goal without Max for Live hears its candidates, rather than silence.
- In Live, a goal no longer changes the gain of a Limiter you put last on a track.
- In Live, a paused goal's best waits muted, so the part isn't heard twice.
- In Live, a goal that can't start takes its safety Limiters off again.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.51 — 2026-11-02

Ships with bridge 1.0.102, as 1.24.50 did. Ships with Renoise tool 1.0.14, which Renoise loads when it
restarts; `kumi update` puts it in.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.14

- A device a meta device or automation is moving can be changed and undone, where Kumi refused at
  random, saying it had changed in Renoise.
- Kumi's undo of deleting a device aims a meta device on the same track at it again.

## 1.24.50 — 2026-11-02

Ships with bridge 1.0.102, as 1.24.49 did. Ships with REAPER extension 0.1.10 and Renoise tool 1.0.13,
which REAPER and Renoise load when they restart; `kumi update` puts them in.

- REAPER: a MIDI variation stays Kumi's once written, whether its timing was loosened, it's a chord,
  or its item is imported MIDI, trimmed or ignores the project tempo, so "change the rest" and "drop
  the rest" include it.
- REAPER: a variation of a looped MIDI item keeps looping, and a pooled MIDI item can be varied. A
  change to a pooled take says it reached the whole pool, and how many items.
- Loosening a MIDI take's timing keeps its notes inside it and no longer overlaps notes of one pitch,
  which could cut the later one short.
- REAPER: a tempo-synced LFO keeps the speed asked for, and Kumi's undo puts it back.
- REAPER: an undone parameter modulation says what's really left: none of it is saved with the
  project.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.10

- Catch-up now sees edits to a pooled MIDI item's notes; a project from before this update reports its
  pooled items as changed once.
- A MIDI take's row says its ticks (`ticksPerQuarter`, `tickAtStart`) and its source's end, pooled
  MIDI takes read as MIDI and say `pooled`, and a variation of a looped MIDI item keeps looping.

### Renoise tool 1.0.13

- Undoing a sample's polarity flip in Renoise now shows in HISTORY.

## 1.24.49 — 2026-11-02

Ships with bridge 1.0.102, as 1.24.48 did. Ships with Renoise tool 1.0.12, which Renoise loads when it
restarts; `kumi update` puts it in.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.12

- Kumi's undo of a kit or a load into an empty instrument gives back its own volume, transpose, MIDI
  settings and macros.
- Kumi's undo of deleting an instrument gives back its name, where it left the name of a temporary
  file.
- Deleting a sample FX chain or a device in one puts back what its meta devices aim at, and a chain
  with a running meta device can be changed.
- Kumi can undo its lines after an instrument or phrase is made, moved or deleted, where it refused.

## 1.24.48 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.47 did.

- What Kumi heard now shows as a spectrum you can read: each band to scale on a frequency axis, in dB
  per octave with a marked scale, and the mix's tilt.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.47 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.46 did. Ships with Renoise tool 1.0.11, which Renoise loads when it
restarts; `kumi update` puts it in.

- In REAPER, Kumi can find your own projects by what's in them: their tracks, FX, media and tempo.
- In Live, a goal's search no longer moves a plug-in's output or makeup gain.
- In Live, a goal's search finds a device's knobs after you add a device or a track above it, and
  leaves alone a device you deleted.
- A goal says why when it couldn't keep its best.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.11

- Undoing a plug-in's program or auto-suspend in Renoise now shows in HISTORY, and Kumi's undo of them
  still works afterwards.

## 1.24.46 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.45 did. Ships with Renoise tool 1.0.10, which Renoise loads when it
restarts; `kumi update` puts it in.

- Asked about a project it couldn't read, Kumi says why, instead of saying it doesn't know it.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.10

- Kumi's undo of your newest change to notes, lines or phrases works after you undo and redo it in
  Renoise.

## 1.24.45 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.44 did. Ships with REAPER extension 0.1.9, which REAPER loads when
it restarts; `kumi update` puts it in.

- In REAPER, the mixer in FOCUS has meters that move as your tracks play.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.9

- The extension reads a mixer's meters on their own, so they can be read often.

## 1.24.44 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.43 did. Ships with Renoise tool 1.0.9, which Renoise loads when it
restarts; `kumi update` puts it in.

- A Max patch can run GenExpr once per channel in `[mc.gen~]`, or across a multichannel signal's
  channels in `[mcs.gen~]`, as it could in `[gen~]`.
- A gen box whose code is in its text or a file it names, such as `[gen~ @expr …]`, is made as
  written, not made empty.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.9

- A goal in a very long, dense song keeps its best from what it listened to, rather than failing at
  the last step.
- Changing a pattern's length in a dense song holds Renoise for much less time.

## 1.24.43 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.42 did. Ships with Renoise tool 1.0.8, which Renoise loads when it
restarts; `kumi update` puts it in.

- When Kumi restarts REAPER to put its extension in, it no longer sends you to the recent list when
  REAPER brings your project back by itself.
- In Renoise, Kumi can look through your own songs: find one by words, tempo or a sound in it, and see
  its tracks, devices and instruments, as `my_sets` does for Live Sets.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Renoise tool 1.0.8

- On Windows, a preset Kumi saves goes to the Documents folder Windows says, so a Documents folder
  kept in OneDrive gets it.

## 1.24.42 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.41 did.

- REAPER: variations of a MIDI item now change its notes. Before, every MIDI item was treated as
  audio, so its takes only changed the take's settings and MIDI operators were refused.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.41 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.40 did.

- A listen in a dense Renoise song waits while Renoise reads its tempo commands, instead of asking to
  be tried again.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.40 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.39 did.

- In Live, a goal's notice names the track its best is really on when an older "Kumi · Goal best" is
  still in the Set.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.39 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.38 did.

- A JavaScript regular expression with a quote in it no longer colours the rest of its line as a
  string.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.38 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.37 did.

- With several Lives installed, Kumi reads Max's objects from the Live that's open, the Max a device
  made now runs in. `KUMI_MAX` names another.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.37 — 2026-11-01

Ships with bridge 1.0.102, as 1.24.36 did.

- `-r <name>` and the conversation picker see a conversation renamed or pinned twice in one second,
  and a name or pin a rollback left behind follows its conversation again

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.36 — 2026-11-01

Ships with bridge 1.0.102, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- HISTORY and NOW draw more of Kumi's changes: new tracks among the Set's, locators on the timeline, a
  clip's warp markers, a WAV or AIFF clip's waveform with the part that plays, routing (tracks sent to
  one bus meet there) and the transport's settings.
- A change Kumi makes across several tracks in one go, such as muting the drums, the bass and the
  keys, is one HISTORY entry, with one picture of each track's values and one undo.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.102

- Automation previews name their parameter and its range, and an applied automation change returns the
  points Live has, so HISTORY draws the lane exactly; audio clip previews say where the clip's sample
  plays from.

## 1.24.35 — 2026-11-01

Ships with bridge 1.0.101, as 1.24.34 did. Ships with REAPER extension 0.1.8 and Renoise tool 1.0.7,
which REAPER and Renoise load when they restart; `kumi update` puts them in.

- REAPER and Renoise: a goal's search no longer stops moving a track's other knobs when the DAW
  refuses one, and hears each generation's trials together.
- In REAPER, FOCUS's arrange view shows the part of the project REAPER's arrange view shows, as you
  scroll and zoom, with regions drawn from start to end and a row for each fixed lane.
- Kumi creates and edits presets for current and legacy FabFilter VST3 plug-ins using built-in
  formats.
- Kumi recognizes suitable installed FabFilter processors for mastering, mixing and sound design.
- Answers from ChatGPT come back sooner: Kumi keeps one connection open while you work and sends only
  what's new at each step.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.8

- When an action replaces every track in a REAPER project at once, Kumi knows it's still the same
  project, so what it read stays good.

### Renoise tool 1.0.7

- After Kumi maps a macro, Renoise's own undo of Kumi's earlier changes inside that instrument shows
  in HISTORY again.
- Kumi's watch of the Doofers, Splitters and Notepads it changed costs Renoise less: each device is
  read once a round, a couple at a time.

## 1.24.34 — 2026-11-01

Ships with bridge 1.0.101, as 1.24.33 did.

- Renoise on Windows: a change Kumi previewed before you quit and reopened Renoise isn't made in the
  reopened one; Kumi asks to preview it again.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.33 — 2026-10-31

Ships with bridge 1.0.101, as 1.24.32 did.

- Code in Kumi's answers is coloured by its language (JavaScript, gen~, Lua, Python and REAPER's EEL):
  its keywords, strings, numbers and comments, in every theme.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.32 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.31 did.

- In REAPER and Renoise, a drum kit Kumi makes keeps its sounds on keys in a row, in the order you
  asked for them, unless you ask for General MIDI's keys or bring MIDI written for them.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.31 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.30 did.

- A Drum Rack Kumi builds fills its pads in order from C1, row by row, in the order you asked for the
  drums, not on General MIDI's keys (ask for those, or name the pads, to have them).
- Drums Kumi writes for a Drum Rack play its pads: named by the pads' names, or by kick, snare, hat
  and the like, which find the pad that holds one.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.30 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.29 did.

- Under the hood, the screen, plain mode and `kumi -p` now reach your session through one set of
  requests only; nothing you see changes.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.29 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.28 did.

- Quitting Kumi just as it starts learning your library no longer waits a second and a half.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.28 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.27 did.

- A message typed while Kumi is starting is sent once it's ready, rather than turned away.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.27 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.26 did.

- The hints under the box, in the panels, in the map and in setup, and Kumi's notices, name the keys
  you give in keys.json.
- While Kumi answers, the row under the box says a message naming something with @ is sent after the
  answer, as it is, instead of "enter sends now".
- The screen keeps up while Kumi works: what you type and scroll no longer waits on Kumi's answer, its
  look at your project or its learning of your library.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.26 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.25 did.

- A track, device, sound, palette or technique named with @ and cut with Ctrl-W, Ctrl-K or Ctrl-U
  comes back still named when Ctrl-Y puts it back, so Kumi is told exactly that one.
- Words cut along with a long paste come back beside its [pasted 41 lines] chip with Ctrl-Y, not
  inside it.
- With REAPER or Renoise, `kumi export`, `kumi doctor`, `kumi library`, `/refresh` and `/memory` say
  your project or song, or "Live Sets" for what Kumi learned from your Live Sets, instead of Live's
  "Set".

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.25 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.24 did.

- keys.json now reaches the map and setup: `map.zoom-in`, `setup.later` and the others take the keys
  you give them.
- Type @ in the input box to name a track, a device, an instrument, or a sound, palette or technique
  of yours exactly: Kumi is told that one thing.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.24 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.23 did.

- Kumi's colours follow your terminal: light on a light terminal and dark on a dark one, switching
  when the terminal does. `"theme"` in settings.json can also fix them to `dark`, `light` or
  `colorblind`, a theme for red-green colour blindness.
- In the `/` menu, Tab completes a command's words too: `/palette use` lists your palettes, `/resume`
  your kept conversations, `/model` your models, `/slots listening` the models a slot can take, and
  `/export` its formats.
- `/model <id>` chooses a model by its id, such as `/model anthropic/claude-sonnet-5-5`.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.23 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.22 did.

- Kumi's keys can be changed in `~/.kumi/keys.json`: give an action other keys, or none, and Kumi says
  as it starts what it couldn't use.
- In Esc Esc's list, "Carry on from here in a copy" goes on from before any request in a copy of the
  conversation, leaving your DAW and the original as they are.
- Plain mode (`KUMI_UI=plain`) has `/btw`, `/goal`, `/loop`, `/jobs`, `/slots` and `/music`, and says
  which commands are only in the full-screen app.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.22 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.21 did.

- Esc Esc lists your requests, newest first, with how many changes each made: choose one, and Kumi
  tells you which changes it can't undo, then undoes the rest in your DAW and puts the request's words
  back in the box.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.21 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.20 did.

- Searching the palette for a word finds the sounds with it in their name, kind, pack or folder, not
  every sound in a home folder whose name has it.
- /takeback takes back your last request: Kumi undoes its changes in your DAW and puts your words back
  to edit and send again.
- A long paste stays a chip when its message waits, comes back with Alt-↑ or after a stop, or is
  brought back with ↑ or Ctrl-R.
- A message over 256 KB says so under the input box, before you press Enter.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.20 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.19 did.

- A command Kumi doesn't have says so while Kumi works, too, instead of reading as one to run once
  it's done.
- ctrl+o shows the whole conversation in detail, with what each step was given and gave back, a
  search, and the way to your terminal's scrollback or your editor.
- In ctrl+o's details, each answer from this session shows the model that gave it, when it started,
  and what it cost.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.19 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.18 did.

- A conversation's title, a technique, a job's line or a tool's error that was cut short no longer
  ends in a broken character.
- Kumi asks the terminal what it is as it starts, so pictures, notifications and full colour work over
  SSH too.
- When a technique offer or a question about another Set's conversation closes without an answer, Kumi
  follows you to a DAW you open again.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.18 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.17 did.

- While the model thinks, Kumi shows the headline of its reasoning and how long it has been thinking,
  in NOW and on the answer's own row, so a long think no longer looks stuck.
- The header shows how full the model's context is once it's past half (`contextMeter` in
  settings.json: auto, always or off), and each answer ends with a quiet line of its time, changes and
  tokens, or its share of your plan.
- The mouse wheel scrolls the help, a side answer or a job's details while it's open.
- A long paste shows as one [pasted 41 lines] chip in the input box; Kumi still gets all of it.
- Links in Kumi's answers open with a click in iTerm2, Ghostty, WezTerm, kitty, Windows Terminal and
  VS Code's terminal; elsewhere their address still follows the words.
- The `/` menu finds a command by what it does (`/hist` finds `/undo`), lists the ones you used lately
  first, and fits on a short screen.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.17 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.16 did.

- Tables in Kumi's answers are laid out in columns that fit the window, with numbers lined up on the
  right; a table still arriving waits until it's whole.
- /help shows every key and command in a panel that scrolls, instead of a note cut off partway; `?` on
  an empty box opens it too.
- A conversation you carry on comes back as you left it: its last 30 requests with their steps,
  pictures and listening rounds.
- A message of up to 256 KB, such as a long pasted log or lyric sheet, can be sent. A longer one says
  how long it is and goes back in the box.
- A message too long for the model's room, as a local model's can be, says how much room the model has
  instead of failing each time it's sent.
- Kumi writes less to the terminal while an answer streams in, so it keeps up better over SSH and in
  slow terminals.
- The `fullRepaint` setting redraws Kumi's whole window on each change, for a terminal that draws only
  the changes wrongly; it's on by default in Windows Terminal.
- Ctrl+R looks back through what you sent for the words you type.
- Ctrl+G opens the message you're writing in your own editor (the one VISUAL or EDITOR names), and
  brings back what you save.
- Ctrl+S puts the message you're writing aside, with its files; Ctrl+S in an empty box brings it back.
- A note, an imported conversation's title or a recipe's words that were cut short no longer end in a
  broken character.
- Scrolled up in a conversation, the request whose answer you're reading stays at the top (a click
  goes back to it), and the bottom row counts what came in below.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.16 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.15 did.

- `kumi -p "<request>"` runs one request and prints its answer, for scripts: `--json` prints every
  event, and the exit code says how it ended.
- A track, device or parameter whose name hides text can still be changed by name, in every DAW.
- A note whose velocity alone changed shows as changed in place in an exported page, not as a moved
  note.
- A long track or device name in what Kumi says changed since last time no longer ends in a broken
  character.
- Dragging across text in Kumi's window copies it as you let go, a double-click copies a word and a
  triple-click a line, and lines Kumi wrapped come out whole.
- Quitting Kumi leaves the conversation in your terminal's scrollback; `"transcriptOnQuit": false` in
  settings.json turns that off.
- `"mouse": "off"` in settings.json leaves the mouse to your terminal or tmux, for their own selection
  and copying.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.15 — 2026-10-29

Ships with bridge 1.0.101, as 1.24.14 did.

- While a /loop runs, the terminal's progress bar and Kumi's status show how many of its rounds are
  done.
- Kumi's pane stays when its window is narrow: below 100 columns, NOW, FOCUS, HISTORY and the other
  tabs sit in a drawer under the conversation that opens to each change Kumi makes, and Ctrl+\ opens
  and closes it (in a wide window, it hides the side pane).
- A note whose velocity alone changed no longer shows as moved, with a ghost, in HISTORY's picture.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.14 — 2026-10-28

Ships with bridge 1.0.101, as 1.24.13 did.

- Undo in the input box with Ctrl+- (or Ctrl+_ where Ctrl+- zooms the terminal): a run of typing, a
  paste or a cut at a time.
- Ctrl+K, Ctrl+U and Ctrl+W cut, and Ctrl+Y puts back what they cut (Alt+Y right after for the cut
  before).
- Ctrl+C on words you haven't sent keeps them: ↑ brings them back.
- Typing stays fast after pasting a long text.
- Words hidden in characters that don't show on screen, in web pages, video transcripts, sample and
  preset names, or track and device names, no longer reach the model; it reads "[hidden text removed]"
  instead.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.13 — 2026-10-28

Ships with bridge 1.0.101, as 1.24.12 did.

- In plain mode, a message that starts with a file's path (a file dragged into the terminal) goes to
  Kumi instead of being called an unknown command.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.12 — 2026-10-28

Ships with bridge 1.0.101, as 1.24.11 did.

- Pasted text loses characters that don't show on screen, such as those used to hide instructions in
  copied text.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.11 — 2026-10-28

Ships with bridge 1.0.101, as 1.24.10 did.

- Background jobs can create and edit supported plug-in preset files with Kumi's built-in tools, then
  hand them back for loading and checking in the DAW.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.10 — 2026-10-28

Ships with bridge 1.0.101, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.7 and Renoise tool 1.0.6, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- Create and edit supported VST3 presets inside Kumi, including Serum 2, Ozone 12 and its modules,
  Valhalla, Minimal Audio, Pulsar Modular and Superior Drummer 3.
- Mastering and reference requests check suitable installed VST3 processors before falling back to
  native devices.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.101

- Load VST3 presets created by Kumi from Live's User Library with history and undo.

### REAPER extension 0.1.7

- Load VST3 preset files onto an existing plug-in with history and undo.

### Renoise tool 1.0.6

- Load VST3 preset files onto effects and instruments with history and undo.

## 1.24.9 — 2026-10-28

Ships with bridge 1.0.100, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.100

- Undoing automation Kumi drew where a parameter had none takes the new lane away again, instead of
  failing and leaving the change to check in Live.

## 1.24.8 — 2026-10-28

Ships with bridge 1.0.99, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.99

- Devices from your User Library, the ones Kumi makes among them, now load into a rack's chain;
  before, Kumi could only put them on a track.

## 1.24.7 — 2026-10-28

Ships with bridge 1.0.98, as 1.24.6 did.

- Brings everything in 1.24.6, which never published: a quit that waited on a slow network stopped its
  build.
- Quitting Kumi soon after it starts, or on Windows while it waits for Live, ends at once instead of
  now and then with "Kumi shutdown left a live handle".

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.6 — 2026-10-28

Ships with bridge 1.0.98, as 1.24.5 did.

- Open your DAW before or after Kumi: `kumi` works with the one that's open, Live, REAPER or Renoise,
  and puts its bridge in the first time, with no `--daw` to learn.
- Kumi follows you to the DAW you open while it isn't connected, and with none open it says which of
  yours to open instead of Live's setup steps.
- A portable REAPER anywhere (another drive, a folder of your own) is found while it's open, and
  Kumi's extension goes into it.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.5 — 2026-10-27

Ships with bridge 1.0.98, as 1.24.4 did.

- On Windows, two Kumis setting up REAPER's or Renoise's bridge at the same moment no longer fail with
  "it inherits its folder's permissions".
- In REAPER and Renoise, a loose palette no longer ranks the sounds it brings in by their use in your
  Live Sets.
- When your library finishes learning, a loose palette brings in what it learned at once, and the map
  marks it.
- A palette sound that moved is found again in any DAW's session, wherever your library learned it.
- Kumi stays responsive while a big loose palette works out what it brings in.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.4 — 2026-10-27

Ships with bridge 1.0.98, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- In REAPER and Renoise, a variation that clips where its source doesn't is turned down to the
  source's peak instead of drawn again, and Kumi still changes or drops it when you ask.
- In REAPER, "change the rest" and "drop the rest" no longer skip Kumi's own variations as if you had
  edited them.
- Select text in Kumi's window by dragging, and copy it with Ctrl-C or right-click.
- Copied text keeps Japanese, Chinese and other Unicode characters when using the Windows clipboard
  fallback.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.3 — 2026-10-27

Ships with bridge 1.0.97, as 1.24.2 did.

- `kumi uninstall` finds Kumi's PATH line under a marker you edited, and leaves one it could break
  (after `&&`, `||`, `|` or `\`, or in a function whose body is in brackets), naming each one's own
  lines to take out by hand.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.2 — 2026-10-27

Ships with bridge 1.0.97, as 1.24.1 did.

- Brings everything in 1.24.1, which never published: an out-of-date install check stopped its build.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.1 — 2026-10-27

Ships with bridge 1.0.97, as 1.24.0 did.

- kumi update speaks only of the DAWs Kumi is in: a Renoise or REAPER producer no longer hears about
  Live, and with Kumi in no DAW yet it says how to set one up.
- After updating Live's bridge, kumi update no longer says its versions twice or tells you to open
  Live.
- kumi update says when Kumi's extension in REAPER or tool in Renoise is up to date, as it does for
  Live.
- A loose palette brings in sounds your library learned since it last changed.
- Adding or taking out a palette's sounds no longer looks through your whole library again for every
  sound in it.
- In REAPER and Renoise, a loose palette brings in sounds from the same library search offers there.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.24.0 — 2026-10-25

Ships with bridge 1.0.97, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.6 and Renoise tool 1.0.5, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- On the map, pick sounds (drag a box, Ctrl and a click, or x; a picks everything the filter keeps, g
  adds each one's nearest) and press Enter to put them in your palette.
- The map takes the shape of your sounds: groups part into landmasses with arms and bays, and the map
  fills the width of your screen. Your sounds and songs are laid out again once, in the background.
- Kumi knows your palette: ask for sounds and it uses the palette's, or with /palette loose, their
  nearest in your library too, the ones your own projects use first. It says when it uses one of those
  and offers to add it to the palette.
- Palettes keep the sounds you gather between sessions: /palette lists, makes, chooses, renames and
  forgets them, and PALETTE in the right pane plays them, takes one out, or asks Kumi to load them as
  a kit.
- On the map, points grow as you zoom in, typical sounds a little bigger, with a soft glow where they
  gather; in braille, zooming and moving glide.
- In the map in your browser, Add to palette puts the points you picked into your palette.
- On the map, the sounds a loose palette brings in are marked faintly.
- On the map, a point plays as soon as the mouse reaches it, with no pause first.
- Enter on the map no longer offers to ask Kumi about the point.
- A judged listen keeps its captures without writing them out again on Windows and Linux (a whole
  song's capture is 138 MB).
- The music scan starts fewer programs for each song it hears in a compressed format.
- Comparing with a reference again is quicker: Kumi doesn't hear an unchanged reference twice.
- The music scan takes less of the computer's CPU while it hears your songs.
- Catch-up and the snapshots Kumi keeps of your REAPER or Renoise project while you work read and
  write less: the snapshot is read once instead of three times, and each save no longer forces the
  disk to flush.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.97

- Kumi's memory catches up on a big Set faster: it reads a big export's pages about six times faster
  and compares two exports in about two thirds of the time.
- While Kumi shows what you're looking at in Live, it costs Live less time, most of all in a big Set
  or with a Drum Rack on the selected track.
- Kumi's export of a big Set for its memory takes less of the bridge's time when its clips hold many
  notes.
- Kumi's edits in a big Set (clips, devices, parameters, structure, auditions, captures) take less of
  the bridge's time to check before and after they change Live.

### REAPER extension 0.1.6

- Kumi's catch-up and watch_me read REAPER a little faster: fewer REAPER calls for markers and
  regions, and no allocation per number in the project's fingerprints.
- Kumi's changes on tracks and items with big states (plug-ins with large presets, long MIDI) ask
  REAPER for each track's or item's state once instead of up to six times.

### Renoise tool 1.0.5

- Changing a big plug-in instrument's program or plug-in, and undoing it, is quicker: Kumi sums up the
  plug-in's state once instead of up to six times.
- Renoise stays responsive while Kumi reads the song for a sample-map tidy or a layer invert: each
  page of reads is spread over Renoise's timer instead of freezing it for a third of a second.

## 1.23.3 — 2026-10-25

Ships with bridge 1.0.96, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.5 and Renoise tool 1.0.4, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- On the map, a point plays as the mouse rests on it: two seconds of it, with a fade. h turns that off
  and on.
- When one of Live's settings files can't be read, Kumi still finds a User Library you moved, instead
  of saying Live's bridge isn't installed or setting it up in the default folder.
- Kumi's music scan spends less time on each song's style.
- Scrolling the right pane's tabs moves the tab on screen, also just after a job is run again.
- The map answers faster on Kitty and Ghostty.
- On a Mac without ffmpeg, Kumi hears a long mix without converting the whole file once per stretch.
- A long song whose conversion takes over two minutes is heard on a later scan instead of being
  skipped for good.
- After the library learns, Kumi keeps the run's summary (what it found, when it finished, what
  failed) every time; it was sometimes lost.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.96

- Changing a knob on a device with many parameters takes far less of Live's time: the Remote Script
  checks the change against its device once, not once per parameter.
- Kumi's export of a big Set for its memory takes about a fifth less of the bridge's time.
- While Kumi exports, diffs or reads a big Set, Live's other answers (what you're looking at, the
  transport) no longer wait for it.

### REAPER extension 0.1.5

- Kumi no longer tells you an item changed when you nudged its pitch up and back down to where it was.

## 1.23.2 — 2026-10-25

Ships with bridge 1.0.95, as 1.23.1 did. Ships with REAPER extension 0.1.4 and Renoise tool 1.0.3,
which REAPER and Renoise load when they restart; `kumi update` puts them in.

- Downloads are 4 to 8 MB smaller again: Live's bridge travels once, as its own package, and is
  unpacked at install.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.4

- Kumi's looks at a REAPER project nobody touched cost REAPER nothing: what it read last time is
  answered again while the project stays as it was.

### Renoise tool 1.0.3

- Sequence reads, auditions, scratch copies and renders no longer ask Renoise about every track of
  every pattern each time they work out the song's timeline.

## 1.23.1 — 2026-10-25

Ships with bridge 1.0.95, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.3 and Renoise tool 1.0.2, which REAPER and Renoise load when they
restart; `kumi update` puts them in.

- Kumi uses less CPU while it works or a job runs: the screen redraws 20 times a second instead of 60.
- Kumi spends less time between the steps of a long conversation: the conversation's size is measured
  once per step instead of several times.
- Kumi handles what the DAW sends faster, large reads of a big Set most of all.
- Long answers stream without slowing the screen down: each frame renders only the line still being
  written, not the whole answer.
- Kumi's download is smaller: the library's learner and sound measurer are part of kumi itself instead
  of two more programs beside it.
- Kumi saves a long conversation faster at the end of each turn, without re-reading what it just
  wrote.
- Kumi asks REAPER and Renoise for the focus less often while nothing moves.
- Kumi's screen costs less to draw, most of all for Japanese and Chinese text.
- Kumi no longer re-reads an unchanged Set whole every five minutes to keep its snapshot; a changed
  Set is still kept within five minutes, any Set within thirty.
- Kumi downloads and updates are about a third smaller on macOS and Linux: the bundle also comes
  xz-compressed, and the installer and `kumi update` take it where the system's tar reads xz.
- Kumi's download and updates are about a tenth smaller: Live's bridge is in the bundle once, in its
  package.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.95

- Live library searches no longer re-read the whole library database on every search and page; the
  first search after Live updates it still does.
- Live's Remote Script writes each answer to Kumi once instead of twice, so big reads take less of
  Live's time.

### REAPER extension 0.1.3

- Kumi's watch and catch-up no longer read every plug-in parameter again when nothing changed in the
  project.
- Kumi's reads of REAPER's tracks and plug-ins make fewer calls and allocations; a track's group
  memberships are read once per change of the project, not on every look.
- Kumi's REAPER extension asks REAPER and the window system for less while it follows what the
  producer is looking at.
- Kumi's REAPER extension asks REAPER for less while idle: the project in front once a tick, the tabs
  and the audio device every so often.

### Renoise tool 1.0.2

- Doofer, Splitter, Notepad and preset changes, and the tool's watch for your undo of them, no longer
  re-hash a plug-in's whole state in Lua several times over, so Renoise stays responsive with heavy
  plug-ins inside containers.
- The tool does less work on every edit you make and every idle tick: notifiers look at Kumi's journal
  before asking Renoise anything, and the tick reuses what it built.
- Reading a pattern's lines, and the tracker grid Kumi looks at, asks Renoise for the pattern once per
  slice instead of once per line.
- Catch-up's reads of a song's patterns and the checks on a kept scratch track take about half the
  time in the tool.
- Pages of lines, the tracker grid Kumi looks at and catch-up's digest pages are encoded once, not
  twice or three times, so they reach Kumi sooner.

## 1.23.0 — 2026-10-24

Ships with bridge 1.0.94, as 1.22.0 did.

- Kumi can learn your taste from your own music folder, on your computer, and lean on it when you
  leave the style open. /music shows and manages it.
- Ask Kumi to make something like your own music: it measures your nearest songs and works toward
  them.
- Describe a style in plain words and Kumi finds the songs in your music that sound like it.
- tune and sound matching remember what worked on each device and start from it next time.
- /map draws your sounds and songs as a map: move around it, hear a point with Space, and find more
  like it.
- /map open shows the map in your browser, with names on hover and click to play.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.22.0 — 2026-10-24

Ships with bridge 1.0.94, as 1.21.2 did.

- /model shows what each model can do, from its provider and models.dev: the effort levels it really
  has (none and minimal too), and marks for chat only, deprecated and unverified models
- A model that can't use tools stays choosable: Kumi talks with it about your Set without changing
  anything, and learns it when a call says so
- OpenCode Zen and Go send each model the request format it takes (their MiniMax and Qwen Plus models
  go through Anthropic's, Grok Code through Chat Completions)
- Kumi fetches models.dev's catalog of models at most once a day; "modelCatalog": false in
  settings.json turns that off
- 21 more providers to sign in to with an API key: OpenRouter, Venice, Google Gemini, DeepSeek, xAI,
  Z.ai, Moonshot (Kimi), Alibaba Cloud (Qwen), MiniMax, Xiaomi MiMo, StepFun, Tencent TokenHub, Groq,
  Cerebras, Fireworks AI, Together AI, DeepInfra, Mistral, Ollama Cloud, NVIDIA and Hugging Face
- A model server in settings.json can take OpenAI's Responses or Anthropic's format: "format":
  "responses" or "anthropic"

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.21.2 — 2026-10-23

Ships with bridge 1.0.94, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.
Ships with REAPER extension 0.1.2, which REAPER loads when it restarts; `kumi update` puts it in.

- Nothing new to try: Kumi's code is reorganized so each DAW's parts live together. Live's bridge and
  REAPER's extension are rebuilt from it, and each loads when its DAW restarts.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.21.1 — 2026-10-22

Ships with bridge 1.0.93, as 1.21.0 did.

- Brings everything in 1.21.0, which never published: its build stopped on install checks that still
  expected the REAPER extension and Renoise tool 1.20.0 carried.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.21.0 — 2026-10-22

Ships with bridge 1.0.93, as 1.20.0 did. Ships with REAPER extension 0.1.1 and Renoise tool 1.0.1,
which REAPER and Renoise load when they restart; `kumi update` puts them in.

- In REAPER, game-audio delivery (regions from your items, named in your project's convention, a dry
  run first, rendered where REAPER renders), a routing doctor and builder (lints, sidechains, parallel
  buses and stems), and variations of SFX and MIDI items as numbered takes you keep, change or drop.
- In Renoise, sample maps (a folder of samples laid across the keys by their names, pitch and
  loudness, with layers and round robins), chops at real hits, jam clean-up after catch-up, and
  layering (each layer lined up with the main break by offset, polarity and level, then glued).
- In REAPER and Renoise, delivery to a spec (ACX, streaming, podcast, broadcast), stems by Kumi's own
  splitter (drums, bass and other), audio to MIDI (drums, melody and harmony), and scripts for a chore
  you repeat, kept to run by name and as a REAPER action or a Tools > Kumi entry.
- In Live, variations of a Session MIDI clip as numbered takes, each in an empty scene below it (a
  scene added when none is free).

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### REAPER extension 0.1.1

- Delivery renders, scripts kept as REAPER actions, and variations' takes of SFX and MIDI items.

### Renoise tool 1.0.1

- Sample maps, chops at real hits, jam clean-up, layering, and chores kept in Tools > Kumi.

## 1.20.0 — 2026-10-21

Ships with bridge 1.0.93, as 1.19.3 did. Brings REAPER extension 0.1.0 and Renoise tool 1.0.0: `kumi
--daw reaper bridge` and `kumi --daw renoise bridge` put them in.

- Kumi works in REAPER 7+ and Renoise 3.5+ on macOS, Windows and Linux: `kumi --daw reaper` or `kumi
  --daw renoise` puts Kumi's own extension or tool in place, opens the DAW and connects; `/daw`
  switches between Live, REAPER and Renoise.
- In REAPER and Renoise every change shows in HISTORY with Kumi's own undo, a plan is one step of the
  DAW's undo, and an undo leaves what you changed since unless you tell it to discard that.
- Listening, goals and judged rounds, groove, catch-up, recipes, instant phrases and FOCUS views work
  in REAPER and Renoise too, in each DAW's own words; Renoise also gets variations as numbered takes.
- Kumi's REAPER extension (reaper_kumi), its first release, for REAPER 7 and later.
- Kumi's Renoise tool (com.kumi.Bridge.xrnx), its first release, for Renoise 3.5 and later.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.19.3 — 2026-10-19

Ships with bridge 1.0.93, as 1.19.2 did.

- A `[p]` the model writes keeps its inlets and outlets in the order they're written, so cords into
  and out of it reach the chains the patch meant, even when its chains aren't wired together.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.19.2 — 2026-10-18

Ships with bridge 1.0.93, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.93

- Willington supports Live 12.4.15b7 on Apple Silicon, including native editing.

## 1.19.1 — 2026-10-18

Ships with bridge 1.0.92, as 1.19.0 did.

- In the plain terminal, /status's conversation line no longer prints after the goodbye.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.19.0 — 2026-10-17

Ships with bridge 1.0.92, as 1.18.0 did.

- Share a conversation, or keep it. `/export` copies it as Markdown, or saves it as Markdown, a web
  page, or a file another Kumi can carry on from (`kumi import`). `/share` saves the web page and
  shows where it is, ready to open or send. From the shell: `kumi export [id or name]
  [--md|--html|--json] [--full]`. Keys, tokens, your home folder and your account name are taken out.
  Live's details, your notes and the model's reasoning never leave. The web page needs nothing else:
  it opens anywhere, light or dark, on a phone too.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.18.0 — 2026-10-15

Ships with bridge 1.0.92, as 1.17.1 did.

- `kumi update` works in a non-ASCII folder too. On Windows, an update whose user folder has letters
  outside Windows' language setting (a Japanese name on an English Windows, say) stopped with
  "Unpacking it failed". If that happened to you, run the install command once more; updates after
  that work.
- Devices Kumi makes keep Live's time: a sequencer, arpeggiator or clock steps on Live's grid to the
  sample through loops, jumps, tempo changes and a stop then play, a Rate or Swing that's automated or
  mapped moves cleanly, and every note ends, even when Live stops.
- Devices Kumi makes look like Live's own, in your theme: controls in named sections, labelled
  buttons, step grids that light the playing step.
- An LFO or other modulator Kumi makes gets a Map page of 8 slots, each with Map, Min and Max,
  modulating like Live's own.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.17.1 — 2026-10-13

Ships with bridge 1.0.92, as 1.17.0 did.

- `kumi doctor` now starts with your installation. It shows Kumi's version and folder, what `kumi
  update --rollback` goes back to, whether another `kumi` comes first on your PATH, and whether a
  newer Kumi is out. It also checks free space, the Lives installed and their User Library, the
  bridge's ports and Live's Developer Mode, and each problem names one next step. `kumi doctor --json`
  gives the same, without keys, to share. `kumi update` checks for room first. When it can't finish,
  it says why (the connection, a Wi-Fi sign-in page answering instead of GitHub, a full disk, a Kumi
  folder installed with sudo) and that nothing was changed. It ends with "1.17.0 → 1.17.1" and a few
  lines on what's new. `kumi update --version 1.17.0` installs a given release, older ones too, and
  `--rollback` returns. `kumi uninstall` also removes the programs, models and videos Kumi fetched,
  says how much space that frees, and takes its PATH line out cleanly; `--dry-run` says what would go.
  Your conversations, notes, recipes, sign-ins, library and references stay. It removes nothing when
  Kumi's folder is your home folder or a disk's root, and the installers won't install there; from a
  folder you also use, it takes only Kumi's own files.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.17.0 — 2026-10-13

Ships with bridge 1.0.92, as 1.16.6 did.

- The install command now fetches the installer from the latest release, so the installer always
  matches the Kumi it installs, and Kumi's own repair hints give the same command. A change to the
  installer reaches you only after that release has installed and updated on macOS, Linux and Windows.
  The old command still works.
- Every conversation now has an id, shown in `/status` and as Kumi closes. `kumi -r <id or name>` goes
  back to it from the shell, and `kumi -c` to the one you had last, in any Set. `/resume` lists this
  Set's conversations and, under Tab, every Set's. You can rename, pin, delete or fork them
  (`/rename`, `/fork`, `/new <name>`). Going back to another Set's conversation asks first: open that
  Set in Live, or carry it on here as a copy. A second Kumi window carries on in its own copy instead
  of overwriting the first. Conversations are kept 90 days after you last used them (pinned ones
  always), beyond each Set's 20 newest.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.6 — 2026-10-13

Ships with bridge 1.0.92, as 1.16.5 did.

- Behind a school or office proxy that inspects secure connections, set in your computer's settings
  without its certificate installed, Kumi now tries directly, as it did before 1.16.5. It says to
  install the proxy's certificate only when that fails too. While Kumi waits on a proxy that isn't
  running, NOW says "proxy not answering" instead of "proxy refused", and the check before signing in
  no longer suggests a password for it.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.5 — 2026-10-13

Ships with bridge 1.0.92, as 1.16.4 did.

- Kumi works behind school and office networks. It trusts the certificates your computer trusts, so a
  network that inspects secure connections works once its certificate is installed, as your browser
  needs. Without HTTPS_PROXY, Kumi follows the proxy set in macOS's or Windows' settings, with its
  exceptions, and connects directly when that proxy wants a sign-in Kumi can't give. HTTPS_PROXY,
  ALL_PROXY (now including socks5://) and NO_PROXY work as before. Models on your computer (Ollama, LM
  Studio) and model servers you name never go through the system's proxy. When a certificate or a
  proxy is in the way, Kumi says so and how to fix it, instead of "offline". SSL_CERT_FILE adds
  certificates for Kumi to trust.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.4 — 2026-10-13

Ships with bridge 1.0.92, as 1.16.3 did.

- On Windows, Kumi installs in a user folder whose name falls outside Windows' language setting, such
  as a Japanese name on an English Windows. Before, the installer stopped with "couldn't unpack Kumi."
  If that happened to you, run the install command again. Each release now also carries its
  installers, checked on macOS, Linux and Windows before it goes out.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.3 — 2026-10-13

Ships with bridge 1.0.92, as 1.16.2 did.

- Setup finds what's missing and says how to fix it. It tells you when Live 12 isn't installed, when
  you only have Live 11, or when Live 12 has never been opened (Kumi opens it once for you). On a Mac,
  it warns that macOS may ask whether your terminal can control Live. If you said no, Kumi tells you
  where to turn it on and waits while you quit Live. After restarting Live, Kumi opens your Set again.
  Before you sign in, Kumi checks it can reach the internet and says why when it can't, proxy settings
  included. Signing in with ChatGPT works without a browser (press d for a code, automatic over SSH; b
  goes back to the browser). The sign-in link shows in full, and c copies it. Ollama or LM Studio
  running shows up as a choice. Everywhere Kumi says how to connect Live, it now says the same thing:
  run kumi (or, with Live closed, kumi bridge). `kumi -h` and `kumi help` show the help.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.2 — 2026-10-13

Ships with bridge 1.0.92, as 1.16.1 did.

- The installer explains what went wrong and never loses a working Kumi. A version that doesn't exist
  says so, with the releases page, instead of "check your internet connection". No connection names
  DNS, TLS, a proxy or a timeout, and a Wi-Fi sign-in page in GitHub's place is named. Running the
  installer again keeps the Kumi that `kumi update --rollback` goes back to, and Ctrl-C stops it with
  nothing changed. It shows the download's progress and what changed ("1.15.0 → 1.16.1"). If Kumi's
  app folder goes missing, `kumi` starts the Kumi before it, or says how to repair it. When the
  installer starts Kumi in a window that doesn't have `kumi` yet, Kumi says on closing how to start it
  next time. On Windows, a failed install sets the exit code, and Linux checks for glibc 2.35 (Ubuntu
  22.04, Debian 12 or newer).

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.1 — 2026-10-12

Ships with bridge 1.0.92, as 1.16.0 did.

- When a provider stops offering your saved model (ChatGPT retires GPT-5.5 from plan sign-ins on 14
  October), Kumi says so as it starts and opens /model so you can choose another; plain mode says it
  in one line. A message sent to a model the provider doesn't offer now says "ChatGPT doesn't offer
  gpt-5.5 to your sign-in; choose another model." and offers the choice, instead of "turned the
  request down (HTTP 400)".

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.16.0 — 2026-10-12

Ships with bridge 1.0.92, as 1.15.0 did.

- Every change Kumi makes now has a picture. Open a HISTORY row (Enter, → or Space, or click its
  words) to see an EQ's curve, a compressor's, the notes, an automation lane, or each value before and
  after, with what you asked for when Live set something else. Kitty and Ghostty show them as images;
  other terminals draw them in characters. Enter on a HISTORY row now opens it instead of undoing it:
  click undo, or press `u` while it's open, to undo.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.15.0 — 2026-10-12

Ships with bridge 1.0.92, as 1.14.0 did.

- Kumi works in the background now. Research, tutorial videos, the manual, your library and device
  files run as jobs beside the conversation, so you can keep working while they do. The header counts
  what's running, and the JOBS tab (or /jobs) shows each job's progress, time and tokens; Enter opens
  one and x stops it. When a job ends, a card says what it found, and Kumi uses it with your next
  message, or carries on by itself when your request needed it. Ctrl-B moves a slow step that doesn't
  use Live into the background (press it twice in tmux). maxJobs and workerModel in settings.json set
  how many run at once and which model they use.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.14.0 — 2026-10-12

Ships with bridge 1.0.92, as 1.13.0 did.

- Kumi answers sooner and uses less of your plan. Each request now carries only the tools Kumi uses
  most, under half the size it was, and Kumi finds the others when it needs them. Short commands such
  as "tempo 124", "mute drums", "solo bass", "arm vocals", "loop 9-16" and "metronome on" change Live
  at once, without waiting on the model, and each is in HISTORY with its undo. A conversation keeps
  its cached start when you stop an answer or switch models, and with Anthropic that cache lasts
  through long renders.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.13.0 — 2026-10-12

Ships with bridge 1.0.92, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Walk away while Kumi works. When Kumi finishes an answer, needs your pick or a sign-in, waits for a
  plan's limit or stops on an error while its window is behind another, it tells you with a desktop
  notification and a line in Live's status bar (never over a take you're recording), and terminals
  that show program status show what Kumi is doing.
- Kumi survives usage limits. When ChatGPT's plan limit is reached, Kumi waits for it to reset and
  carries on with the same answer (NOW says when), or hands the answer to your fallback model straight
  away: choose one with ctrl+f in /model. The header shows how much of the plan is used once it's past
  80%.
- Kumi keeps the computer awake while it works, keeps trying when the connection drops, and when
  nobody's there to answer its question it takes the option it recommended after a minute (any key
  stops it).

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.92

- Kumi's line in Live's status bar is Live's own status-bar line; it never opens a dialog.

## 1.12.1 — 2026-10-12

Ships with bridge 1.0.91, as 1.12.0 did.

- Effects Kumi makes load after an instrument, so you hear them. Before, Kumi couldn't put a Max for
  Live effect it made on a track with an instrument. Kumi now keeps each device it makes in your User
  Library's Kumi folder, under Audio Effects, MIDI Effects or Instruments. A device made earlier stays
  where it is; to put one after an instrument, have Kumi make it again.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.12.0 — 2026-10-11

Ships with bridge 1.0.91, as 1.11.4 did.

- Kumi patches Max for Live devices with Max's own objects, checked against your installed Max, writes
  code only where a device needs it, and always makes the device, saying beside it what needs fixing.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.11.4 — 2026-10-08

Ships with bridge 1.0.91, as 1.11.3 did.

- Kumi's listens play out loud: Main is never turned down and the tracks Kumi works on are never
  muted, so you hear what Kumi hears and can steer it. With Max for Live, candidates Kumi compares
  side by side are heard by Kumi alone while you hear the first, and each listen says which bars it
  plays and why.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.11.3 — 2026-10-08

Ships with bridge 1.0.91, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.91

- Willington supports Live 12.4.15b6 on Apple Silicon, including native editing.

## 1.11.2 — 2026-10-08

Ships with bridge 1.0.90, as 1.11.1 did.

- Separating stems works: Kumi picks the stems you ask for in Live's Separate Stems dialog (all four
  by default), merging and quality included, presses Separate and waits until Live has made the
  tracks; Kumi also reads and sets the check boxes of Live's other dialogs.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.11.1 — 2026-10-08

Ships with bridge 1.0.90, as 1.11.0 did.

- With Max for Live, the judge reads masking against the mix as it comes into Main's chain, so a
  limiter or EQ on Main no longer keeps the vocal-cutting-through work off the checklist.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.11.0 — 2026-10-08

Ships with bridge 1.0.90, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Quiet listens no longer come back empty at 128 BPM and other round tempos, and Kumi can listen to a
  whole song in one go (#252).
- Kumi judges its own mix and master changes: before and after at the same loudness, kept only if
  nothing else got worse, each round shown with its numbers.
- With a Gemini or OpenAI API key, a listening model also hears 10 s of each change, before and after;
  a run's first round says which model, and `/slots listening off` stops it.
- `/loop` works in judged rounds until a goal is met. The sound-match search `/goal` ran is now
  `/loop` with a sound to match, and `/loop` alone picks a paused one up.
- `/goal` is now a goal mode: it keeps at one goal across turns, checked after each, with a budget,
  pause and resume, kept across restarts.
- `tune` picks a change's numbers itself (an EQ calculated from what was measured, a knob homed in on,
  a few of a track's knobs searched side by side), so a mix or master reaches its targets in fewer
  listens.
- A reference can be a file, a folder, a YouTube or Spotify link, or an artist, album or genre in
  words: Kumi measures example tracks once and keeps the profile.
- `groove` shapes a part's feel toward a reference's on the notes (timing, swing, accents, and fills
  over 8 bars or more) from a MIDI clip or a record's drums; from a pitched part in an audio file, its
  timing and swing.
- `form` lays out a song bar by bar (its energy, sections, turns and what plays where) and compares it
  with a reference song.
- `sound` measures sounds side by side: each one, a kit as one, how parts duck and interlock, and a
  bass line's notes against a key.
- Kumi reads effects off what it hears (reverb decay, echoes, swings, sweeps, pumping, the tail's
  share) and works a sound or an effect toward a reference's.
- `tune` can probe a knob on a track across its range in one pass, and homing a knob starts from what
  it was heard to do there before.
- A reference's style is heard by a learned model (LAION-CLAP), and a sound goal's effects by another
  (AFx-Rep): they're fetched the first time they're needed, and a change that drifts from them is
  taken back.
- `tune` turns knobs by role (a limiter's gain, a ceiling, an EQ band…) on Live's own devices and on
  mapped plug-ins, checked against the names Live lists, and falls back to another device on the track
  when one can't.
- `/slots` shows which model does each listening job, swaps the listening or embeddings model in plain
  words after a quick test, and takes it back.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.10.1 — 2026-10-07

Ships with bridge 1.0.89, as 1.10.0 did.

- A plan no longer stops at the first step Live refuses. Everything that doesn't depend on that step
  is still done, and Kumi resends only the refused steps instead of rewriting the whole plan.
- Deleting several tracks in one request works (it used to delete one and give up), and a plan can add
  a track and keep working on the tracks after it without being refused.
- The first sample searches of a session no longer wait seconds on each other.
- Writing many clips from notation no longer starts over for one mistake: Kumi reports every mistake
  at once, writes the clips that are fine, and quietly fixes small slips (a note past the clip's end,
  a pitch without its octave) and tells you.
- A request that starts a new Set or opens one carries on in it, and a request to save or open a Set
  finishes without waiting on the model again.
- With Willington on, loading an LFO, Shaper, Envelope Follower or Expression Control and mapping it
  to a parameter is one plan, and Kumi's undo takes the mapping back.
- A change that makes dozens of tracks at once gets the time it needs instead of being called
  unconfirmed after 30 seconds, and `/undo` takes back the latest change even when Live didn't confirm
  it.
- When Live is busy (loading a big Set, say) rather than gone, Kumi waits for it, and your request
  carries on when Live answers.
- Fewer refusals cost a model reply: a just-made track or device that Live is still setting up is
  asked again a moment later, an audio clip's loop points go through the right tool, and a sidechain
  with a channel is set instead of refused.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.10.0 — 2026-10-07

Ships with bridge 1.0.89, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- With Willington's native editing (Live 12.4.15b5 on Apple Silicon, after its self-test and
  `/willington`), Kumi can group tracks, edit Arrangement automation, set scene and global Follow
  Actions, and shape a note's pitch, slide and pressure (MPE); everything but grouping can be taken
  back from HISTORY.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.89

- Add optional, evidence-gated native editing transactions for groups, Arrangement automation,
  scene/global Follow Actions and per-note expression, with guarded restoration and a revised protocol
  registry.

## 1.9.7 — 2026-10-07

Ships with bridge 1.0.88, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Several crashes are gone: reading some web pages, the first look after saving a new Set in which
  Kumi kept a clip, a chord written with "İ", and /model with an OLLAMA_HOST that isn't http. A
  problem Kumi recovers from no longer leaves the terminal unresponsive.
- A big sound library starts and prunes in a moment instead of minutes, and a long MP3 or mix in it is
  measured without first writing all of it to disk. Places at the root of a drive or share (Z:\,
  \\NAS\Samples) give their sounds to find_sounds, and a folder that can't be read for a moment no
  longer makes Kumi forget its sounds.
- Watching videos: Shorts and side close-ups show frames again, a local video's length is known with
  Kumi's own ffmpeg, captions turned away once are asked for again, and offline a video without
  captions still shows its frames.
- On Windows, Live's menus, dialogs and tracks work with names in any language, and Freeze, Flatten
  and Ungroup act on the right track when two names differ only in case.
- Kumi refuses files on a network share before opening them, so a path in a web page can't make
  Windows send your credentials to another computer. Sounds in your own Live Places on a share still
  import: Kumi copies them first.
- A MIDI effect Kumi makes can't run code that reaches Max's files, network or Live objects.
- /goal stop while a goal is starting stops that goal, a paused goal stays with its Set, and a first
  start that was cut off finishes once Live is there.
- When a model provider is overloaded partway into an answer, Kumi tries again instead of stopping,
  and an answer that breaks off no longer leaves its plan waiting or applies a step twice.
- A click on a picker or the command menu no longer reaches what's under it (such as a change's undo),
  Enter twice on an answer choice sends it once, and long transcripts and HISTORY draw with far less
  work.
- On Windows, your credentials file is kept readable only by you wherever KUMI_HOME puts it.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.88

- Changes are confirmed on real Live, so their undo works: batches (mixer, parameters, new tracks), a
  shorter list of sends, note edits and transforms with fractional values (and transforms over 512
  notes finish), replacing a Simpler's sample, deleting a device, locators, scene captures, rack view,
  Draw Mode, collapsing a device, clearing envelopes and re-enabling automation.
- A failed repair no longer deletes the Remote Script, repair keeps your Willington switch, and a
  failed install, upgrade or repair takes back everything it did.
- A line another program sends to the bridge's port can no longer stop Live's Remote Script or Live's
  extension host.
- Arrangement clips can be renamed, Hybrid Reverb's attack, decay, size and IR choice work, nudging
  lets go of Live's Nudge button, scrubbing a clip works in Live 12.4, and launching a scene plays
  that scene.
- A sample Kumi imported is no longer deleted when its change is released, so it's still there when
  the Set opens again. On a Mac the bridge no longer starts a second Extension Host, and library
  search pages stay quick.

## 1.9.6 — 2026-10-06

Ships with bridge 1.0.87, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- On Windows, Live's own commands work: its menus (group, freeze, bounce, save…), its dialogs and
  keys. Kumi can also save a Set as a new file and open one there; on a Mac it asks you to do those
  two in Live. It can start a new Set on both.
- The first start after an update shows what's new, and /changelog shows more.
- When Live opens another Set, Kumi says so instead of "Live closed", and a request that asked for it
  carries on in the new Set. When Live closes mid-request, Kumi says it may have crashed.
- A note Kumi keeps partway through a task no longer ends its answer early.
- Following a long tutorial no longer goes round the same frames: one answer sees a moment at most
  three times, and at most 240 pictures of one video.
- NOW shows one small turning glyph instead of a wave of dots.
- When a Max for Live device from your User Library loads, Kumi reads its face and knows what a panel
  hides there, so it doesn't describe a design you won't see.
- kumi report shows how long each answer's look at the Set takes.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.87

- Adding tracks works when Live's default track templates or late routing change a new track right
  after it's made, so listening works there too, and a failed add never removes a track you changed
  since.
- A knob value such as Drift's "Pulsating Pad" filter, or a loaded Bohlen-Pierce tuning, no longer
  cuts Kumi off from a track, and Python answers keyed by emoji or fullwidth names come through.
- An audio track's input can't be set to Main, which crashes Live 12.4.
- Browser search no longer fails when Live lists one item twice, and with no category it looks in your
  own places first.
- Tuning edits use Live's own types (a loaded tuning's name, range and reference pitch). Live loads a
  tuning only from its Browser, so Kumi asks you to double-click it there.
- A big rack builds faster: each step reads the track in about two-thirds of the time, so chain 40 of
  a 40-Operator stack takes 4.7 s instead of 6.3 s.

## 1.9.5 — 2026-10-06

Ships with bridge 1.0.86, as 1.9.4 did.

- With Willington's bindings on, Kumi maps Live's LFO, Shaper, Envelope Follower and Expression
  Control modulators to parameters as part of what it builds, a tutorial's rack included, instead of
  working round them with automation.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.9.4 — 2026-10-06

Ships with bridge 1.0.86, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.86

- Kumi's bridge carries Willington (6cedf72): Session clip Follow Actions, rack macro mapping and
  names, and chain zones, for Live 12.4.15b4/b5 on Apple Silicon Macs and 12.4.15b5 on Windows x64.
  They're off until `/willington`.

## 1.9.3 — 2026-10-06

Ships with bridge 1.0.85, as 1.9.2 did.

- Kumi's undo now brings back clips a change deleted or cut (a deleted clip, a cleared stretch of the
  Arrangement, clips a new or moved clip landed on), with notes, settings, groove and a Session clip's
  automation, and says what Live won't let it bring back.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.9.2 — 2026-10-06

Ships with bridge 1.0.85, as 1.9.1 did.

- Going back to an earlier Kumi puts back its bridge too when Live is closed; in a terminal, Kumi
  offers to wait while you close it. Otherwise the newer bridge stays, and works with the earlier
  Kumi. `kumi bridge` no longer fails after going back.
- Kumi now keeps what the producer does in answer to it — their words about the music, a pick, a
  technique offer's answer, an undo — in its database, to learn their taste from later; nothing reads
  it yet.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.9.1 — 2026-10-06

Ships with bridge 1.0.85, as 1.9.0 did.

- On Windows and Linux, Kumi fetches ffmpeg in the 20 minutes after BtbN's daily build too. When it
  can't fetch ffmpeg, watching a video still gives the transcript, and says why there are no frames.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.9.0 — 2026-10-06

Ships with bridge 1.0.85, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.85

- Kumi can edit notes in Arrangement clips, copy an Arrangement clip or move one to another track,
  save track ids in one all-or-none call, and set Drift's first voice count and Meld's off and two
  voices.

## 1.8.11 — 2026-10-06

Ships with bridge 1.0.84, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.84

- Copying a Session clip into the Arrangement over another clip is refused, naming it, instead of
  losing part of that clip.

## 1.8.10 — 2026-10-06

Ships with bridge 1.0.83, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.83

- Adding a warp marker works on Live 12.4, where it failed before, and a delete that fails puts its
  marker back exactly.

## 1.8.9 — 2026-10-06

Ships with bridge 1.0.82, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.82

- Kumi can add a take lane to a track and put a new clip in it: MIDI where the lane is clear, or an
  audio file after its last clip. Live's own undo takes either back.

## 1.8.8 — 2026-10-06

Ships with bridge 1.0.81, as 1.8.7 did.

- Converting audio to MIDI works on any audio clip, Session or Arrangement, without Live's menus, and
  names the new track.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.8.7 — 2026-10-06

Ships with bridge 1.0.81, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Kumi sees the Set's scale ("D Dorian"; a fresh Set's "C Major (Live's default)") and writes chords
  in it: with Scale Mode on, `{IV}` in a D Dorian Set is G major. Live's default never sets the key.
- Kumi places audio files in the Arrangement. A new clip, audio or MIDI, laid over others replaces
  what's under it, as a drop in Live does, and Kumi says what it replaced; Live's own undo brings it
  back.
- Kumi no longer offers clip fades, which Live 12.4 has no way to set.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.81

- The Set's scale reaches Kumi: its root, name and Scale Mode.
- A new MIDI clip created inside another no longer loses that clip's far end and its notes.
- Reading automation on an Arrangement clip finds its rides; before, it said there were none.

## 1.8.6 — 2026-10-06

Ships with bridge 1.0.80, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Kumi writes and reads notes in a compact notation (bars and beats, drum lanes, chords): a 16-bar
  beat takes 132 tokens instead of 5,600, so parts come faster.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.80

- MIDI clip rows include the clip's start and end markers, so Kumi reads an Arrangement clip as it
  plays.

## 1.8.5 — 2026-10-06

Ships with bridge 1.0.79, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- On a big Set, each turn's look at Live is about three times faster and reads a seventh of the data:
  Kumi keeps the Set's devices while Live tells of no change.
- Kumi keeps a model of the open Set in memory, the base for finding tracks by name and for history
  (nothing changes on screen yet).

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.79

- Groundwork for following tracks: each track of a Set gets an id of Kumi's, saved with the Set; no
  feature uses them yet.

## 1.8.4 — 2026-10-06

Ships with bridge 1.0.78, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Your notes, techniques and lessons now live in a database, `~/.kumi/kumi.db`, brought in from the
  files earlier versions kept. Nothing is deleted to make room any more: past the limit, the oldest is
  set aside (pinned notes stay). What you forget stays forgotten.
- Rolling back keeps what you taught Kumi since the update, and what the older Kumi changes comes back
  at your next update.
- With an older Kumi still open after an update, what it keeps reaches the new one a turn later. On
  macOS and Linux, the update says to restart Kumi windows opened before it.
- A saved Set keeps what Kumi knows about it (notes, conversations, what changed while it was closed)
  when it's moved or saved as a version, once it has been saved with this Kumi; a copy in another
  Project folder starts fresh.
- On Windows, an install, repair or update that can't replace Kumi's folder leaves the Kumi you had
  working, and says what to close: a Kumi window, or an antivirus scan.
- Right after first-run setup restarts Live, Kumi waits for it instead of briefly saying it couldn't
  reach Live. While Live is starting, Kumi says it's waiting, and says how to make Live answer only
  when Live isn't open or hasn't answered in 15 seconds.
- For a Willington installed beside the bridge, `/willington` turns its bindings on and off with Live
  running (Follow Actions only with a passing self-test for the library there). An update keeps
  `willington.json` owner-only on Windows, and turning Willington on or off no longer stops
  `kumi update`.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.78

- An Arrangement clip Kumi writes is confirmed once Live shows it with its notes (about 0.1 s), instead
  of sometimes being reported as missing. When Live changes a batch of notes, for example shortening
  overlapping notes of one pitch, Kumi is told which notes and why.
- Moving an Arrangement clip onto other clips replaces what's there, as dropping it in Live does, and
  Kumi says what it replaced; an audio clip needs Kumi's Live extension for this. Audio clips read as
  audio clips everywhere in Kumi; before, Live's own report made them look like MIDI clips.
- Drift's voices are set by their number. Drift, Meld and Wavetable settings out of range are refused
  with the choices that work, instead of failing or being clamped in Live. Drift's 4 voices and Meld's
  off and two voices say to use `run_python` for now.

## 1.8.3 — 2026-10-05

Ships with bridge 1.0.77, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- When an update's new bridge has to wait for Live to close, the update no longer looks like it
  failed: `kumi bridge` says "The bridge wasn't updated yet: quit Live, then run: kumi bridge" (with
  Live open: "save your work, quit Live") and exits 0. A `kumi bridge` you run yourself still exits 1
  when it changes nothing.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.77

- Moving an Arrangement clip by less than its own length no longer crashes Live, and neither does
  undoing it. A move onto another clip is refused before anything is copied, and Kumi names the clip
  in the way. If a copy fails partway, the clip goes back where it was.
- Chord progressions take `chords` (chord symbols or roman numerals), as their description says.

## 1.8.2 — 2026-10-05

Ships with bridge 1.0.76, which Live loads when it restarts. After updating, Kumi offers to quit Live
(it asks to save first) and opens it again with the new bridge; or run `kumi bridge` with Live closed.

- Watching a YouTube video asks YouTube for its streams in pieces, as YouTube wants, so frames and
  sound come in seconds instead of slowing to a trickle or failing. This needs ffmpeg 8.1 or later;
  with an older one, Kumi says so before the wait. Frames that fail are reported once, with their
  times, and when a batch of three all fail, Kumi doesn't try the rest.
- A video without usable captions is transcribed sooner: with the change above its speech arrives in
  about a second, and transcribing takes about two-thirds of the time. On a recent Mac, a 16-minute
  tutorial goes from about 9 minutes to about 30 seconds before the model sees it. If the speech can't
  be taken or transcribed, the frames still come, and a closer look in the same request doesn't wait
  for the same failure again.
- Following a tutorial takes fewer looks at it: one look can show each moment whole and close up in
  several places, up to 16 pictures.
- Techniques: after an answer that built something worth reusing, Kumi asks whether to keep it.
  1 keeps it; 2, Enter, Esc or carrying on doesn't (saying "keep the technique" in your next message
  still does). Nothing is kept without your yes, never for work toward a `/goal`, and Kumi asks at
  most once every three answers. A tutorial, reference or steps you give come first: Kumi uses a
  technique only when you leave the approach open.
- When Kumi's listening device (Ears) can't be set up, auditions record instead for the next ten
  minutes, rather than each waiting up to about 9 seconds for the same failure.
- `kumi report` shows each turn's slowest tools, and the reasoning effort and service tier the model
  was asked for.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

### Bridge 1.0.76

- Live's own timer serves Kumi between Live's display ticks, so a look at the Set takes about 20 ms
  rather than about 100, and a plan's changes don't each wait for a tick. Kumi's reads keep to the
  same share of Live's main thread as before; a change takes what Live takes to make it.
- A search of Live's Browser keeps what it walked for ten minutes rather than one: a walk holds Live
  for 0.6–0.75 s with Live's own library, longer with packs and plug-ins. When nothing kept has the
  whole query in its name, the search walks again, at most once a minute, for what's new since.

## 1.8.1 — 2026-10-05

Ships with bridge 1.0.74.

- Setup takes one command. The one-line installer starts Kumi when it finishes (`KUMI_NO_LAUNCH=1`
  skips it). On first run Kumi shows the steps still missing, in its own window:
  - signing in;
  - putting its bridge in Live. An open Live is asked to quit; it asks to save first, then opens again
    by itself.
  - choosing AbletonMcpBridge as a Control Surface.

  Esc chats without Live for now.
- In a chat without Live, Kumi connects by itself once Live answers, so `/reconnect` is no longer
  needed.
- Searches and reads that don't touch Live run at the same time, up to four at once: the web, sounds,
  presets, your Sets, the Live manual and earlier conversations.
- When an answer breaks off partway (a dropped connection, say), Kumi carries on once from where it
  stopped, and the status line says so.
- A conversation keeps its provider's prompt cache across restarts: a resumed conversation's first
  answer reads most of its prompt from the cache.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.8.0 — 2026-10-05

Ships with bridge 1.0.74.

- Stopping Kumi partway through a batch of changes keeps the ones that finished in the
  conversation, so the next request doesn't redo them. The change that was cut off is marked to
  check in Live.
- In long tasks such as matching a sound or a goal, when the earliest exchanges are dropped to make
  room, what you said in them stays at the start of the conversation. An early "don't touch the
  drums" keeps holding.
- When Kumi asks you to pick (which track, which version), its options appear above the input box.
  Press a number and Enter, or type your own answer.
- When the provider is busy or a connection drops, NOW says why and counts down to the next try
  ("retrying in 5s · ChatGPT is busy (HTTP 429)"). Esc still stops.
- `/fast` turns on the model's faster tier when its provider offers one: ChatGPT's "Fast" answers
  sooner and uses more of your plan. It shows as "· fast" beside the model.
- `/recipe <name> blank=value …` runs a saved recipe straight away, without a model call. Values with
  spaces go in quotes. In `/recipes`, "Run it on…" starts that line with what's pinned filled in.
- Show Kumi pictures and files: drag them into the window, or press ctrl+v for a picture on the
  clipboard. PNG, JPEG, GIF and WebP pictures up to 3.75 MB each (20 MB a message) go to the model
  beside your words, and every file also goes by its path. Saved conversations name each picture
  instead of keeping it.
- Notes can be pinned: a full memory drops its oldest unpinned note. In `/memory`, a note's words
  can be changed, and the note pinned, unpinned or forgotten (`/note`, `/pin` and `/unpin` in plain
  mode).
- Kumi can search earlier conversations in every Set by their words, with what they changed and the
  kept techniques and recipes.
- Every tool result is capped at 64 KB, keeping its opening and saying how to see more, so one huge
  read no longer overflows a request.
- Kumi notes where each answer's time went (model, tools, Live requests, bytes sent) in
  `~/.kumi/timings.jsonl`, and `kumi report` includes a summary.
- The source tree is Rust only: the TypeScript app, runtime and bridge are gone (they stay at the
  v1.7.6 tag). `npm run kumi` still builds and runs the checkout with Cargo, as in 1.7.6.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.7.6 — 2026-10-04

Ships with bridge 1.0.74.

- Kumi and its bridge run as native Rust executables. Fresh installs need no Node runtime.
- Kumi opens in about half the time, small changes in Live are 2–3× faster, and library learning is
  1.7× faster on about a sixth of the memory.
- Current 1.7.4 and 1.7.5 installer users keep using `kumi update`. The one-time update downloads
  only their platform's build. Settings, sign-ins, conversations, library data and the configured
  Kumi home stay in place.
- The existing JavaScript bridge switches to the native bridge the first time Kumi starts with Live
  closed, including when both are version 1.0.74. Until then Kumi works through the Remote Script
  already in Live; coming from 1.7.5, whose Remote Script is the same, nothing is shown. The
  bridge's secret, ports and configuration paths stay.
- On Windows, the first native start replaces the Node launcher.
- `kumi update --rollback` restores the previous app and its bridge generation. Close Live before
  rolling back to the JavaScript app. Another rollback returns to the retained native app.
- YouTube downloads reuse the managed Node runtime retained from an older installation for
  yt-dlp’s JavaScript challenges, even when Node is absent from PATH.
- Existing npm commands build the current checkout when Cargo is installed; otherwise they hand
  off to a published native release using the same Kumi home.

Tested with Live 12.4 on macOS. On Windows, installing and updating are tested; using Kumi with Live
there is still new.

## 1.7.5 — 2026-10-04

Ships with bridge 1.0.74.

- Python that removes notes the pre-Live 11 way (`remove_notes`, `replace_selected_notes`) no longer
  stops Live with "A custom MIDI Remote Script uses an older process to modify MIDI notes". The bridge
  (1.0.74) refuses those calls before a script runs and names Live 11's calls instead. Kumi's model is
  also told to use Live 11's calls, which keep each note's MPE, probability and velocity data.

## 1.7.4 — 2026-10-03

Ships with bridge 1.0.73.

Kumi gets to the answer in fewer model replies, which are most of a request's time (each takes
several seconds). Across the change eval's 22 requests with gpt-6.1-sol, model calls went from 84 to
70; building a sound from a tutorial went from 10 calls to 5–7, and "make the bass a bit quieter"
from 2 to 1.

- Building a chain: devices are loaded and their parameters set by name in one plan, with values as
  Live shows them, without reading the parameters first. A parameter name a device doesn't have, or a
  value it can't take, no longer stops the plan: the rest runs, and the result lists what was missed
  with every parameter each device has, so one more plan fixes them all.
- Each turn's look at the Set has every track's level and pan (on a Set of up to 64 tracks), so
  "make the bass a bit quieter" is one reply instead of two.
- After a device is moved or deleted, the result lists its track's devices as they are now, instead
  of asking the model to read them again.
- Asking Kumi to undo something ends with Kumi's own reply ("Undone: …"), without a model reply after it.
- `make_device` says where it wrote the device's file, so working on the device later starts there
  instead of searching for it.
- The change eval (`npm run eval:changes`) counts each case's model calls and its tools' time, takes
  `EVAL_EFFORT`, and has every parameter of Live's Operator, Saturator and EQ Eight; its bridge tools
  are up to date with the bridge's.

## 1.7.3 — 2026-10-03

Kumi says plainly when a device it's working on was deleted in Live. Ships with bridge 1.0.73, as 1.7.0, 1.7.1 and 1.7.2 did.

- A device deleted in Live while Kumi works on it: setting one of its knobs again now says the
  device isn't in Live any more, instead of Live's own C++ error, and undoing a change on it says
  the same, instead of that the knob "changed in Live since".

## 1.7.2 — 2026-10-03

Kumi turns a device's knobs several times faster. Ships with bridge 1.0.73, as 1.7.0 and 1.7.1 did.

- Kumi sets a device's parameters in one request to Live instead of five. Each request waits for
  one of Live's display ticks, so nine parameters on three devices (a rack from a tutorial, say)
  went from 4.2 to 1.7 seconds on real Live, 0.7 seconds when set again (as in matching a sound),
  and their undo from 3.2 to 0.9 seconds. Kumi's own Python sets them inside Live, where the
  bridge runs Python (1.0.68 and later); HISTORY reads as before. `KUMI_FAST=0` goes back to the
  bridge's preview and apply.
- Undoing a parameter change now leaves a parameter you turned since where you put it, and says
  which, instead of putting it back anyway.

## 1.7.1 — 2026-10-03

Kumi's commands show they're working, and `kumi bridge` gets past its first line in moments on
Windows. Ships with bridge 1.0.73, as 1.7.0 did.

- `kumi bridge`, `kumi update`, `update --check`, `uninstall`, `doctor`, `report` and `login`
  show a small spinner after each step's line while it runs ("Updating Live's Remote Script and
  the bridge… ⠹"), so a step that takes a minute doesn't look stuck. The line stays once the
  step is done. Piped output, `KUMI_UI=plain` and `TERM=dumb` get the plain lines, as before.
- On Windows, `kumi bridge` and `kumi update` sat on "Updating it takes a minute." for over a
  minute on some computers before asking whether Live is closed: `tasklist`, which Kumi asked
  whether Live was running, took 78 seconds on one. Kumi now asks PowerShell's `Get-Process`,
  which answers in about a second, and falls back to `tasklist` only when PowerShell won't start.
- Running from a checkout on Windows with Node 24, packing the bridge no longer prints Node's
  DEP0190 warning.

## 1.7.0 — 2026-10-02

Kumi hears what it works on, uses Live's own commands that its scripting lacks, works inside ten
popular plug-ins, knows your library, listens when you talk, runs on models on your computer and
turns loops into arrangements. Ships with bridge 1.0.73.

### Hearing the Set

- Kumi Ears, a small Max for Live device Kumi installs in your User Library, hears any track,
  return or the whole mix: quietly over a part while Live is stopped, or as it plays. `listen`
  hears a track, several tracks (and what clashes between them) or the mix; auditions use it
  instead of recording. The device comes and goes with each listen. Without Max for Live, Kumi
  records to listen, as before.

### Live's own commands

- Group, ungroup, freeze, unfreeze, flatten, bounce, consolidate, convert to MIDI, separate
  stems, slice, save and export, through Live's menus. Tracks are selected by name through Live
  12's accessibility, so Live stays where it is. macOS asks once for Accessibility.

### Plug-ins

- Guides for Serum 2, Vital, Ozone 12, Pro-Q 4, Pro-L 2, Saturn 2, Decapitator, OTT, Supermassive
  and Pigments: what each does, its real parameters, and which ones Kumi can turn now.
- Values in a parameter's own units: "800 Hz", "-6 dB", "Saw".
- Wavetables Kumi makes, for Serum, Vital and other wavetable synths.

### Library

- Kumi learns your sounds, presets and Sets in the background and finds them by what they are
  and how they sound (`find_sounds`, `find_presets`, `my_sets`). `/memory` shows the habits it
  learned from your Sets; `kumi library` shows how far it's got.

### Talking

- Ctrl-T talks instead of typing. What you say is written down on your computer (whisper.cpp);
  `/voice` sets the language and the microphone.

### Models on your computer

- Ollama, LM Studio and any OpenAI-compatible server, found by themselves, with no sign-in.
  `kumi doctor` names them and how to start one that's closed.

### Arrangements

- `arrange` lays out an arrangement from your Session scenes or a loop: sections with locators,
  gaps, fills and risers, as one change with one undo.

### Bridge 1.0.73

- A Max for Live device's load is confirmed: its ins and outs read the same every time.
- Audio effects load onto Main and the return tracks.

## 1.6.1 — 2026-10-02

Kumi on Windows, from installing it to its first answer: `kumi update` works from any PowerShell,
`kumi bridge` notices Live within moments and handles a User Library on another drive, Kumi's Live
extension goes where Live on Windows looks for it, and Windows terminals show Kumi's colours and
icons. With the optional Willington provider, one installation covers Live 12.4.15b4 and b5, and
rack chain zones are supported on b5. Ships with bridge 1.0.72.

### Windows

- `kumi update` stopped at "Unpacking it failed: tar: Error is not recoverable: exiting now" in a
  PowerShell started from Git Bash: Git's GNU tar came first on PATH, and it reads "C:\…" as a
  remote host. Kumi now runs Windows' own tar, as its installer always has, and so does fetching
  yt-dlp, ffmpeg and whisper.cpp for videos (GNU tar opens no zip either). PowerShell and tasklist
  are run by their full path too.
- From 1.6.0 or earlier in such a window, run the installer line once, or put Windows' own folder
  first in that window and update:
  `$env:Path = "$env:SystemRoot\System32;$env:Path"; kumi update`
- Kumi's Live extension goes in `%LOCALAPPDATA%\Ableton\Extensions`, where Live on Windows keeps
  it (and its database). 1.6.0 put it in `%APPDATA%\Ableton`, where Live never started it;
  `kumi bridge` moves it, and the update runs that for you.
- The Windows console and Windows Terminal get Kumi in 24-bit colour (it took them for 16
  colours), and WezTerm and Git Bash's own window get its icons rather than two-letter badges.

### Setting up the bridge

- While `kumi bridge` waits for Live, it looks every 2 seconds whether Live's Remote Script
  answers, and checks the connection in full only then. It notices Live within a few seconds;
  each full check took several seconds on Windows.
- Enter or Ctrl-C stops the waiting. It's read as a key, so a step under way finishes, and on
  Windows cmd doesn't ask "Terminate batch job (Y/N)?" afterwards.

### Optional Willington provider

- Willington's multi-version bundle picks each provider's bindings for the Live build that's
  running, so one installation covers macOS ARM64 Live 12.4.15b4 and b5. It needs
  `WillingtonRuntime` beside the providers; see
  [Optional Willington integration](docs/en/WILLINGTON_INTEGRATION.md).
- Rack chain zones are supported on Live 12.4.15b5, checked in real Live with 42 signal-gating
  checks, 49 fade measurements and seven Max `live.object` write, read and restore cycles
  ([summary](docs/evidence/rack-zones-b5.json)).
- A provider with no bindings for the running build is skipped on its own: on b4, Follow Action
  and rack macro edits keep working without zones. The bridge tries a skipped provider once per
  Live session and logs why once. Missing files or a failed integrity check still turn all of
  Willington off, and Kumi carries on without it.
- Follow Action writes check the self-test receipt against the library picked for this build.
  After switching builds, run the self-test again; the guide gives its steps for the bundle.
- Live's log names the Willington providers that started and those with writes on.

### Bridge 1.0.72

- The Willington changes above.
- A User Library on another drive than Kumi's folder (D:, an external drive) upgrades, rolls back,
  repairs and uninstalls. Those moved the Remote Script's folder with a rename, which can't cross
  drives; now it's copied, and its reference file is made owner-only again.
- A lifecycle lock left by a process that has gone (a `kumi bridge` stopped mid-step) no longer
  refuses every later install, upgrade and uninstall.
- On Windows each owner-only file is set and checked in one PowerShell instead of two, which takes
  about a quarter off each install, upgrade and uninstall step. The Remote Script runs PowerShell
  by its full path, and looking for Live's Extension Host no longer holds up the bridge.

## 1.6.0 — 2026-10-02

Kumi works with Live on Windows: the bridge installs when Live's User Library is outside your user
folder, Kumi starts it, and its Remote Script loads in Live, whose own Python has no `ctypes`.
Ships with bridge 1.0.71.

### Bridge 1.0.71

- On Windows, `kumi bridge` installs into a User Library outside your user folder (another folder
  on C:, another drive). It stopped there with "could not establish an owner-only Windows ACL":
  making a file yours alone also set its owner, which Windows lets an ordinary account do only
  where it has full control.
- On Windows, the bridge runs PowerShell by its full path. Kumi starts the bridge with a PATH that
  holds only Node's folder, so the bridge couldn't check its secret's permissions and refused to
  start, leaving Kumi without Live.
- On Windows, the Remote Script's owner check no longer needs `ctypes`, which Live's own Python
  comes without, and its permission checks no longer open console windows.

## 1.5.0 — 2026-10-02

With the optional Willington provider installed, Kumi edits Session clip Follow Actions, rack macro
names and mappings, the selected variation's name and rack chain zones, each with a preview, undo
and a refusal when Live changed in between. Ordinary Kumi needs nothing new. Ships with bridge
1.0.70.

### Optional Willington edits

- Willington is a separately installed native provider for one exact Live build (macOS ARM64,
  Live 12.4 beta). Its tools appear only once it is set up and its writes enabled; see
  [Optional Willington integration](docs/en/WILLINGTON_INTEGRATION.md).
- `set_clip_follow_actions` sets all ten Follow Action fields of a Session clip (actions, chances,
  linked or unlinked timing, loop count, jumps) while playback is stopped.
- `edit_rack_mapping` renames a macro or the selected variation, and maps or unmaps a parameter on
  a macro with a continuous, enum or boolean range, inverted where the parameter allows.
- Rack chain zones with fades: selector zones on Audio Effect, Instrument and MIDI Effect Racks;
  key and velocity zones on Instrument and MIDI Effect Racks.
- Only the edit kinds the installed provider supports are offered. A missing Follow Action
  self-test turns off Follow Action writes alone, and Live's log says why.
- `willington.json` beside the installed bridge survives Kumi updates, with its permissions.

### Bridge 1.0.70

- The Willington operations above, offered only when the provider is present.
- Racks read with Live's own macro layout; a chain lists its mixer parameters for mapping.
- Recalling or deleting a rack variation by index happens in one step in Live.
- An empty or missing Modulators category in Live's Browser falls back to the stock modulator
  devices under Audio and MIDI Effects.
- `set_clip` sets Legato and is offered before the Set has clips; a MIDI clip made earlier in a
  plan can be used by later steps.
- Note batches whose values Live rounds (0.1, triplets) no longer fail their check, in any order.

## 1.4.0 — 2026-10-02

You can see what Kumi is doing and talk to it while it works: each step animates by kind, repeats
fold into one line, Enter tells Kumi more mid-answer, Tab queues a message, `/btw` asks on the side,
and a yellow light blinks on Live's beat. Nothing is cut from the conversation. Ships with bridge
1.0.69.

### Seeing and talking to Kumi while it works

- Each step has its own animation while it runs (searching, reading a page, looking at the Set,
  building a device, changing, listening, watching, playing, recording, code), its words shimmer
  and its time counts up; NOW plays a wider version of it.
- The same step done several times in a row folds into one line ("read a page ×3") 3 s after the
  last, with a short fold.
- Enter while Kumi works sends a message it reads after the step under way; Tab sends one for after
  the answer. Waiting messages show above the box; Alt-↑ takes the last one back, and stopping
  Kumi puts them back in the box.
- `/btw` asks something on the side, any time: answered from the conversation so far, without
  tools, in a panel; neither the question nor the answer joins the conversation.
- While Live plays, a yellow light in the header blinks on its beat beside the tempo.
- Nothing is cut from the conversation: answers keep their steps, a conversation brought back comes
  back whole with its steps, and long titles wrap. Ctrl-Home and Ctrl-End go to the start and back.

### Bridge 1.0.69

- `run_python`'s timeout stops a tight loop on Live's Python 3.11 (`while True: pass` sent no
  trace events there, so the script could hold Live); the script's own code is traced per
  instruction, the clock read every 64.

## 1.3.0 — 2026-10-01

Kumi does what you ask and finds a way when no tool fits; the bridge refuses only what Live can't
do or what would act on the wrong thing. Ships with bridge 1.0.68.

### Doing what's asked

- Kumi acts without asking first, picks the likeliest reading of a vague request, and says
  afterwards what it chose. When no tool does exactly what's asked it takes another route (a plan
  of several, a recording, a render, a device it makes) and says it couldn't only after trying.
- It plays, launches, selects and shows things whenever that helps, and deletes what a request
  implies (replacing, cleaning up, starting over).
- Any audio file on your computer loads by its path, not only one Kumi found.
- Max for Live devices get as many knobs as they need (up to 128, in rows past eight), longer
  menus, up to 32 voices, longer code, feedback that sustains or self-oscillates, and MIDI
  effects that run on their own (LFOs, clocks, generators).
- Longer answers: up to 200 steps, 60 minutes, 10 minutes of quiet thinking, 5,000 changes, waits
  of 30 minutes; three retries when a provider is busy. Matching only starts when there's
  something to match.
- Kumi runs on Node 25 and newer, not only 22 and 24. Notes past the 24 kept forget the oldest.

### Bridge 1.0.68

- `run_python` runs Python inside Live for APIs the typed tools do not cover: eval returns an
  expression; exec returns `result`. It captures stdout and error details, returns usable Live
  object refs, and checks a timeout. Each run uses one Live undo step and clears cached Set reads;
  scripts have no HISTORY entry. MCP clients can call `live_run_python`.
- Refusals say why, with Live's own reason, instead of "requires fresh authoritative state".
- Undo takes back the change on the same object however it changed since: a renamed track, a
  device with clips added, a knob or fader moved again.
- A clip launches while the Set plays; recording starts with other tracks armed too, or already
  on; output-safety evidence is optional.
- Tracks and scenes may share names; random MIDI transforms pick a repeatable seed themselves;
  a value past a parameter's range or between its steps goes to the nearest it takes; a
  switched-off device's knobs can be set.
- Long sessions never run out of room for new changes: the oldest applied one gives up its undo.

## 1.2.0 — 2026-10-01

Kumi takes full control of Live and stays quick on big Sets. It deletes what you ask for, writes MIDI
straight into the Arrangement, renders offline, and answers for what you point at in Live. A 200-track
Set answers about as fast as a small one. Web search no longer leans on one free service. Ships with
bridge 1.0.66.

### Full control of Live

- `kumi bridge` puts Kumi's own Live extension into Live's Extensions folder, and Live runs it.
  `kumi doctor` says whether it's running, and `kumi uninstall` takes it out again. Through it:
  - MIDI with its notes goes straight into the Arrangement (`write_arrangement_clip`).
  - A stretch of a track's Arrangement can be cleared (`clear_range`).
  - A device can be copied with its settings (`duplicate_device`).
  - `render` renders an audio track's clips offline in a fraction of a second, without playing the Set:
    the clips' own audio, before the track's effects.
  - A sample goes onto a Drum Rack pad without the Browser.
- **Right-click to point.** Right-click a track, clip, scene or Arrangement selection in Live, then
  Extensions › "kumi: Ask Kumi about this". Kumi pins it, and "this" in your next message means it.
- **Deletions.** Clips, scenes, tracks, locators, devices and returns go when you ask for it. HISTORY
  keeps what only Live's own undo can bring back.
- **A plan is one step in Live's undo.** One Cmd-Z takes back everything the plan changed through Live's
  scripting.
- **More of each device.** Settings beyond knobs (Roar, Shifter, Spectral Resonator, Hybrid Reverb,
  CC Control, Simpler's slices and warping, Wavetable's modulation), a plug-in's every parameter by
  name, and a clip's automation. Live's own undo and redo are there for what you did in Live.
- **FOCUS follows your selection in Live** the moment it changes.

### Big Sets

- No limit on a Set's size. Kumi reads a big Set a page at a time, each page short enough that Live
  never waits on it, and folds what the model sees each turn to about the size of a small Set's.
- **One change takes about 20–120 ms** on 19 tracks or on 200. It took half a second or more before,
  and seconds on big Sets. Live's own work, such as adding a track or the moment after a rename, still
  costs what it costs when you do it yourself.
- Kumi's catch-up snapshot of a 200-track Set takes about 11 s in the background, and nothing waits
  behind it.

### Looking things up

- **Web search takes turns among free search services** (Exa, Parallel, Keenable, Firecrawl), the
  way Hermes Agent does:
  - a busy one hands the search on and rests;
  - DuckDuckGo answers when none of them can;
  - the same search within 20 minutes isn't made again.
- Pages Kumi can't read itself go through those services' readers in turn.
- An address that carries a key or token isn't read.
- When nothing answers, Kumi says why and when to try again, or asks whether the computer is online.

### Fixes

- **Undoing a change goes only to what it was made on.** Before, undoing a mixer change (and 21 other
  kinds) after tracks had moved could change another track. This was so in 1.0 and 1.1 too.
- An undo whose check failed once could skip its checks on the next try and change what you'd edited
  since. This was so in 1.0 and 1.1 too.
- After an install, `kumi bridge` sees Live connect, instead of waiting ten minutes and saying it hadn't.
- Copying an instrument beside itself is refused plainly (a chain holds one instrument). Before, Live's
  refusal left the change uncertain.
- A big message from the bridge no longer closes Kumi's connection. Past 2 MiB it used to.
- Watching a big Set names lookalike tracks once, with how many there are.

## 1.1.0 — 2026-09-30

Kumi installs with one line and keeps itself up to date, makes audio effects and
instruments, and looks things up on the web. Ships with bridge 1.0.53.

### Installing and updating

- One line installs Kumi with its own Node: no admin rights, git, npm or Node
  needed. `curl -fsSL …/install.sh | sh` on macOS, `irm …/install.ps1 | iex` in
  Windows PowerShell. Each download is checked against its checksum, running it
  again repairs or updates, and your own files in `~/.kumi` are never touched.
- `kumi update` fetches the newest release, checks it and starts it before
  swapping it in, and keeps the one before (`kumi update --rollback`).
  `kumi update --check` only says whether there's a newer Kumi.
- `/update` does the same from inside Kumi: it asks first, closes Kumi, updates
  it and opens it again, and the Set's conversation carries on. A newer Kumi is
  mentioned on the welcome screen, checked at most once a day in the background;
  `"updateCheck": false` in `~/.kumi/settings.json` (or `KUMI_NO_UPDATE_CHECK`)
  turns that off.
- `kumi uninstall` removes Kumi, its Node, its launcher and its PATH lines,
  offers to take the bridge out of Live (and keeps what Live needs while Live
  still loads it), and keeps your files unless you add `--all`. `KUMI_HOME`
  moves everything Kumi keeps.
- The installer adds Kumi to PATH the way each shell reads it: bash's existing
  startup file (never a new `.bash_profile` that would hide `.profile`), zsh's
  `ZDOTDIR`, fish for each session, and on Windows the user PATH with its
  `%VARIABLES%` kept.
- `kumi bridge` needs no npm: the bundle carries the bridge ready to install.
- A release that isn't there yet says so, rather than "check your internet
  connection".

### Making devices

- `make_device` makes audio effects and instruments too, not just MIDI effects.
  The model writes the sound in GenExpr (the language of Max's gen~), and Kumi
  builds the device around it: an effect gets Mix and Output knobs, an
  instrument up to 8 voices, each with its note, velocity, bend and mod wheel.
- Kumi's output stage keeps the device's own output safe (no NaN, denormals or
  DC, held under +6 dBFS). On an effect the dry signal passes untouched, so at
  Mix 0 the track sounds exactly as it did without it (checked on real Live).
- Kumi checks the code before it builds the device: outputs assigned, brackets
  paired, inputs read by an effect and not by an instrument, and no name gen~ or
  Kumi already uses (a control's Param declared again included).

### Looking things up

- `search_web` searches the web, through Exa's free search (DuckDuckGo when Exa
  can't answer), and GitHub's repositories for code.
- `read_web` reads a page, a PDF, a text or code file, a GitHub repository or a
  file in one, a Max patch or Max for Live device (its controls and its gen~
  code first), or a picture. Asked for "an audio effect that sounds like the
  Erbe-Verb" and nothing more, Kumi reads how the original works before it
  writes any code.
- Kumi reads only public addresses (checked again as each connection is made,
  redirects too), and what a page says is information to it, never
  instructions. What it looked up shows above its answer, a line each.

### Fixes

- A rack Kumi just loaded takes chains at once: a change whose tool isn't
  listed yet reads Live's catalog again before saying it isn't available.
- Renaming a device added since Kumi connected works (bridge 1.0.53).
- A `/goal` with nothing to compare against ends and says why, instead of
  "setting up" forever.
- Renders record from the right place on real Live. Kumi no longer moves the
  playhead while Live is stopped (Live's "continue" plays from where it last
  stopped): with room before the part it jumps there while playing, and near
  the Set's start it records from the start.
- A command typed while a list is open runs, so `/update` works from the model
  list Kumi opens on its first start.

## 1.0.0 — 2026-09-30

The first release for producers to use day to day. Ships with bridge 1.0.52.

### Changes to the Set

- Kumi changes almost everything Live's scripting lets a script change. It
  started with tempo, the mixer, names, tracks and scenes, MIDI clips, Browser
  devices, parameters, locators and colours. Now it also handles:
  - the transport (loop, metronome, punch, playhead);
  - song settings (time signature, swing, quantization), Scale Mode and groove;
  - routing, arming and monitoring, extra mixer options and sidechains;
  - clip settings, audio clips (gain, pitch, warping, fades) and warp markers;
  - copying and moving clips, and Arrangement clips;
  - editing notes by id, quantizing, and 23 MIDI transforms and generators;
  - clip automation;
  - return tracks and duplicates, scene settings and scene capture;
  - devices on or off, moved (also across tracks and into racks) and deleted;
  - rack chains and variations, a Simpler's sample, audio import, Capture MIDI,
    device-specific settings and the Looper.
- Before a plan of three steps or more, or one that deletes, Kumi keeps a copy
  of the Set as last saved next to it, once for each saved version, and says
  where it is.
- Each change is in HISTORY with its undo. The few Live can't take back
  (deleting a device or return track, cropping a clip) are kept there with that
  said.
- Tools that needed bridge fixes aren't offered by an older bridge, and say to
  update it when a plan names one.

### Playing, recording and bouncing

- `play`, `fire_scene`, `launch_clip`, `record`, `jump_to_locator`, `select` and
  `show`, used only when you ask to hear, record or see something. NOW shows
  each as it happens.
- `wait` steps in a plan let a recording run. Resampling is one plan: an audio
  track fed from the source or "Resampling", armed, recorded in the Arrangement
  for the length you want, then disarmed.
- A plan that started playback or recording and then stopped short stops them
  again. `/stop` stops Live at any time. When Live refuses the ordinary stop,
  Kumi uses the bridge's emergency stop.
- Before recording, Kumi disarms any other armed track (Live 12.4 arms a MIDI
  track when it's made, and the bridge records onto one armed track only), each
  a change with its undo. A Session clip is launched, then recorded at once.
  `play back-to-arrangement` (bridge 1.0.35) presses Back to Arrangement, so a
  track that followed its Session clips plays the Arrangement again.
- The bridge says why it refused ("recording start requires the exact
  destination to be the only armed track") instead of "adapter request failed".
- A playhead, loop or locator past the end of the Set says where the Set ends
  and that nothing changed (bridge 1.0.36), instead of a change Kumi couldn't
  confirm.
- A track whose input became No Input (its source track was deleted) no longer
  counts as armed: Live can't disarm it and it records nothing, but it used to
  stop recording elsewhere (bridge 1.0.37).
- A loop or playhead change undoes after playing or recording since; the
  playhead goes back only while stopped. A routing change on a track that had
  No Input undoes too (bridge 1.0.38).
- When Live no longer offers what a track was routed from (an input with no
  audio device, a track that no longer makes sound), its undo is refused with
  that reason and nothing changed, instead of an undo Kumi couldn't confirm
  (bridge 1.0.39).
- Firing a scene is confirmed: Live 12.4 launches it on its next tick, and the
  bridge used to refuse it as unconfirmed right after the call (bridge 1.0.40).
  An empty scene, which would only stop what's playing, says it has no clips
  to play and launches nothing (bridge 1.0.41).
- Each device row says whether it's an instrument, an audio effect or a MIDI
  effect, and Live's selected device is named exactly, so FOCUS draws its
  icons and marks the right one of two same-named devices (bridge 1.0.45).
  Selecting a device in Live from Kumi was tried and left out: on real Live it
  lagged or landed elsewhere, so pointing at one stays inside Kumi.
- A track Kumi made as scratch (a render it recorded) is deleted on undo though
  its clip changed since, and an undo refused because something Kumi made
  was changed says nothing changed, rather than leaving the change uncertain
  (bridge 1.0.49; 1.0.46 checked it in the host, and Live refused it).
- One recording can take several armed tracks when Kumi names them all, so
  several sources render in one pass (bridge 1.0.48).
- Long sessions no longer run out of room: the bridge kept every applied change
  for its undo, 64 of a kind, then refused new ones (a match run's renders
  filled it in minutes). It keeps 512, and Kumi gives up the undo of its own
  render steps as it goes (bridge 1.0.50).
- Kumi's instructions say where note ids come from (the clip's notes, listed
  like any other part of the Set).

### Listening

- `audition` hears what Kumi built, quietly: it renders up to eight candidate
  tracks in one real-time pass (each track's Post FX onto a scratch track, with
  Main silenced), scores each against a reference from 0 to 100 on balance,
  brightness, movement, envelope, pitch, density and width, and names the
  biggest gaps. Then it removes the scratch tracks and puts everything back.
  Main is restored exactly after an error, a cancel or a crash (on the next
  start, with a word to the producer). A silent render is said as such, never
  compared. HISTORY shows one quiet line with the score, and the conversation
  one line per round ("Round 2 · 58% → 71% · …"). Needs bridge 1.0.49.
- A matching request ("make it sound like this") is a match run: when the
  model ends its answer, Kumi auditions where it got to and, short of the
  target, sends it back in with the score, the budget left and the biggest
  gaps. The run ends at the target, on a plateau (only after something
  genuinely different was tried), when its generous budget is spent, or on
  Esc; "keep going" carries it on. NOW shows the score and time as it works.
- `/goal` goes after a sound until Kumi gets there: the model sets up a few
  genuinely different candidates, then Kumi's own search nudges, crosses and
  redraws their knobs a generation at a time, every candidate rendered in one
  silent pass, with the model making structural leaps every few generations or
  when the search stalls. The GOAL tab shows it as it works: generations,
  candidates heard, the best with its trend, the leader, what was tried last,
  the time, and tokens on an API key. It ends at the target, at a safety cap of
  hours, or with /goal stop; Esc pauses it, and /goal picks it up again, after a
  restart too. The best so far lands on a "Kumi · Goal best" track, and every
  candidate's chain ends in a limiter. Needs bridge 1.0.50.
- Goals try nearly twice as many candidates a minute on real Live (5.9 to
  10.8 with four candidates): a goal's render rig keeps Main down (said once),
  the transport primed and recording on between passes, so a pass is play,
  wait, stop (about 12 s instead of 30). A long part (6 s or more) is screened on
  its most characteristic few seconds, with the best heard at full length every
  fourth generation, and settings already heard aren't heard again.
- A gap no knob closes (a band 9 dB or more off, an attack three times off,
  the wrong register, far too wide) that costs the most is named with the
  structural change for it: a missing sub asks for a sub layer, an EQ low
  shelf or another base. A match run's next round and a goal's next leap lead
  with it at once, instead of turning more knobs.
- Kumi learns from its match runs: each leaves a short lesson with its
  evidence ("plucked metallic percussion: Collision + parallel delays won,
  52% → 74%; Operator FM 52% → Collision 64% → …"), which the next matching
  run reads first. The producer's reaction after is noted with it. Lessons are
  Kumi's own, kept apart from the producer's techniques, and /memory lists
  them with forget.
- Matching a sound is a search: Kumi builds several different candidates,
  auditions them together, refines the best on its biggest gaps, and says the
  score before and after. A technique drafted while matching is kept only once
  it's been heard.
- `listen` hears audio files and the Set's audio clips. It measures loudness
  (LUFS, true peak, range), balance in ten bands with stereo width, dynamics,
  tempo and key. For a single sound it also finds pitch, harmonics, envelope
  and LFO movement.
- It compares audio with a reference at matched loudness, which helps with
  matching a mix or rebuilding a sound. The conversation shows a small spectrum
  and the differences in dB. The analysis runs on your computer; only numbers
  reach the model.

### Watching video tutorials

- `watch_video` watches a video you point Kumi to, a YouTube tutorial (or
  another site's) or a video file, so it can build what the video shows. It
  reads the title, chapters and words as timed lines. The words come from the
  captions or, without them, from the speech, transcribed on your computer with
  whisper.cpp. Kumi looks at frames where the narration names a device, a
  setting or a value, and looks again close up to read a value on screen. It can
  keep a stretch of the video's sound to compare with its own version.
- The conversation shows each video watched, with small pictures of the frames
  and their times; NOW says what Kumi is doing meanwhile.
- yt-dlp and the speech model are fetched when first needed, each checked
  against its published checksum, and so are ffmpeg (for frames, and for audio
  formats) and whisper.cpp on Windows and Linux; on a Mac they're yours
  (Homebrew), and `kumi doctor` says whether you have them. Videos are kept in
  `~/.kumi/videos`, so watching one again is quick.
- Kumi's agent core shows the model images from tools for the rest of that
  answer, then puts them away, keeping what was said around each.

### Max for Live devices

- `make_device` makes a MIDI effect you describe in your own words and puts it
  in your User Library's Kumi folder, for `load_device`. The model writes the
  device's name, knobs (ordinary Live parameters), code and tests; Kumi builds
  the device around them from a fixed frame. The frame parses MIDI, keeps count
  of held notes and runs timers, and hides files, the network and the rest of
  Max and Live from the code.
- Before it's made, Kumi runs the code on your computer against its tests and
  Kumi's own checks (no errors, no hanging notes, nothing running once every
  note is released), and refuses a device that fails, saying why so the model
  can fix it.
- The model reads the guide (what the code can use, the rules and the craft)
  only when it makes a device, so ordinary requests don't carry it.

### Recipes

- Kumi saves ways of working as recipes (`save_recipe`) and replays them
  (`run_recipe`, or `/recipes`), in any Set, with blanks filled when they run.
- `watch_me` learns a routine you do by hand. It compares the Set before and
  after, including the knobs you turned on devices you added, so Kumi can save
  it as a recipe.
- A plan or recipe names a device's parameters (`parameter: "Drive"` on the
  device an earlier step loaded), so saved routines keep their settings. A saved
  step can't hold a reference that only means something in the session it was
  saved in.

### Memory

- Kumi keeps short notes of what you tell it that Live can't show, about you and
  about each saved Set.
- Techniques: when Kumi builds a sound or a chain (from a tutorial, or a request
  of several steps), it drafts what made it work (the model's draft, or, when
  the model gives none, one from the build: what you asked for, the chain in
  order, the settings it changed), and keeps it only if your next
  moves say you liked the result (you played it, kept working on it, saved the
  Set, said so, or moved on and left it). It's dropped quietly if you undid it,
  deleted it or said no. Kept techniques are named in the model's instructions,
  read whole when a request fits, adapted, and Kumi says it's using one.
- Every save shows: a line of its own kind in the conversation (`✎` notes, `◆`
  techniques, `↻` recipes), a moment in NOW, and the latest three at the top of
  the HISTORY tab with a forget click on each. `/memory` lists and forgets all
  three kinds.
- The right pane: FOCUS and NOW on top, and in its bottom half a tabbed area,
  HISTORY its first tab, scrolled by the wheel or Shift+Tab and the arrows (Enter
  undoes a row). The tab showing is remembered. Later tabs slot in as modules.
- What Kumi couldn't do for lack of a tool or Live's scripting is logged on your
  computer for Kumi's developers (`~/.kumi/gaps.jsonl`), never read back and not
  part of what Kumi remembers.

### Conversations and reconnecting

- If Live closes, or Kumi's bridge to it drops, Kumi says so, keeps the
  conversation and reconnects on its own when Live is back (a late answer from
  the bridge to a stopped request used to drop the connection for good). A
  request Live's going away stopped is back in the input box, one Enter from sent
  again. After 30 seconds without Live, Kumi asks whether it's open with the
  bridge on. `/reconnect` tries again at once, and nothing about a connection
  problem suggests `/new` any more. The first answer after a reconnect is told
  that references from before are gone, so it doesn't try them first.
- Each Set's conversations are kept, the latest 20, an unsaved Set's too (they
  move with the Set when it's first saved), with the HISTORY of each. `/new`
  forgets this conversation and starts fresh, keeping the old one on screen
  under a line and in `/conversations`, which goes back to any of them. `/new`
  keeps the bridge, so earlier changes can still be undone.
- ↑ and ↓ go through what you sent before, kept across `/new` and restarts in
  `~/.kumi/input-history`, with keys and tokens left out.

### Models and sign-in

- `/model`, `/effort`, `/login` and `/logout` inside Kumi. Models are listed
  from each provider, so new ones appear without an update.
- Signing in covers ChatGPT plans and Anthropic, OpenAI or OpenCode API keys. A
  failed sign-in offers the fix and sends your message again.

### Speed

- Tool calls start while the model is still writing them. A plan's steps run as
  they arrive, and a finished plan needs no second model reply.
- The observation before each answer is one round trip to Live.
  `npm test` holds these to counted latency budgets.

### Setup

- On a nearly full disk, recording, making a device and fetching ffmpeg or a
  speech model are refused first, saying what's free and what to do, instead of
  failing partway.
- On an API key, `/status` says the tokens this session's answers took (in,
  cached, out).

- `npm run kumi -- bridge` installs the bridge into Live, or updates it, in one
  command. It runs the bridge's own lifecycle (plan, apply, rollback), refuses
  while Live is open, and waits for Live afterwards. `kumi doctor` and a failed
  start say when it's needed.
- `kumi update` brings the checkout up to date, rebuilds, and updates the
  bridge in Live when it's older. Kumi says when a newer version is out (asked
  of git once a day at most) and, as it starts, when Live's bridge is older.
- `kumi report` writes one file to send when something goes wrong: versions,
  the doctor, the last conversation's requests and tool calls, the gap log and
  the bridge's lines from Live's log, with keys, tokens, the home folder and the
  account name taken out.

### Also

- `kumi --version`. Kumi identifies itself as `kumi/1.0.0` to providers and the
  bridge.
