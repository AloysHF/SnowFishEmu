# EmulatorJS Core (Browser)

SnowFishEmu can run in the browser as a standard
[EmulatorJS](https://emulatorjs.org) core. The build follows EmulatorJS's own
pipeline: the Rust libretro core is compiled for `wasm32-unknown-emscripten`,
linked against the `EmulatorJS/RetroArch` fork, and packaged as the
`<core>-wasm.data` bundles that an EmulatorJS page loads at runtime.

The project site ships a ready-to-use player at
<https://AloysHF.github.io/SnowFishEmu/play.html>: visitors pick a
self-contained game ZIP from their own machine and it runs from a blob URL,
so nothing is uploaded and the site does not host any game data.

## What you get

Every nightly publishes a single asset:

| File | Contents |
|------|----------|
| `snowfishemu-emulatorjs.zip` | Both core variants, the build report `cores/reports/snowfishemu.json`, `core.json`, `build.json`, `license.txt` and a README |

The two `.data` files stay separate inside the ZIP: EmulatorJS requests
`snowfishemu-wasm.data` or `snowfishemu-legacy-wasm.data` by name depending on
WebGL2 support, so one bundle cannot serve both cases.

The bundle is laid out like this:

```
snowfishemu-emulatorjs.zip
├── cores/
│   ├── snowfishemu-wasm.data
│   ├── snowfishemu-legacy-wasm.data
│   └── reports/snowfishemu.json
├── core.json
├── build.json
├── license.txt
└── README.md
```

Each `.data` file is a 7z archive containing `snowfishemu_libretro.js`,
`snowfishemu_libretro.wasm`, `core.json`, `build.json` and `license.txt`.

## Install into a site

EmulatorJS always fetches cores from `<EJS_pathtodata>cores/`, so host the
runtime yourself (or use the pinned CDN files) and drop the core beside it:

```
data/
├── loader.js
├── emulator.min.js
├── emulator.min.css
├── compression/
│   ├── extract7z.js       # extracts the core .data archive
│   └── extractzip.js      # extracts ZIP content
└── cores/
    ├── snowfishemu-wasm.data
    ├── snowfishemu-legacy-wasm.data
    └── reports/snowfishemu.json
```

`emulator.min.zip` only contains `emulator.min.js` and `emulator.min.css`;
the `compression/` files are loaded on demand from the same EmulatorJS data
directory. Without `extract7z.js` the core download ends in a "Network Error".

To upgrade the runtime, replace the runtime files with a newer EmulatorJS
release (≥ 4.2.3) and keep this `cores/` directory.

## Use

```html
<div id="game"></div>
<script>
  EJS_player = "#game";
  EJS_core = "snowfishemu";
  EJS_gameUrl = URL.createObjectURL(gameZip);
  EJS_gameName = gameZip.name;
  EJS_pathtodata = "data/";
  EJS_startOnLoaded = false;
</script>
<script src="data/loader.js"></script>
```

`site/play.html` in this repository is a complete example that loads a
self-contained game ZIP.

The player only accepts **self-contained `.zip` game packages**. EmulatorJS
detects the archive by its data signature, extracts it into the wasm
filesystem with the directory structure preserved, and hands the core the
first extracted entry whose extension is listed in `core.json` (`app`) — not
the archive. The core re-derives the bootable application on its own, so the
package keeps working no matter how the archive was assembled:

```
cjns_QVGA_SNOWFISHV2.app
cjnsRes_QVGA_SNOWFISH.app
```

The application and its companion resource containers (a `*Res*`/`*.pak` file
beside the package) stay in the same directory inside the archive, exactly as
they sit beside a bare package on disk. The core extracts a ZIP itself on
desktop and RetroArch, and applies the same deterministic entry-point rule
everywhere: a lone `.app` boots, otherwise the resource containers are
excluded and the single remaining application boots; an ambiguous archive is
refused rather than guessed. When EmulatorJS hands a resource container first
(user-made archive order), the core switches to the sibling application —
always boot what `scripts/package-games.py` would pick for the same archive
on desktop.

`scripts/package-games.py` writes one package per title from the game tree:

```bash
python scripts/package-games.py            # tmp/snowfish_game -> dist/
python scripts/package-games.py --only "超级女生梦工场" --dry-run
```

`EJS_gameName` keeps the original package name for display and save naming.
Guest writes stay in memory and are lost when the page is reloaded.

## Rendering

The core renders its framebuffer through libretro's software path as XRGB8888
at the application's native size: 240×320 for the QVGA titles. The play stage
scales the output to fit the page; pixel-art applications look best with
nearest-neighbor scaling.

## Controls

EmulatorJS maps its RetroPad to the core's phone-keypad layout:

| Input | Guest key |
|-------|-----------|
| D-pad, left/right sticks | D-pad |
| A (South) | Left soft key |
| B (East) | Right soft key |
| X (North) | Phone keypad `*` |
| Y (West) | Phone keypad `#` |
| L | Menu |
| Hold L3 + D-pad/sticks | Number layer: digits 1-4 |
| Hold L3 + A / B / X / Y | Number layer: digits 5-8 |
| Hold L3 + Start | Number layer: digit 9 |
| Hold L3 + L | Number layer: digit 0 |

The core's direct keyboard layout mirrors the standalone frontend: the arrow
keys move, `X`/`Z` are the left/right soft keys, `S` is `*`, `A` is `#`, `Q`
is Menu, and digits `1`–`9`/`0` drive the numeric keypad (`6` is the shared
OK/6 slot). The exact keys for EmulatorJS's own keyboard mapping are shown
in its control settings. Touch controls and physical gamepads are provided
by EmulatorJS and arrive through the libretro pointer and RetroPad devices;
pointer input over the game screen is forwarded to the guest as pen/touch
events, and the virtual keypad option draws the keypad around it (a dock
below in portrait, side rails in landscape).

## Saves

Applications do not have battery-backed save RAM in this core, so `core.json`
sets `"save": false` to hide EmulatorJS's save-file buttons. Libretro save
states are implemented by the core (`SFEMSTAT` envelope with a version tag and
a content fingerprint) and handled by EmulatorJS; they stay in the browser's
local storage.

## Building the bundle

The nightly workflow runs this automatically. To build locally you need an
activated [emsdk](https://emscripten.org/docs/getting_started/downloads.html)
(`emmake` in `PATH`), `p7zip`, `zip`, and the pinned nightly toolchain:

```bash
# Rust's prebuilt emscripten stdlib carries wasm exception handling, which
# Binaryen's Asyncify pass rejects. Rebuild std with panic=abort instead.
cargo +nightly build -p snowfishemu-libretro \
  --target wasm32-unknown-emscripten --profile wasm-release \
  -Zbuild-std=std,panic_abort

scripts/build-emulatorjs-core.sh
```

The script clones the pinned `EmulatorJS/RetroArch` revision, links the
staticlib with `Makefile.emulatorjs`, builds the WebGL2 and legacy variants, and
writes `out/snowfishemu-emulatorjs.zip`. `--work-dir` moves the RetroArch
checkout out of `target/`, which matters on CI because `rust-cache` restores
`target/` without the checkout's `.git`.

The Pages deployment fetches the pinned EmulatorJS runtime, downloads the
`snowfishemu-emulatorjs.zip` asset from the rolling `nightly-build` release,
and redeploys after every successful Nightly Build.
