//! SnowFishEmu standalone frontend: loads a `.app` package, boots the
//! guest, and presents the 240x320 RGB565 surface in a scaled window.
//! A headless mode with scripted key presses drives the corpus capture
//! recipes (`scripts/batch-screenshots.ps1`).

use anyhow::{bail, Context, Result};
use clap::Parser;
use log::{debug, info};
use snowfishemu_core::audio::AUDIO_SAMPLE_RATE;
use snowfishemu_core::plat::{FB_HEIGHT, FB_WIDTH};
use snowfishemu_core::virtual_keypad::{self, KeypadHold, Layout};
use snowfishemu_core::SnowFishMachine;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod gamepad;
mod input;
mod launcher;
use input::{KeyboardMapper, RemapSpec};

/// MTK key codes for the frontend's key map, mirroring the platform's
/// logical indices (see core::machine::KEY_MAP for index → code).
mod keys {
    /// Logical key indices into the core's KEY_MAP.
    pub const UP: u8 = 13;
    pub const DOWN: u8 = 14;
    pub const LEFT: u8 = 15;
    pub const RIGHT: u8 = 16;
    pub const SOFT_L: u8 = 10;
    pub const MENU: u8 = 11;
    pub const HASH: u8 = 18;
    pub const STAR: u8 = 20;
    pub const SOFT_R: u8 = 25;
    pub const OK: u8 = 5;
}

/// Instruction budget per guest call. The corpus capture recipes in
/// docs/Game-Compatibility.md are verified against this limit.
const DEFAULT_INSTRUCTION_LIMIT: u64 = 200_000_000;

#[derive(Parser)]
struct Args {
    /// Path to a `.app` package.
    path: PathBuf,
    /// Turn the registered-handset purchase answers off for diagnostics
    /// (they are on by default; `SF_FREE_PLAY=0` is the environment
    /// opt-out).
    #[arg(long)]
    no_free_play: bool,
    /// Turn the local HTTP responder off for diagnostics (it is on by
    /// default; `SF_OFFLINE_HTTP=0` is the environment opt-out).
    #[arg(long)]
    no_offline_http: bool,
    /// Run without opening a window.
    #[arg(long)]
    headless: bool,
    /// Number of frames to run in headless mode.
    #[arg(long, default_value_t = 60)]
    frames: u32,
    /// Instruction budget per guest call.
    #[arg(long, default_value_t = DEFAULT_INSTRUCTION_LIMIT)]
    instruction_limit: u64,
    /// Take a PNG screenshot after running headlessly, then exit.
    #[arg(short = 'S', long, value_name = "PATH")]
    screenshot: Option<PathBuf>,
    /// Number of frames to run before taking a screenshot.
    #[arg(long, default_value_t = 30)]
    screenshot_frames: u32,
    /// Scripted phone-key press at an exact frame, `frame:key` with the
    /// core's key indices (10 = left soft key, 5 = OK, 25 = right soft
    /// key). Repeatable. Headless and screenshot runs only.
    #[arg(long)]
    press: Vec<String>,
    /// Window scale factor (default: 2).
    #[arg(long)]
    scale: Option<u32>,
    /// Draw the on-screen phone keypad below the game and accept mouse
    /// presses on it.
    #[arg(long)]
    virtual_keypad: bool,
    /// Remap a guest key in GUEST_KEY:KEY format.
    #[arg(long = "remap", value_name = "GUEST_KEY:KEY")]
    remappings: Vec<RemapSpec>,
    /// Enable verbose logging.
    #[arg(short, long)]
    verbose: bool,
}

/// One scripted press: fire the key at `frame` for two guest frames.
struct Press {
    frame: u32,
    key: u8,
}

