# Aukin DAW

**English** · [Español](README.es.md)

A simple DAW for playing live with backing tracks, written in Rust (egui + cpal). Currently Windows only.

The app's interface is in Spanish; on-screen labels are quoted here as they appear.

![Edit view: timeline, section markers and mixer](docs/screenshots/edit.png)

![Live view: playlist, large controls and section jumps](docs/screenshots/live.png)

```
cargo run --release                    # open the app
cargo run --release -- song.aukin      # open a song
cargo run --release -- --control       # with the local API enabled
cargo run --example dispositivos       # channels offered by each output
cargo test
```

Executables are in `target/release`: `aukin-daw.exe` (the app) and `aukinctl.exe` (API client).

## Song info

**Herramientas → Datos de la canción…** stores artist, album, composer, year, key, A4 frequency,
instrument tuning, capo, notes and lyrics in the `.aukin` file. **Detectar tonalidad y afinación**
estimates key and tuning from the pitched tracks (drums and vocals are ignored). Check the key by ear. When the lowest guitar note makes it clear, it also suggests the
string tuning.

## Usage

- **Edit view:** timeline with a grid in bars or time, snapping, mixer and undo.
  Each song's tempo and time signature are in the transport bar.
  - Drag clips to move them, drag their edges to trim them and press `S` to split them.
  - **Section markers:** `K` at the cursor, or double-click the marker row.
    Click to jump, drag to move, right-click to rename or delete.
  - **Loop:** drag with the right button on the ruler (right-click removes it) and toggle with `L`.
- **Live view:** playlist, large controls, marker jumps and loop, also during playback.
  You can't switch songs while one is playing.
- **Preferences (Ctrl+,):** audio and buffer, per-channel outputs with delay, interface, editing,
  live, control (MIDI and API), files and the list of shortcuts.

- **Audio import:** WAV, MP3, FLAC, OGG and unencrypted MOGG. A `.mogg` is split into WAV tracks:
  two similar neighbouring channels become a stereo pair and the rest stay mono (the file doesn't
  say which instrument is on each channel, so you have to name them and set the panning).

- **Pitch:** «Tono» moves the song up or down by up to 6 semitones without changing its speed, and
  is saved with the song. Drums, click and guide are left alone (recognised by name or output);
  once the pitch is changed, each mixer track has a «Tono» checkbox to choose. It is processed
  when you pick it or when the song is opened, takes a few seconds, and Play waits meanwhile.
  Uses [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch) (MIT).

- **Click and count-in:** «1 aquí» sets where bar 1 starts, «Click» generates a click on the
  «Click» output and «Cuenta» adds count-in bars before playback.
