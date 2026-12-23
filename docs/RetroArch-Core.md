# RetroArch Core

This guide covers installing and running the SnowFishEmu libretro core for
RetroArch, loading content, supported features, and controls.

## Supported Platforms

| Platform | Architecture | Standalone | Libretro |
|----------|-------------|------------|----------|
| Windows | x86_64 | ✅ | ✅ |
| macOS | x86_64, aarch64 | ✅ | ✅ |
| Linux | x86_64, aarch64 | ✅ | ✅ |
| Android | arm64-v8a, armeabi-v7a, x86, x86_64 | — | ✅ (see [Android Libretro Core](Android-Libretro-Core.md)) |
| iOS | arm64, x86_64 | — | ✅ experimental (see [iOS Libretro Core](iOS-Libretro-Core.md)) |
| Switch 1 | aarch64 (libnx) | — | ✅ experimental (see [Switch Libretro Core](Switch-Libretro-Core.md)) |
| Switch 2 | aarch64 (libounce) | — | ✅ experimental (see [Switch Libretro Core](Switch-Libretro-Core.md)) |
| PS Vita | armv7 | — | ✅ experimental (see [PS Vita Libretro Core](PSV-Libretro-Core.md)) |

## Installation

### Manual Installation

Build the libretro core:

```bash
cargo build -p snowfishemu-libretro --release
```

Cargo names the cdylib after its lib target, so this produces
`snowfishemu.dll` on Windows (`libsnowfishemu.so` on Linux,
`libsnowfishemu.dylib` on macOS) under `target/release/`.

RetroArch expects the core file to be named `snowfishemu_libretro.<ext>`, so
rename it accordingly before placing it into RetroArch's `cores/` directory.
Copy `snowfishemu_libretro.info` into RetroArch's `info/` directory so the
frontend can display the core metadata and supported features.

## Loading Applications

1. Open RetroArch and select **Load Core > SnowFish - STEP (SnowFishEmu)**.
2. Select **Load Content**.
3. Choose a `.app` file or a self-contained `.zip` game package.

