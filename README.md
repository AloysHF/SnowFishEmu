# SnowFishEmu — A SnowFish (SFA) feature-phone application emulator written in Rust

<p align="center">
  <img src="res/logo-banner.png" alt="SnowFishEmu" width="600">
</p>

<p align="center">
  <a href="https://aloyshf.github.io/SnowFishEmu/"><img src="https://img.shields.io/badge/Website-SnowFishEmu-1F9FD0?logo=githubpages&logoColor=white" alt="Website"></a>
  <a href="https://github.com/AloysHF/SnowFishEmu/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AloysHF/SnowFishEmu/ci.yml?branch=master&label=CI&logo=github" alt="CI"></a>
  <a href="https://git.libretro.com/libretro/snowfishemu/-/pipelines"><img src="https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fgit.libretro.com%2Fapi%2Fv4%2Fprojects%2Flibretro%252Fsnowfishemu%2Fpipelines%3Fref%3Dmaster%26per_page%3D1&query=%24%5B0%5D.status&label=Pipeline%20Status&logo=gitlab&cacheSeconds=300" alt="Gitlab Pipeline Status" ></a>
  <a href="https://github.com/AloysHF/SnowFishEmu/releases/latest"><img src="https://img.shields.io/github/v/release/AloysHF/SnowFishEmu" alt="Release"></a>
  <a href="https://github.com/AloysHF/SnowFishEmu/releases"><img src="https://img.shields.io/github/downloads/AloysHF/SnowFishEmu/total" alt="Downloads"></a>
  <a href="https://sonarcloud.io/dashboard?id=AloysHF_SnowFishEmu"><img src="https://sonarcloud.io/api/project_badges/measure?project=AloysHF_SnowFishEmu&metric=alert_status" alt="Quality Gate Status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-BSD%203--Clause-blue.svg" alt="License: BSD 3-Clause"></a>
  <a href="https://discord.gg/E4SQjXUkZy"><img src="https://img.shields.io/badge/Discord-Join%20Us-5865F2?logo=discord&logoColor=white" alt="Discord"></a>
  <a href="https://qm.qq.com/q/LAO7DKAWUC"><img src="https://img.shields.io/badge/QQ%E7%BE%A4-Join%20Us-12B7F5?logo=tencent-qq&logoColor=white" alt="QQ Group"></a>
</p>

SnowFishEmu is a Rust emulator for SnowFish (SFA) applications on feature phones. It loads `.app` executables directly, runs guest code through a pure-Rust ARM core, and bridges the phone services the applications rely on. It runs on the desktop, in RetroArch, and in the browser via EmulatorJS; save states use the `SFEMSTAT` signature.

## Features

- **SFA package support** — header parsing, code relocation, optional sibling resource files, plus `sfa_info` inspector and `sfa_disasm` disassembler
- **ARM/Thumb CPU emulation** — ARMv4T core with ARMv5TE completion (BLX interworking, DSP multiplies)
- **Service bridge** — platform API table with wrapper-based dispatch, guest file I/O, a synthetic handset IMEI and a bit-exact LZ stream decompressor
- **GDI display and MIDI audio** — 240×320 RGB565 framebuffer with bitmap blits and an embedded CJK font, plus 44.1 kHz stereo MIDI music
- **Offline startup** — network and pay service queries answered locally so titles reach their menus without retired servers
- **Save states and headless tools** — versioned `SFEMSTAT` snapshots, frame-limited runs, PNG screenshots and a headless bring-up harness
- **Three frontends** — standalone desktop window, libretro core and WebAssembly browser core with an [online player](https://AloysHF.github.io/SnowFishEmu/play.html)

## Quick Start

Requires [Rust](https://www.rust-lang.org/tools/install) (stable). Game files are not included; supply legally obtained `.app` applications separately.

```bash
cargo build --release -p snowfishemu
target/release/snowfishemu path/to/game.app
```

- **Desktop**: [Standalone Emulator](docs/Standalone-Emulator.md) — installation, key mappings, offline switches and all CLI options
- **RetroArch**: [RetroArch Core](docs/RetroArch-Core.md) — installation, RetroPad mapping and known limitations
- **Browser**: [EmulatorJS Core](docs/EmulatorJS-Core.md) — online player and self-hosting

## Documentation

- [Architecture](docs/architecture.md) — codebase structure, boot flow and service bridge
- [Standalone Emulator](docs/Standalone-Emulator.md) — options, controls, headless harness and screenshots
- [RetroArch Core](docs/RetroArch-Core.md) and [Android](docs/Android-Libretro-Core.md) / [iOS](docs/iOS-Libretro-Core.md) / [EmulatorJS](docs/EmulatorJS-Core.md) cores
- [SnowFish/SFA Application Format](docs/Game-File-Formats.md) — container layout, API slots and offline services
- [Game Compatibility](docs/Game-Compatibility.md) — corpus status, per-title play recipes and known gaps
- [Contributing](docs/CONTRIBUTING.md) — code style and testing

## License

SnowFishEmu is distributed under the [BSD 3-Clause license](LICENSE). It does not include any game data; you must supply your own `.app` files obtained from a device you own.