- **Beat map:** for recordings made without a click, the `set_beats` command stores the time of
  every beat; click, grid, snapping and bar counter follow it without touching the audio.
  **Detectar pulsos** (detect beats) computes it from the selected clip's track or, with nothing
  selected, from everything that is audible, and also suggests the time signature and where the
  song starts. It uses the [Beat This!](https://github.com/CPJKU/beat_this) model (MIT, bundled);
  check the result by ear.

## Effects and tools

The **Herramientas** (Tools) menu gathers what acts on a track:

- **Track effects** (also the «FX» button in the mixer): equaliser with low cut, compressor, chorus,
  delay and reverb, applied in that order, before volume and pan. They work in real time and are
  saved with the song.
- **Autotune**, for a voice or any one-note-at-a-time instrument: key, scale (all notes, major or
  minor), how much to correct and how fast (0 ms sounds robotic). Like pitch changes, it is
  processed in the background and Play waits. It doesn't touch the original audio.
- **Detect beats**, the same as the transport button.

### External tools (plugins)

Any program that reads a WAV and writes another can be a tool. Make a folder with a `tool.json`
inside the tools folder (Herramientas → «Abrir la carpeta de herramientas»,
`%APPDATA%\Aukin DAW\tools`):

```json
{
  "name": "Invertir audio",
  "description": "Shown above the controls.",
  "command": ["ffmpeg", "-y", "-i", "{input}", "-af", "areverse,volume={volumen}dB", "{output}"],
  "params": [{ "id": "volumen", "label": "Volumen (dB)", "min": -12, "max": 12, "default": 0 }]
}
```

`{input}` is the audio of the selected clip (32-bit float stereo WAV), `{output}` the WAV the program
must write, and each parameter is replaced by its value. No shell is involved; a program found inside
the tool's folder wins over one on the system, and the tool runs with that folder as its working
directory. The result replaces the clip's audio (Ctrl+Z goes back). There is a working example in
[`docs/tools/invertir`](docs/tools/invertir/tool.json) (needs ffmpeg).

A tool is a program running with your permissions: only install the ones you trust. Aukin never
takes tools from a song or a playlist, and the API and MCP can't run them.

VST and CLAP plugins are not supported yet.

## Closing and updating

- With unsaved changes, quitting or switching songs offers to save them.
- **New versions:** on startup Aukin checks the GitHub releases. The installed copy downloads the
  installer, verifies its SHA-256 sum and runs it when the app closes; «Instalar y reiniciar»
  (install and restart) does it right away. It never installs while the app is open or while
  another Aukin window is running, and shows no notice in live view. The portable version only
  notifies. Configure it in Preferences → Files.

## External control

- **MIDI pedal or keyboard:** Preferences → Control → «Aprender» (learn), then press the pedal.
  Actions: play/pause, stop, go to start, next/previous song, next/previous marker and loop.
  Switching songs only works when stopped and with no unsaved changes.
- **Local API** (`127.0.0.1:8731`, this computer only): one JSON line per command. Enable it with
  `--control`, `--control=PORT` or in Preferences.

```
aukinctl list                      # all commands
aukinctl status
aukinctl play
aukinctl seek seconds=12.5
aukinctl marker name=Chorus
aukinctl mute track=1 on=true
aukinctl '{"cmd":"volume","track":0,"db":-6}'
```

Unknown commands and fields are rejected with a message. If no app is listening, `aukinctl`
explains how to start it. A request that doesn't start with `{` (from a browser, for example) is
disconnected without running anything.

## Files

- `.aukin`: one song with its audio (ZIP). Stores tempo, markers, loop and trims.
- `.aukinset`: a playlist with all its songs (ZIP). On import, the songs are copied to
  `%APPDATA%\Aukin DAW\playlists`.
- Paths inside that folder are stored as relative, so the playlist keeps working if the folder
  moves.
- **Backups** in `%APPDATA%\Aukin DAW\backups`: automatic (every 5 minutes if there are changes,
  configurable) and the previous version on every save. The latest 30 are kept.
  File → Open backup.

Channel assignments and their delays are stored per computer, not in the song.
If a track points to a channel the computer doesn't have, it is muted and the app warns you.

## To do

Android (multiple-output test), iPad, interfaces that only expose their outputs through ASIO,
fades at clip edges, MIDI on Android.

## Connecting an AI (MCP)

`aukin-mcp` is an MCP server that lets an AI see and edit the open song: whatever it asks for
appears on the user's screen right away. It translates each tool into the local API, so the DAW
must be open with `--control` (or «Control» enabled in Preferences).

```
claude mcp add aukin -- C:\path\to\aukin-mcp.exe
```

- **What it can do:** the whole transport, and editing tempo, markers, loop, tracks (name, output,
  pan, volume), clips (move, trim, split, duplicate, delete), importing audio, undo and redo,
  highlighting a clip and changing the zoom.
- **Safety:** it only listens on `127.0.0.1`. It doesn't expose `open` (opening files by path). In
  live view it rejects all editing and only allows the transport. It also rejects edits while the
  user is dragging something.
- **User control:** every AI change is one undo step (Ctrl+Z) and the status bar shows «IA: …».
- **Another port:** `aukin-mcp --port 9000` or the `AUKIN_PORT` variable.

## Installing

From the repository's *Releases* page:

- **`Aukin-DAW-X.Y.Z-setup.exe`**: installer. By default it installs for your user only (no
  administrator needed), adds a Start menu shortcut and, optionally, associates `.aukin` files.
  Settings, playlist and backups live in `%APPDATA%\Aukin DAW` and are not removed on uninstall.
- **`Aukin-DAW-X.Y.Z-windows-portable.zip`**: the same without installing; unzip and run
  `aukin-daw.exe`.
- **`SHA256SUMS.txt`**: checksums to verify the downloads.

The executables are not signed, so Windows SmartScreen may warn you the first time
(«More info» → «Run anyway»).

## Development and releasing

```
cargo test                                   # tests
cargo clippy --all-targets -- -D warnings    # same as CI requires
cargo fmt --all
iscc installer\aukin-daw.iss /DAppVersion=0.1.0   # local installer (needs Inno Setup 6)
```

- **CI** (`.github/workflows/ci.yml`): on every push and pull request it checks formatting, clippy
  and tests, and builds in release.
- **Release** (`.github/workflows/release.yml`): bump the version in `Cargo.toml`, commit and push
  a matching tag, for example `git tag v0.2.0 && git push origin v0.2.0`. The workflow builds,
  generates the installer, the ZIP and the checksums, and creates the release. A tag with a hyphen
  (`v0.2.0-beta1`) is marked as a pre-release. It can be run by hand from the *Actions* tab to try
  it: the files are kept as artifacts and nothing is published.
- **Dependabot** proposes dependency and action updates every week.

## License

Aukin DAW's code is released under the [MIT License](LICENSE). It bundles the
[Beat This!](https://github.com/CPJKU/beat_this) beat model (MIT) and Signalsmith Stretch (MIT).

The [madmom](https://github.com/CPJKU/madmom_models) key model is **not included**: it is an optional
download from the song info window, licensed under
[CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) (no commercial use), by Filip
Korzeniowski and Gerhard Widmer (Johannes Kepler University Linz).