fn parse_presses(specs: &[String]) -> Result<Vec<Press>> {
    let mut script: Vec<Press> = specs
        .iter()
        .map(|spec| {
            let (frame, key) = spec
                .split_once(':')
                .with_context(|| format!("--press wants frame:key, got {spec:?}"))?;
            Ok(Press {
                frame: frame
                    .parse()
                    .with_context(|| format!("bad frame in {spec:?}"))?,
                key: key
                    .parse()
                    .with_context(|| format!("bad key in {spec:?}"))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    script.sort_by_key(|press| press.frame);
    Ok(script)
}

fn main() -> Result<()> {
    // Bare executable (for example a Windows double-click) opens the shared
    // launcher instead of printing a CLI error into a console that vanishes.
    // Any argument keeps the existing command-line behaviour unchanged.
    if std::env::args_os().len() == 1 {
        return launcher::run();
    }
    run_cli()
}

fn run_cli() -> Result<()> {
    let args = Args::parse();
    let log_level = if args.verbose {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };
    env_logger::Builder::new().filter_level(log_level).init();
    let presses = parse_presses(&args.press)?;
    // A .zip game package is extracted first; the extracted tree serves the
    // application and its sibling resource containers. The directory handle
    // stays alive for the whole session.
    let (_archive_dir, content_path) =
        snowfishemu_core::archive_loader::resolve_content(&args.path)?;
    let container =
        std::fs::read(&content_path).with_context(|| format!("read {}", content_path.display()))?;
    let res = discover_res_containers(&content_path)?;
    let mut machine = SnowFishMachine::load(container, &res)?;
    // Both provisioning switches are on by default (the core installs the
    // registered-handset answers and the HTTP responder at load);
    // `--no-free-play` / `--no-offline-http` turn one off for diagnostics.
    if args.no_free_play {
        machine.set_free_play(false);
    }
    if args.no_offline_http {
        machine.set_offline_http(false);
    }
    machine.boot(args.instruction_limit)?;

    if let Some(path) = &args.screenshot {
        capture_screenshot(
            &mut machine,
            &presses,
            args.screenshot_frames,
            args.instruction_limit,
            args.virtual_keypad,
            path,
        )?;
        return Ok(());
    }

    if args.headless {
        run_scripted_frames(&mut machine, &presses, args.frames, args.instruction_limit)?;
        info!("Headless run completed: {} frames", args.frames);
        return Ok(());
    }

    let scale = args.scale.unwrap_or(2).max(1) as usize;
    let (canvas_width, canvas_height) = canvas_size(args.virtual_keypad);
    let width = canvas_width as usize * scale;
    let height = canvas_height as usize * scale;
    // The Windows backend retains the buffer pointer for paint messages.
    let mut pixels = vec![0; height * width];
    let mut window = minifb::Window::new(
        "SnowFishEmu",
        width,
        height,
        minifb::WindowOptions {
            scale: minifb::Scale::X1,
            resize: false,
            ..minifb::WindowOptions::default()
        },
    )
    .context("create window")?;

    // Frame pacing ~20 fps like the platform tick.
    let frame_ms = 50u64;
    let mut audio_output = StandaloneAudio::try_new();
    let mut keypad = KeypadHold::new();
    let mut key_state = [false; 32];
    let keyboard = KeyboardMapper::new(&args.remappings);
    let mut gamepad = gamepad::GamepadMapper::new();
    let mut frame_start = std::time::Instant::now();
    while window.is_open() && !window.is_key_down(minifb::Key::Escape) {
        let layout = Layout::new(FB_WIDTH, FB_HEIGHT);
        let pointer = pointer_canvas(&window, args.virtual_keypad);
        keypad.set(if args.virtual_keypad {
            pointer.and_then(|(canvas_x, canvas_y)| {
                layout
                    .in_keypad_area(canvas_x, canvas_y)
                    .then(|| {
                        layout
                            .button_at(canvas_x, canvas_y)
                            .map(|button| button.key)
                    })
                    .flatten()
            })
        } else {
            None
        });
        let touch = pointer.and_then(|(canvas_x, canvas_y)| {
            if args.virtual_keypad && layout.in_keypad_area(canvas_x, canvas_y) {
                None
            } else {
                let (guest_x, guest_y) = if args.virtual_keypad {
                    (layout.guest_x(), layout.guest_y())
                } else {
                    (0, 0)
                };
                Some((
                    (canvas_x - guest_x).clamp(0, FB_WIDTH as i32 - 1) as u16,
                    (canvas_y - guest_y).clamp(0, FB_HEIGHT as i32 - 1) as u16,
                ))
            }
        });
        machine.set_touch(touch);
        let pad_keys = gamepad.pressed_keys();
        let keyboard_slots = keyboard.pressed_slots(|key| window.is_key_down(key));
        pump_keys(
            &keyboard_slots,
            &mut machine,
            keypad.held(),
            &pad_keys,
            &mut key_state,
        )?;

        machine.run_frame(args.instruction_limit)?;
        if let Some(audio) = &mut audio_output {
            let revision = machine.audio_revision();
            let samples = machine.take_audio_samples(AUDIO_SAMPLE_RATE as usize / 20);
            audio.push(revision, samples);
        }
        // A keypad press changes the dock without touching the guest
        // framebuffer, so with the keypad on, every frame is recomposed.
        let frame = (args.virtual_keypad || machine.take_dirty()).then(|| {
            compose_frame(
                &machine,
                args.virtual_keypad,
                canvas_width,
                canvas_height,
                keypad.held(),
            )
        });
        present_frame(
            frame.as_deref(),
            &mut pixels,
            canvas_width as usize,
            canvas_height as usize,
            scale,
            |pixels| window.update_with_buffer(pixels, width, height),
        )?;
        let elapsed = frame_start.elapsed().as_millis() as u64;
        if elapsed < frame_ms {
            std::thread::sleep(std::time::Duration::from_millis(frame_ms - elapsed));
        }
        frame_start = std::time::Instant::now();
    }
    Ok(())
}

/// Pump `frames` guest frames, firing the scripted presses at their
/// scheduled frames (each press consumes two frames: down, then up).
/// Reads the sibling resource containers the shared discovery rule names.
///
/// The rule lives in `snowfishemu_core::res` and matches the libretro
/// core's lookup: an exact `<stem>.pak`/`<stem>.res` sibling wins, else
/// every sibling whose name mentions `.pak` or `res` is served. Non-`.app`
/// files the fuzzy scan picks up are rejected by the package parser when
/// the machine loads them.
fn discover_res_containers(content_path: &Path) -> Result<Vec<Vec<u8>>> {
    let Some(dir) = content_path.parent() else {
        return Ok(Vec::new());
    };
    let entries: Vec<String> = std::fs::read_dir(dir)
        .with_context(|| format!("read directory {}", dir.display()))?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    let stem = content_path.file_stem().and_then(|s| s.to_str());
    let content_name = content_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let candidates = snowfishemu_core::res::sibling_res_candidates(stem, content_name, entries);
    let mut served = Vec::new();
    let mut containers = Vec::new();
    for name in &candidates {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        containers.push(std::fs::read(&path).with_context(|| format!("read {}", path.display()))?);
        served.push(name.as_str());
    }
    if !served.is_empty() {
        info!("serving sibling resource containers: {}", served.join(", "));
    }
    Ok(containers)
}

fn run_scripted_frames(
    machine: &mut SnowFishMachine,
    presses: &[Press],
    frames: u32,
    instruction_limit: u64,
) -> Result<()> {
    let total = presses
        .last()
        .map_or(frames, |press| frames.max(press.frame + 2));
    let mut next = 0usize;
    let mut i = 0u32;
    while i < total {
        if next < presses.len() && presses[next].frame <= i {
            let press = &presses[next];
            next += 1;
            machine.set_key(press.key, true)?;
            machine.run_frame(instruction_limit)?;
            machine.set_key(press.key, false)?;
            machine.run_frame(instruction_limit)?;
            debug!("frame {i} press={}", press.key);
            i += 2;
            continue;
        }
        machine.run_frame(instruction_limit)?;
        i += 1;
    }
    Ok(())
}

/// Save the presented frame as a PNG, with the blank-frame guard and the
/// `frame nonzero=N colors=N` statistic the batch script parses.
fn capture_screenshot(
    machine: &mut SnowFishMachine,
    presses: &[Press],
    frames: u32,
    instruction_limit: u64,
    virtual_keypad: bool,
    path: &Path,
) -> Result<()> {
    run_scripted_frames(machine, presses, frames, instruction_limit)?;

    let guest = machine.frame_pixels();
    let colors: HashSet<u32> = guest.iter().copied().collect();
    if colors.len() <= 1 {
        bail!("guest did not render a screenshot within {frames} frames");
    }
    let nonzero = guest.iter().filter(|pixel| **pixel != 0).count();
    info!("frame nonzero={nonzero} colors={}", colors.len());
    let (canvas_width, canvas_height) = canvas_size(virtual_keypad);
    let pixels = compose_frame(machine, virtual_keypad, canvas_width, canvas_height, None);
    // The presentation words carry 5-6-5 RGB expanded from the guest's
    // RGB565 surface; pack them back into RGB8 bytes for the PNG.
    let rgb: Vec<u8> = pixels
        .iter()
        .flat_map(|pixel| {
            let pixel = *pixel;
            let r = (pixel >> 19) & 0x1F;
            let g = (pixel >> 10) & 0x3F;
            let b = (pixel >> 3) & 0x1F;
            [
                (r * 255 / 31) as u8,
                (g * 255 / 63) as u8,
                (b * 255 / 31) as u8,
            ]
        })
        .collect();
    image::save_buffer(
        path,
        &rgb,
        canvas_width,
        canvas_height,
        image::ColorType::Rgb8,
    )
    .with_context(|| format!("failed to save screenshot: {}", path.display()))?;
    info!("Screenshot saved to: {}", path.display());
    Ok(())
}

/// Presented canvas size: guest size, or the guest plus the keypad dock
/// (portrait) / side rails (landscape).
fn canvas_size(virtual_keypad: bool) -> (u32, u32) {
    if !virtual_keypad {
        return (FB_WIDTH, FB_HEIGHT);
    }
    if Layout::new(FB_WIDTH, FB_HEIGHT).is_landscape() {
        (Layout::canvas_width(FB_WIDTH, FB_HEIGHT), FB_HEIGHT)
    } else {
        (FB_WIDTH, Layout::canvas_height(FB_WIDTH, FB_HEIGHT))
    }
}

/// Compose the guest frame into a canvas-sized buffer at the layout's guest
/// origin, then paint the keypad area around it.
fn compose_frame(
    machine: &SnowFishMachine,
    virtual_keypad: bool,
    canvas_width: u32,
    canvas_height: u32,
    held: Option<u8>,
) -> Vec<u32> {
    let guest = machine.frame_pixels();
    if !virtual_keypad {
        return guest;
    }
    let layout = Layout::new(FB_WIDTH, FB_HEIGHT);
    let guest_x = layout.guest_x() as usize;
    let guest_y = layout.guest_y() as usize;
    let mut pixels = vec![0xFF10_161C; canvas_width as usize * canvas_height as usize];
    for row in 0..FB_HEIGHT as usize {
        let src = row * FB_WIDTH as usize;
        let dst = (row + guest_y) * canvas_width as usize + guest_x;
        pixels[dst..dst + FB_WIDTH as usize].copy_from_slice(&guest[src..src + FB_WIDTH as usize]);
    }
    virtual_keypad::draw(
        &mut pixels,
        canvas_width,
        canvas_height,
        FB_WIDTH,
        FB_HEIGHT,
        held,
    );
    pixels
}

/// Map a held left mouse button onto the unscaled presented canvas.
///
/// Window coordinates are mapped onto the unscaled canvas, so both the
/// guest screen and the keypad dock stay hittable even if the window
/// manager hands back a different size than the one requested.
fn pointer_canvas(window: &minifb::Window, virtual_keypad: bool) -> Option<(i32, i32)> {
    if !window.get_mouse_down(minifb::MouseButton::Left) {
        return None;
    }
    let (mouse_x, mouse_y) = window.get_mouse_pos(minifb::MouseMode::Clamp)?;
    let (window_width, window_height) = window.get_size();
    if window_width == 0 || window_height == 0 {
        return None;
    }
    let (canvas_width, canvas_height) = canvas_size(virtual_keypad);
    Some((
        (mouse_x * canvas_width as f32 / window_width as f32) as i32,
        (mouse_y * canvas_height as f32 / window_height as f32) as i32,
    ))
}

fn present_frame(
    frame: Option<&[u32]>,
    pixels: &mut [u32],
    source_width: usize,
    source_height: usize,
    scale: usize,
    update_window: impl FnOnce(&[u32]) -> minifb::Result<()>,
) -> minifb::Result<()> {
    if let Some(frame) = frame {
        for (y, row) in pixels.chunks_exact_mut(source_width * scale).enumerate() {
            let start = (y / scale) * source_width;
            let source = &frame[start..start + source_width];
            for (&pixel, block) in source.iter().zip(row.chunks_exact_mut(scale)) {
                block.fill(pixel);
            }
        }
        debug_assert_eq!(frame.len(), source_width * source_height);
    }
    // Updating the window also pumps input and close messages on clean frames.
    update_window(pixels)
}

/// Sends press/release edges for the mapped keys, gamepad and held keypad key.
///
/// Keyboard, gamepad and dock combine into one per-index state before the
/// diff, so a key shared by several sources (OK and digit 6) is released only
/// when none of them holds it.
fn pump_keys(
    keyboard: &[bool; 32],
    machine: &mut SnowFishMachine,
    keypad: Option<u8>,
    pad_keys: &[u8],
    state: &mut [bool; 32],
) -> Result<()> {
    let mut pressed = *keyboard;
    for &index in pad_keys {
        pressed[index as usize] = true;
    }
    if let Some(index) = keypad {
        pressed[index as usize] = true;
    }
    for index in 0..32usize {
        if pressed[index] != state[index] {
            machine.set_phone_key(index as u8, pressed[index])?;
            state[index] = pressed[index];
        }
    }
    Ok(())
}

/// Interleaved samples the ring buffer keeps ahead of the device (2 seconds).
const MAX_RING_SAMPLES: usize = AUDIO_SAMPLE_RATE as usize * 2 * 2;

/// Ring-buffered stereo audio output backed by rodio. The window loop
/// drains the machine's music engine into the ring each frame; the device
/// pulls from the ring on its own clock. No device (or a failing one) just
/// means silence.
struct StandaloneAudio {
    _sink: rodio::MixerDeviceSink,
    _player: rodio::Player,
    ring: Arc<Mutex<VecDeque<f32>>>,
    revision: u64,
}

impl StandaloneAudio {
    /// Create the output device, or return None when no device is available.
    fn try_new() -> Option<Self> {
        let sink = rodio::DeviceSinkBuilder::open_default_sink().ok()?;
        let ring = Arc::new(Mutex::new(VecDeque::new()));
        let player = rodio::Player::connect_new(sink.mixer());
        player.append(RingSource { ring: ring.clone() });
        Some(Self {
            _sink: sink,
            _player: player,
            ring,
            revision: 0,
        })
    }

    fn push(&mut self, revision: u64, samples: Vec<i16>) {
        let mut ring = self.ring.lock().unwrap();
        if self.revision != revision {
            ring.clear();
            self.revision = revision;
        }
        ring.extend(samples.into_iter().map(|sample| sample as f32 / 32768.0));
        let overflow = ring.len().saturating_sub(MAX_RING_SAMPLES);
        if overflow > 0 {
            ring.drain(..overflow);
        }
    }
}

/// Pull-style source that reads from the shared ring buffer.
struct RingSource {
    ring: Arc<Mutex<VecDeque<f32>>>,
}

impl Iterator for RingSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        Some(self.ring.lock().unwrap().pop_front().unwrap_or(0.0))
    }
}

impl rodio::Source for RingSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        rodio::ChannelCount::new(2).expect("stereo")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        rodio::SampleRate::new(AUDIO_SAMPLE_RATE).expect("44100")
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_game_path_as_positional_argument() {
        let args = Args::try_parse_from(["snowfishemu", "game.app"]).unwrap();

        assert_eq!(args.path, PathBuf::from("game.app"));
        assert!(Args::try_parse_from(["snowfishemu"]).is_err());
    }

    #[test]
    fn parses_screenshot_and_press_schedule() {
        let args = Args::try_parse_from([
            "snowfishemu",
            "game.app",
            "-S",
            "shot.png",
            "--screenshot-frames",
            "200",
            "--press",
            "30:10",
            "--press",
            "65:5",
        ])
        .unwrap();

        assert_eq!(args.screenshot, Some(PathBuf::from("shot.png")));
        assert_eq!(args.screenshot_frames, 200);
        let presses = parse_presses(&args.press).unwrap();
        assert_eq!(presses.len(), 2);
        assert_eq!(presses[0].frame, 30);
        assert_eq!(presses[0].key, 10);
        assert_eq!(presses[1].key, 5);
    }

    #[test]
    #[ignore = "requires the QVGA Three Kingdoms package and its sibling resources (set SF_SANGUO_TD8_APP)"]
    fn three_kingdoms_h_starts_the_first_enemy_wave() {
        let app =
            PathBuf::from(std::env::var_os("SF_SANGUO_TD8_APP").expect("set SF_SANGUO_TD8_APP"));
        let resources = discover_res_containers(&app).unwrap();
        let mut machine = SnowFishMachine::load(std::fs::read(app).unwrap(), &resources).unwrap();
        machine.boot(DEFAULT_INSTRUCTION_LIMIT).unwrap();

        let confirms = [120, 300, 350, 400, 450, 500, 555, 605, 655, 705, 755, 805];
        let mut key_state = [false; 32];
        let keyboard = KeyboardMapper::new(&[]);
        let mut replay_to = |machine: &mut SnowFishMachine, end| {
            while machine.frame_count() < end {
                let frame = machine.frame_count();
                let slots = keyboard.pressed_slots(|key| match key {
                    minifb::Key::X => confirms.contains(&frame),
                    minifb::Key::A => frame == 830,
                    _ => false,
                });
                pump_keys(&slots, machine, None, &[], &mut key_state).unwrap();
                machine.run_frame(DEFAULT_INSTRUCTION_LIMIT).unwrap();
            }
        };
        let enemy_pixels = |frame: &[u32], rows: std::ops::Range<usize>| {
            let width = FB_WIDTH as usize;
            rows.flat_map(|y| &frame[y * width + 98..y * width + 126])
                .filter(|&&pixel| pixel == 0xfff8_9028)
                .count()
        };

        replay_to(&mut machine, 830);
        assert_eq!(enemy_pixels(&machine.frame_pixels(), 109..205), 0);
        replay_to(&mut machine, 875);
        let first_wave = machine.frame_pixels();
        assert!(
            enemy_pixels(&first_wave, 109..155) > 20,
            "enemies leave the gate"
        );
        assert_eq!(enemy_pixels(&first_wave, 170..205), 0);
        replay_to(&mut machine, 930);
        assert!(
            enemy_pixels(&machine.frame_pixels(), 170..205) > 20,
            "enemies advance down the road"
        );
    }

    #[test]
    #[ignore = "requires the QVGA Three Kingdoms package and its sibling resources (set SF_SANGUO_TD8_APP)"]
    fn three_kingdoms_s_opens_the_overview_map() {
        let app =
            PathBuf::from(std::env::var_os("SF_SANGUO_TD8_APP").expect("set SF_SANGUO_TD8_APP"));
        let resources = discover_res_containers(&app).unwrap();
        let changed_pixels = |press_star: bool| {
            let mut machine =
                SnowFishMachine::load(std::fs::read(&app).unwrap(), &resources).unwrap();
            machine.boot(DEFAULT_INSTRUCTION_LIMIT).unwrap();
            let confirms = [120, 300, 350, 400, 450, 500, 555, 605, 655, 705, 755, 805];
            let mut key_state = [false; 32];
            let keyboard = KeyboardMapper::new(&[]);
            let mut replay_to = |machine: &mut SnowFishMachine, end| {
                while machine.frame_count() < end {
                    let frame = machine.frame_count();
                    let slots = keyboard.pressed_slots(|key| match key {
                        minifb::Key::X => confirms.contains(&frame),
                        minifb::Key::S => press_star && frame == 900,
                        _ => false,
                    });
                    pump_keys(&slots, machine, None, &[], &mut key_state).unwrap();
                    machine.run_frame(DEFAULT_INSTRUCTION_LIMIT).unwrap();
                }
            };
            replay_to(&mut machine, 899);
            let before = machine.frame_pixels().to_vec();
            replay_to(&mut machine, 940);
            let after = machine.frame_pixels();
            before.iter().zip(after).filter(|(a, b)| *a != b).count()
        };

        let without_star = changed_pixels(false);
        assert!(
            without_star < 2_000,
            "the battlefield stays in place without input: {without_star} pixels"
        );
        let with_star = changed_pixels(true);
        assert!(
            with_star > 20_000,
            "S opens the overview map: {with_star} pixels"
        );
    }

    #[test]
    fn parses_key_remappings() {
        let args = Args::try_parse_from([
            "snowfishemu",
            "game.app",
            "--remap",
            "enter:space",
            "--remap",
            "up:w",
        ])
        .unwrap();

        assert_eq!(args.remappings.len(), 2);
        assert_eq!(args.remappings[0].to_string(), "enter:space");
    }

    #[test]
    fn rejects_invalid_key_remappings() {
        assert!(
            Args::try_parse_from(["snowfishemu", "game.app", "--remap", "enter:escape"]).is_err()
        );
    }

    #[test]
    fn parses_the_virtual_keypad_flag() {
        let args = Args::try_parse_from(["snowfishemu", "game.app", "--virtual-keypad"]).unwrap();
        assert!(args.virtual_keypad);
        let args = Args::try_parse_from(["snowfishemu", "game.app"]).unwrap();
        assert!(!args.virtual_keypad);
    }

    #[test]
    fn static_frame_updates_the_window_with_the_same_buffer() {
        let scale = 2;
        let width = FB_WIDTH as usize * scale;
        let mut pixels = vec![0; width * FB_HEIGHT as usize * scale];
        let buffer_address = pixels.as_ptr();
        let mut frame = vec![0; FB_WIDTH as usize * FB_HEIGHT as usize];
        frame[0] = 0xf800;
        frame[1] = 0x001f;
        let mut updates = 0;
        let mut window_update = |buffer: &[u32]| {
            assert_eq!(buffer.as_ptr(), buffer_address);
            assert_eq!(&buffer[..4], &[0xf800, 0xf800, 0x001f, 0x001f]);
            assert_eq!(&buffer[width..width + 4], &buffer[..4]);
            updates += 1;
            Ok(())
        };

        present_frame(
            Some(&frame),
            &mut pixels,
            FB_WIDTH as usize,
            FB_HEIGHT as usize,
            scale,
            &mut window_update,
        )
        .unwrap();
        for _ in 0..2 {
            present_frame(
                None,
                &mut pixels,
                FB_WIDTH as usize,
                FB_HEIGHT as usize,
                scale,
                &mut window_update,
            )
            .unwrap();
        }
        assert_eq!(updates, 3);
    }
}