A `.zip` package is extracted by the core itself: the application inside
boots, and its companion resource containers (a `*Res*`/`*.pak` file in the
same archive directory) are served from the extracted tree. A bare `.app`
serves an optional sibling resource file the same way as in the standalone
frontend, resolved from the content path (see
[Standalone Emulator](Standalone-Emulator.md#resource-files)).

## Supported Features

- Video output at 240x320 in the RGB888 pixel format
- A 60 Hz frontend pacing rate; each presented frame advances the guest's
  millisecond UI clock, so titles pump their screens at their designed rates
- RetroPad input handling with an L3 number layer (see below)
- Keyboard input through `RETRO_DEVICE_KEYBOARD`, mirroring the standalone
  key map one-to-one (enable RetroArch's Game Focus so keys reach the core)
- `.app` and self-contained `.zip` content loading with header validation
  and code relocation
- Save states require matching content. Version 2 of `SFEMSTAT` restores
  the active MIDI tune and sample position. Version 1 states restore with
  music initially silent. Reset restores the music state from fresh boot.
- Input descriptors for frontend button labeling
- Guest pen/touch input on the game screen driven by the pointer device
- An optional on-screen phone keypad drawn around the guest screen — a dock
  below in portrait, side rails in landscape — and driven by the pointer
  device (mouse or touchscreen)
- Audio: the music slot renders MIDI to 44.1 kHz stereo using an 8 kHz
  mono synthesizer. The core sends 735 stereo frames per 60 Hz callback,
  including across loop boundaries. It supplies silence when music ends.
- Core options for CPU/HLE debug logging and the virtual keypad

## Keyboard Input

The core polls `RETRO_DEVICE_KEYBOARD` directly and uses the same layout as
the standalone frontend:

| Phone input | Keyboard |
|---|---|
| Numeric keypad | `0`–`9` (`6` is the shared OK/6 slot) |
| Direction pad | Arrow keys |
| Left soft key | `X` |
| Right soft key | `Z` |
| Menu | `Q` |
| Phone keypad `#` | `A` |
| Phone keypad `*` | `S` |

On this phone OK shares its guest slot with digit 6, so the `6` key is the
single keyboard entry for both confirm and digit 6. Enter, W and RShift are
unused; every guest slot has exactly one physical key, with no aliases.

**Enable Game Focus first** (default: Scroll Lock). RetroArch binds the
keyboard to its own hotkeys by default, which captures keys before the core
sees them; Game Focus suspends those bindings so keystrokes reach the core.
Alternatively, unbind the conflicting hotkey bindings.

Keyboard and RetroPad combine as a logical OR (plain union) per key, so
either device can hold a key at any time. RetroArch's default
keyboard-to-RetroPad bindings match the direct keyboard table: X → A → left
soft key, Z → B → right soft key, S → X → `*`, A → Y → `#`, Q → L → Menu,
arrows → D-pad, and Enter → Start (unused in the base layer). Whether a key
reaches the core as keyboard or as RetroPad, it therefore produces the same
guest key, so no conflict resolution is needed.

In 反恐精英, dismiss the revive result with the right soft key (**Z** on
the keyboard or **B** on RetroPad) to return to the mission.

## RetroPad Button Mapping

The guest keys include directions, the two soft keys, Menu, the phone keypad
`#` and `*`, and the 19-key numeric layer. Either physical pad or libretro
RetroPad uses this same layout.

| RetroPad Button | Guest key | Action |
|---|---|---|
| D-Pad Up / Left / Right / Down (or sticks) | Up / Left / Right / Down | Direction pad |
| A (South) | Left soft key | Left soft key |
| B (East) | Right soft key | Right soft key |
| X (North) | `*` | Opens the overview map in 三国危城无双 |
| Y (West) | `#` | Starts the next enemy wave in 三国危城无双 |
| L (left shoulder) | Menu | Opens the pause menu in 新鬼吹灯 |
| Hold L3 + D-Pad Up / Down / Left / Right | 1 / 2 / 3 / 4 | Number layer (L3 held) |
| Hold L3 + A / B / X / Y | 5 / 6 / 7 / 8 | Number layer (L3 held) |
| Hold L3 + Start | 9 | Number layer (L3 held) |
| Hold L3 + L | 0 | Number layer (L3 held) |

The last four rows are the **number layer**: hold **L3** (left stick click)
as a pure modifier and the chords above type the numeric keypad (guest keys
0–9). While L3 is held the base pad keys are suppressed and L3 alone sends
nothing; release it to restore the normal mapping. Start is unused in the
base layer, and R, Select, L2, R2 and R3 are unused. Because OK shares its
guest slot with digit 6, the pad's only entry for that slot is L3 + B
(digit 6); there is no separate confirm button.

## Timing

The core reports a 60 Hz pacing rate; each presented frame advances the
guest's millisecond UI clock by 33 ms, which is the cadence the titles'
own 60–120 ms screen pumps expect. No user configuration is needed; do not
compensate with the fast-forward or slow-motion settings.

## Core Options

Open **Settings > Core Options** in RetroArch to configure the core.

| Option | Choices (default first) | Description |
|---|---|---|
| CPU/HLE Debug Logging | disabled, enabled | Forward debug-level core logs to the frontend log |
| Virtual Phone Keypad | disabled, enabled | Draw the phone keypad around the game (dock in portrait, side rails in landscape) and drive it with the mouse or touchscreen |

### Virtual Phone Keypad

With **Virtual Phone Keypad** enabled the core grows the presented canvas to
fit a phone-style keypad around the 240x320 game screen. The layout follows
the host display orientation reported by the frontend through the private
environment command `RETRO_ENVIRONMENT_GET_HOST_ORIENTATION` (`0x20001`): a
portrait host gets a taller 240x559 canvas with the keypad docked below the
game, a landscape host gets two 3×4 side rails flanking the centred game.
Without that report the core falls back to the guest screen orientation,
which is always portrait here. Clicking or tapping a key presses the matching
guest key, and the key stays held while the pointer rests on it, so holds
work the same as on a physical keyboard. The keypad covers the soft keys,
directions, OK, the T9 digits, `*` and `#`; the two outer cells of the down
row render decorative green answer and red hang-up handset keys that emit no
key. The virtual M (menu) key was removed to make room for the answer key —
Menu remains available from a keyboard or a gamepad. RetroDroid hides its own
touch overlay while this option is on, because the core draws the controls
itself.

The pointer maps onto the presented canvas, and the frontend is notified of
the new geometry when the option is toggled, so the keypad never overlaps the
game screen.

Outside the dock, the pointer over the 240x320 game screen drives the guest
pen: a press sends pen down (selector 7), dragging sends pen move (selector
9), and releasing sends pen up (selector 8) with `(x << 16) | y` packed in
the event parameter. Titles that implement touch controls respond to mouse
or touchscreen clicks; titles that only use the keypad ignore them. With the
keypad disabled the whole window maps to the guest screen.

## Known Limitations

- Audio synthesis uses a shared instrument sound for MIDI notes.
- Compatibility is limited to the titles in
  [Game Compatibility](Game-Compatibility.md)
- On Windows, RetroArch's d3d11 video driver has a first-present race when
  the window starts in the background (the frontend can fault in
  `msvcrt.dll` or present one garbled frame). Launching RetroArch with the
  `gdi` video driver avoids it.
