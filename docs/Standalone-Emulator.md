# Standalone Emulator

This guide covers building and running the standalone `snowfishemu` binary,
loading applications, keyboard and gamepad controls, the offline startup switches, the
headless harness, and all command-line options.

## Supported Platforms

| Platform | Architecture | Status |
|----------|-------------|--------|
| Windows | x86_64 | ✅ |
| macOS | x86_64, aarch64 | ✅ |
| Linux | x86_64, aarch64 | ✅ |

## Installation

Download the latest standalone binary for your platform from the
[Releases](https://github.com/AloysHF/SnowFishEmu/releases) page, or the
rolling `nightly-build` prerelease for the current master.

You can also build it from source:

```bash
cargo build -p snowfishemu --release
```

The binary is produced at `target/release/snowfishemu` (`.exe` on Windows).

## GUI launcher

Starting `snowfishemu` with **no arguments** opens a launcher window instead of
printing a CLI error. It lets you pick an `.app` package, shows the equivalent
command line (`snowfishemu.exe …`) live as you edit the form, and spawns the
same executable with explicit CLI arguments. Dropping a file sets the
application package, and a copy button puts the equivalent command line on the
clipboard.

An optional extra-arguments field appends additional CLI flags (for example
`--scale 4`) to both the preview and the launched process. The `添加参数` list
is generated from the real `snowfishemu` CLI definition, so every available
option is listed with its Chinese description, value placeholder and default;
clicking an entry inserts it. Typing `--` shows matching completions, and the
field checks the input live: unknown options, missing values, duplicates and
stray positional arguments are reported and block launching until fixed.

The emulator reads the `.app` package directly and needs no firmware or system
directory, so the launcher hides the system-directory controls.

Passing **any** argument — including `--help`, `--version`, a game path, or a
headless flag — bypasses the launcher and keeps the command-line behaviour
described below. The launcher remembers the last application and recent
packages in the platform config directory (`%APPDATA%\snowfishemu` on Windows,
`~/Library/Application Support/snowfishemu` on macOS,
`$XDG_CONFIG_HOME/snowfishemu` or `~/.config/snowfishemu` on Linux). Child
output goes to `%TEMP%\snowfishemu-last-launch.log` and its tail is shown if
the emulator exits with an error. When started by double-click on Windows, the
short-lived console window is hidden; a terminal you opened yourself stays
open.

The launcher UI lives in the shared [`emu-shell`](https://github.com/AloysHF/emu-shell)
crate so future emulator projects can reuse the same shell instead of copying
the window code.

## Synopsis

```text
snowfishemu [OPTIONS] <PATH>
```

## Options

| Option | Value | Default | Description |
|---|---|---|---|
| `<PATH>` | path | *required* | Path to the `.app` package or a self-contained `.zip` game package. |
| `--no-free-play` | flag | off | Turn the registered-handset purchase answers off for diagnostics (they are on by default; `SF_FREE_PLAY=0` is the environment opt-out). |
| `--no-offline-http` | flag | off | Turn the local HTTP responder off for diagnostics (it is on by default; `SF_OFFLINE_HTTP=0` is the environment opt-out). |
| `--scale <SCALE>` | integer ≥ 1 | `2` | Integer window scale factor over the 240x320 surface. |
| `--headless` | flag | off | Run without opening a window. |
| `--frames <COUNT>` | integer | `60` | Frames to run in headless mode. |
| `--instruction-limit <COUNT>` | integer | `200000000` | Maximum guest instructions per callback. |
| `-S, --screenshot <PATH>` | path | — | Run headlessly, save a PNG screenshot, then exit. |
| `--screenshot-frames <COUNT>` | integer | `30` | Frames to run before capturing. |
| `--press <FRAME:KEY>` | `FRAME:KEY` (repeatable) | — | Scripted phone-key press at an exact frame, using the core's key indices (10 = left soft key, 5 = OK, 25 = right soft key). Headless and screenshot runs only. |
| `--virtual-keypad` | flag | off | Draw an on-screen phone keypad around the game (dock below in portrait, side rails in landscape) and click it with the mouse; the game area still receives guest pen/touch input. |
| `--remap <GUEST_KEY:KEY>` | `GUEST_KEY:KEY` (repeatable) | — | Remap a guest key to a host key. |
| `-v, --verbose` | flag | off | Enable debug logging. |

The offline startup switches are on by default, so every title launches
with the same command. `--no-free-play` / `--no-offline-http` turn one off
for diagnostics; `SF_FREE_PLAY=0` / `SF_OFFLINE_HTTP=0` are the
environment opt-outs.

## Loading Applications

The standalone emulator accepts `.app` executables and self-contained
`.zip` game packages:

```bash
# Load an application directly
snowfishemu path/to/game.app

# Load a ZIP game package (the application inside boots; the archive also
# carries its companion resource containers)
snowfishemu path/to/game.zip

# Open a 4x window (960x1280)
snowfishemu path/to/game.app --scale 4

# Offline startup: purchase service + local HTTP answers (on by default)
snowfishemu path/to/game.app

# Diagnostics: turn a provisioning switch off
snowfishemu path/to/game.app --no-offline-http
```

### Resource files

Titles that ship a companion resource container keep it next to the `.app`
(or in the same archive directory inside a `.zip` package), and the emulator
discovers it automatically — the same rule the libretro core follows:

1. **Exact sibling**: `<content-stem>.pak` or `<content-stem>.res` next to
   the content file wins outright.
2. **Fuzzy siblings**: otherwise every sibling file whose name mentions
   `.pak` or `res` (case-insensitive) is served, so a title that ships
   more than one container takes all of them.

A download request naming a pack is answered with that pack's own bytes.
See [Game Compatibility](Game-Compatibility.md) for the per-title resource
notes.

## Default Key Mappings

| Phone Input | Keyboard |
| --- | --- |
| Direction pad | Arrow keys |
| Left soft key | `X` |
| Right soft key | `Z` |
| Menu | `Q` |
| Numeric keypad | `1`–`9`, `0` (`6` is the shared OK/6 slot) |
| Phone keypad `#` | `A` |
| Phone keypad `*` | `S` |
| Exit | Escape |

On this phone OK shares its guest slot with digit 6, so the `6` key is the
single keyboard entry for both confirm and digit 6. Enter, W and RShift are
unused; every guest slot has exactly one physical key. The arrows still share
their guest slots with digits 3/5/7/9 as on the phone keypad.

A connected physical gamepad uses the same RetroPad layout as the libretro
core. Keyboard, gamepad and the optional keypad dock combine as a logical OR
per guest key:

| RetroPad Input | Phone Input |
| --- | --- |
| D-pad, left/right sticks | Direction pad |
| A (South) | Left soft key |
| B (East) | Right soft key |
| X (North) | Phone keypad `*` |
| Y (West) | Phone keypad `#` |
| L (left shoulder) | Menu |
| Hold L3 + D-pad/sticks | Number layer: digits 1–4 (up, down, left, right) |
| Hold L3 + A / B / X / Y | Number layer: digits 5 / 6 / 7 / 8 |
| Hold L3 + Start | Number layer: digit 9 |
| Hold L3 + L | Number layer: digit 0 |

L3 (left stick click) is a pure modifier: while held the normal pad keys are
suppressed and the chords type the numeric keypad; L3 alone sends nothing.
Because OK shares its guest slot with digit 6, the pad's only entry for that
slot is L3 + B (digit 6). Start is unused in the base layer, and R, Select,
L2, R2 and R3 are unused. See the
[RetroArch Core](RetroArch-Core.md#retropad-button-mapping) guide for the same
mapping in the libretro frontend.

### Mouse and touch

Holding the left mouse button over the 240x320 game area sends guest pen
events: press sends pen down (selector 7), dragging sends pen move (selector
9), and release sends pen up (selector 8) with the coordinates packed as
`(x << 16) | y`. Titles with touch controls respond to clicks or drags;
keypad-only titles ignore them. With `--virtual-keypad` enabled, the area
around the game screen becomes the clickable keypad instead, while the game
area keeps sending guest pen input.

### Key remapping

The `--remap` option rebinds a guest key to any host key using
`GUEST_KEY:KEY` syntax. Guest key names are `0`–`9`, `q` (left soft key),
`e` (right soft key), `enter` (OK), `left`, `right`, `up`, `down`, `n`
(`*`), `m` (`#`), and `menu`; host keys use names such as `space`, `x`,
`f1`, or `backspace`. Escape is always reserved for exiting. Because OK
shares its guest key with digit 6 on this phone, `enter` and `6` name the
same guest key and remapping either rebinds both:

```bash
# Rebind the shared OK/6 slot to Space instead of the 6 key
snowfishemu path/to/game.app --remap 6:space

# Put the dpad on WASD and bind Menu to Tab
snowfishemu path/to/game.app --remap up:w --remap down:s --remap left:a --remap right:d \
  --remap menu:tab
```

## Virtual Keypad

Start the emulator with `--virtual-keypad` to draw a phone-style keypad
below the 240x320 game screen:

```bash
snowfishemu path/to/game.app --virtual-keypad
```

The window grows to fit the keypad. The standalone frontend follows the guest
screen orientation: a landscape screen splits the keys into two side rails
flanking the centred game, while this handset's fixed 240x320 screen is
portrait, so it uses the dock below the game. Clicking a key with the left
mouse button presses the matching guest key and holds it while the pointer
stays on the button, so directions and other holds behave like the keyboard.
The keypad covers the soft keys, directions, OK, the T9 digits, `*` and `#`,
plus decorative green answer and red hang-up handset keys in the two outer
cells of the down row that emit no guest key (the virtual M menu key was
removed; Menu stays available from a keyboard or gamepad). The keyboard and
a connected gamepad keep working alongside it. Mouse presses on the game
area are forwarded to the guest as pen/touch events.

## Offline Startup

The SnowFish SDK gates its titles behind carrier-billing initialization, and
the original servers are retired. Two answers are active by default so
titles reach their own menus with a plain launch; nothing is forced into
the guest's state — the guest still runs its own flow:

- **Free play** makes the platform answer the purchase service as a
  registered, billing-capable handset: carrier billing present, subscriber
  identity found, and the account record backed by the service store.
- **The offline HTTP responder** answers the SDK's carrier-facing HTTP
  transaction locally with a payload-free `200 OK`, runs the SDK's own
  result parser, and notifies its registered completion callback. It only
  acts when the guest actually drives the socket path, so titles that
  never reach the network are untouched.

`--no-free-play` / `--no-offline-http` (or the environment equivalents
`SF_FREE_PLAY=0` / `SF_OFFLINE_HTTP=0`) turn an answer off for
diagnostics. The key recipes that reach each title's play state are
documented per title in [Game Compatibility](Game-Compatibility.md).

## Audio

Supported games pass their embedded MIDI tunes to the platform's music
slot. The windowed emulator plays them as 44.1 kHz stereo audio and
switches to the new tune when the game changes music. If no audio device
is available, the emulator continues silently. Headless and screenshot
runs skip audio output.

## Logging

Logs go to stderr through the `log`/`env_logger` facade; the default filter
is `warn`. Raise it for diagnostics:

```bash
RUST_LOG=debug snowfishemu path/to/game.app
RUST_LOG=trace snowfishemu path/to/game.app   # includes per-slot traces
```

## Headless Mode and Screenshots

Run the emulator without a window — useful for automated testing and batch
processing:

```bash
# Run 120 frames silently and exit
snowfishemu path/to/game.app --headless --frames 120

# Take a PNG screenshot after 120 frames, with scripted key presses
snowfishemu path/to/game.app -S shot.png --screenshot-frames 120 \
  --press 30:10 --press 60:5
```

`--press frame:key` schedules scripted phone-key presses at exact frames
during headless and screenshot runs, so the offline bring-up recipes in
[Game Compatibility](Game-Compatibility.md) drive the capture. A screenshot
only writes a PNG when the guest actually rendered a frame within the
allotted frames; blank runs are reported as failures. Screenshots use the
native 240x320 framebuffer resolution, extended with the keypad dock when
`--virtual-keypad` is passed.

## Headless Harness

`sfa_headless` drives the same machine core without a window — the
deterministic path for compatibility work and regression testing:

```bash
sfa_headless <path/to/game.app> --frames 30 \
  [--dump-fb <dir>] [--keys 10 --keys 5] [--press frame:key] \
  [--no-free-play] [--no-offline-http] [--no-app-pump] [--no-keys]
```

| Option | Description |
|---|---|
| `--frames <COUNT>` | Frames to pump after boot (default 5). |
| `--keys <INDEX>` | Queue a few key presses after boot (indices into the key map). |
| `--press <FRAME:KEY>` | Press a key at an exact frame; repeatable. A press holds the key for one frame and releases it on the next, so a scripted run advances two frames per press. |
| `--no-keys` | Skip the automatic bring-up key replay so an explicit `--keys`/`--press` sequence is the only input. |
| `--no-app-pump` | Suppress the per-frame app-activate/resume event (diagnostic only). |
| `--dump-fb <DIR>` | Write per-frame framebuffer dumps (one 32-bit word per pixel). |
| `--dump-mem <ADDR:LEN:PATH>` | Dump a guest memory range after the run, hex `addr`/`len`; repeatable. |
| `--serve-asset <PATH>` | Side-load a local file to answer download requests. |
| `--serve-match <SUBSTR>` | Substring a request path must contain for `--serve-asset` (default `.pak`). |
| `--no-free-play` / `--no-offline-http` | Turn a provisioning switch off for diagnostics (on by default; `SF_FREE_PLAY=0` / `SF_OFFLINE_HTTP=0` are the environment opt-outs). |
| `--instruction-limit <COUNT>` | Maximum guest instructions per callback (default 200000000). |

## Package Inspector

`sfa_info` prints a package's header fields, segment layout, and relocation
summary:

```bash
sfa_info <path/to/game.app>
```

## Disassembler

`sfa_disasm` disassembles a range of the relocated code segment without
running anything. It decodes ARM at the code base (`0x101000`) by default;
`--thumb` selects Thumb for interworking ranges, and `--address`/`--length`
pick the range (both accept decimal or `0x`-prefixed hex). Literal pools
show their relocated runtime values. Addresses and instruction words match
the wrapper scan output (`sfa_headless -v`) and the platform-slot tables in
[Game File Formats](Game-File-Formats.md):

```bash
# The slot +0x38 wrapper stublet of a title
sfa_disasm <path/to/game.app> --address 0x128D38 --length 0xC
```

```text
00128D38: E51CC004  ldr r12, [r12, #-0x4]
00128D3C: E1A0E00F  mov lr, pc
00128D40: E59CF038  ldr pc, [r12, #0x38]
```

## Corpus Screenshots

The compatibility documentation and the site gallery use
emulator-rendered captures, one per corpus title, produced by:

```powershell
scripts/batch-screenshots.ps1 -GameDirectory <corpus-dir>
```

The script drives the standalone emulator's headless screenshot mode
(`-S <path>` with `--screenshot-frames` and scripted `--press frame:key`
key presses) through each title's documented bring-up recipe from
[Game Compatibility](Game-Compatibility.md). Packages without a recipe
use 200 frames without input by default. The emulator discovers the
sibling resource containers, and the script names each PNG after the
executable package's parent directory. Captures with the same name get
numeric suffixes in `docs/images`.

## Examples

```bash
# Basic usage
snowfishemu path/to/game.app

# 4x window with the offline startup switches
snowfishemu path/to/game.app --scale 4

# Headless bring-up replay, then dump the framebuffer frames
sfa_headless path/to/game.app --frames 200 --no-keys \
  --press 30:10 --press 60:10 --press 90:10

# Inspect a package
sfa_info path/to/game.app

# Disassemble a wrapper stublet
sfa_disasm path/to/game.app --address 0x128D38 --length 0xC
```
