// libretro API implementation for the SnowFish/SFA emulator.

#![allow(static_mut_refs)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use super::callbacks;
use super::constants::*;
use super::options;
use super::types::*;
use snowfishemu_core::virtual_keypad::{self, KeypadHold, KeypadOrientation, Layout};
use snowfishemu_core::{audio::AUDIO_SAMPLE_RATE, SnowFishMachine};
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr;

const DISPLAY_WIDTH: u32 = 240;
const DISPLAY_HEIGHT: u32 = 320;
/// Fixed portrait display bounds.
const MAX_DISPLAY_WIDTH: u32 = DISPLAY_WIDTH;
const MAX_DISPLAY_HEIGHT: u32 = DISPLAY_HEIGHT;
/// Frontend pacing rate reported through the AV info.
///
/// The rate only decides how often the frontend calls `retro_run`; the
/// guest still advances its own 20 Hz screen tick on every
/// [`PACING_FPS`] / [`GUEST_TICK_RATE`] th call. It must be a rate the
/// frontend can pace on its own: RetroArch derives the automatic swap
/// interval from this value and caps it at 4, so reporting the 20 Hz
/// guest rate made the game run at the display refresh rate. 60 Hz matches
/// the common display refresh rates exactly, and the audio stream always
/// supplies a full batch per call, with silence when no tune is playing.
const PACING_FPS: u32 = 60;
/// Guest screen tick rate: the platform's ~50 ms frame tick.
const GUEST_TICK_RATE: u32 = 20;
/// Stereo frames submitted to the frontend per `retro_run` call.
const PACING_SAMPLES_PER_RUN: usize = (AUDIO_SAMPLE_RATE / PACING_FPS) as usize;
const PERFORMANCE_LEVEL: u32 = 3;
/// Backdrop filling the keypad area below the guest screen.
const KEYPAD_BACKDROP: u32 = 0xFF10_161C;
/// Instruction budget per guest call (boot, event dispatch, frame tick).
/// Guest calls normally return at the stop sentinel long before this; the
/// budget only bounds a runaway guest.
const INSTRUCTION_BUDGET: u64 = 100_000_000;
/// Fixed capacity the frontend allocates for save states. The guest memory
/// map is bounded by the loader constants (at most ~5.25 MiB of regions),
/// comfortably below this bound.
const SAVE_STATE_MAX_SIZE: usize = 8 * 1024 * 1024;

/// Converts frontend frames into guest screen ticks.
///
/// Each `retro_run` call contributes `GUEST_TICK_RATE / PACING_FPS` of a
/// guest tick; the tick runs when the accumulated credit reaches a whole
/// tick. This keeps the guest rate exact at `GUEST_TICK_RATE` ticks per
/// second regardless of how often the frontend paces the core.
struct GuestTickPacer {
    /// Outstanding credit in 1/PACING_FPS frontend-frame units.
    credit: u32,
}

impl GuestTickPacer {
    fn new() -> Self {
        Self { credit: 0 }
    }

    /// Record one frontend frame and return the due guest tick count.
    fn advance(&mut self) -> u32 {
        self.credit += GUEST_TICK_RATE;
        let mut ticks = 0;
        while self.credit >= PACING_FPS {
            self.credit -= PACING_FPS;
            ticks += 1;
        }
        ticks
    }
}

/// Guest key indices driven by the frontends, mirroring the standalone
/// frontend's key map (see the core's `KEY_MAP` for index to device code).
mod keys {
    pub const UP: u8 = 13;
    pub const DOWN: u8 = 14;
    pub const LEFT: u8 = 15;
    pub const RIGHT: u8 = 16;
    pub const OK: u8 = 5;
    pub const SOFT_L: u8 = 10;
    pub const MENU: u8 = 11;
    pub const HASH: u8 = 18;
    pub const STAR: u8 = 20;
    pub const SOFT_R: u8 = 25;
}

/// The guest key indices the libretro input mapping can press, in a fixed
/// order so the pad and keyboard mappings can be merged per index.
const MAPPED_KEYS: [u8; 19] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15, 16, 18, 20, 25,
];

/// Loaded emulator state shared by the libretro entry points.
struct Emulator {
    /// The loaded package bytes; kept for `retro_reset` and as the file
    /// service backing store of a reloaded machine.
    container: Vec<u8>,
    /// The sibling resource containers whose packs back `res`/`.pak` file
    /// opens and the download the guest would otherwise make.
    res_data: Vec<Vec<u8>>,
    machine: SnowFishMachine,
    /// Set when a guest call faulted; the last valid frame keeps being
    /// presented and the guest stops advancing.
    stopped: bool,
    /// Last reported press state per guest key index. The core queues an
    /// event per `set_key` change, so polls must report edges only.
    key_state: [bool; 32],
    /// Guest tick credit accumulated from the frontend pacing rate.
    tick_pacer: GuestTickPacer,
    /// The extracted ZIP tree, kept alive for the session when the content
    /// is a game package: the container bytes and the sibling resource
    /// containers were read out of it.
    _archive_dir: Option<snowfishemu_core::archive_loader::TempDir>,
    /// Reusable XRGB8888 presentation buffer. The same allocation backs
    /// every `video_refresh` call: RetroArch's menu path can read the
    /// frame after `retro_run` returns, so a per-run temporary would
    /// expose freed heap to the frontend.
    last_frame: Vec<u32>,
    /// Whether the virtual phone keypad dock is presented below the screen.
    virtual_keypad: bool,
    /// Keypad button currently held by the frontend pointer.
    keypad: KeypadHold,
    /// Size of the last presented frame: the guest screen alone, or the
    /// screen plus the keypad dock.
    presented_size: (u32, u32),
}

/// Global emulator instance.
static mut EMULATOR: Option<Emulator> = None;

/// Run `body`, turning a panic into `fallback`.
///
/// A panic must never unwind across the C ABI: the frontend is a host process
/// (RetroArch, a mobile app) that would be torn down with us. Swallowing the
/// panic keeps the session recoverable and leaves a log entry behind.
fn guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            let detail = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_owned());
            log::error!("SnowFishEmu libretro entry point panicked: {detail}");
            fallback
        }
    }
}

// ============================================================
// Callback registration
// ============================================================

#[no_mangle]
pub extern "C" fn retro_set_environment(cb: retro_environment_t) {
    callbacks::set_environment(cb);
    // Declare core options as early as possible so the frontend can show them
    // before any content is loaded.
    options::set_core_options();
}

#[no_mangle]
pub extern "C" fn retro_set_video_refresh(cb: retro_video_refresh_t) {
    callbacks::set_video_refresh(cb);
}

#[no_mangle]
pub extern "C" fn retro_set_audio_sample(cb: retro_audio_sample_t) {
    callbacks::set_audio_sample(cb);
}

#[no_mangle]
pub extern "C" fn retro_set_audio_sample_batch(cb: retro_audio_sample_batch_t) {
    callbacks::set_audio_sample_batch(cb);
}

#[no_mangle]
pub extern "C" fn retro_set_input_poll(cb: retro_input_poll_t) {
    callbacks::set_input_poll(cb);
}

#[no_mangle]
pub extern "C" fn retro_set_input_state(cb: retro_input_state_t) {
    callbacks::set_input_state(cb);
}

#[no_mangle]
pub extern "C" fn retro_set_controller_port_device(_port: u32, _device: u32) {
    // The feature-phone keypad is exposed as a single RetroPad.
}

// ============================================================
// Lifecycle
// ============================================================

#[no_mangle]
pub extern "C" fn retro_api_version() -> u32 {
    RETRO_API_VERSION
}

#[no_mangle]
pub extern "C" fn retro_init() {
    guard((), || {
        callbacks::init_log();
        super::logger::init();
        log::info!("SnowFishEmu libretro core initialized");
    })
}

#[no_mangle]
pub extern "C" fn retro_deinit() {
    guard((), || {
        unsafe {
            EMULATOR = None;
        }
        log::info!("SnowFishEmu libretro core deinitialized");
    })
}

#[no_mangle]
pub extern "C" fn retro_get_system_info(info: *mut retro_system_info) {
    guard((), || unsafe {
        (*info) = retro_system_info {
            library_name: c"SnowFishEmu".as_ptr(),
            library_version: concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char,
            valid_extensions: c"app|zip".as_ptr(),
            need_fullpath: true,
            // A .zip is a complete game package: the core extracts it itself
            // and boots the application inside, so RetroArch must hand over
            // the whole archive rather than auto-extracting an inner file.
            block_extract: true,
        };
    })
}

/// Presented frame size: the guest screen alone, or the screen plus the
/// keypad area (dock below in portrait, side rails in landscape) when the
/// virtual keypad is enabled.
fn presented_size(virtual_keypad: bool, orientation: KeypadOrientation) -> (u32, u32) {
    if !virtual_keypad {
        return (DISPLAY_WIDTH, DISPLAY_HEIGHT);
    }
    Layout::with_orientation(DISPLAY_WIDTH, DISPLAY_HEIGHT, orientation).canvas_size()
}

/// Ask the frontend which way its display is oriented.
///
/// Frontends without this private extension return false, leaving the keypad
/// layout on the guest screen aspect ratio.
fn host_keypad_orientation() -> KeypadOrientation {
    let mut landscape: u32 = 0;
    if !callbacks::environment(
        RETRO_ENVIRONMENT_GET_HOST_ORIENTATION,
        &mut landscape as *mut u32 as *mut c_void,
    ) {
        return KeypadOrientation::Auto;
    }
    if landscape != 0 {
        KeypadOrientation::Landscape
    } else {
        KeypadOrientation::Portrait
    }
}

#[no_mangle]
pub extern "C" fn retro_get_system_av_info(info: *mut retro_system_av_info) {
    guard((), || unsafe {
        let virtual_keypad = EMULATOR
            .as_ref()
            .is_some_and(|emulator| emulator.virtual_keypad);
        let orientation = host_keypad_orientation();
        let (width, height) = presented_size(virtual_keypad, orientation);
        let (max_width, max_height) = presented_size(true, orientation);
        (*info) = retro_system_av_info {
            geometry: retro_game_geometry {
                base_width: width,
                base_height: height,
                max_width: max_width.max(MAX_DISPLAY_WIDTH),
                // The keypad can be toggled at runtime, so the maximum
                // already covers the taller/wider keypad canvas.
                max_height: max_height.max(MAX_DISPLAY_HEIGHT),
                aspect_ratio: width as f32 / height as f32,
            },
            timing: retro_system_timing {
                fps: PACING_FPS as f64,
                sample_rate: AUDIO_SAMPLE_RATE as f64,
            },
        };
    })
}

// ============================================================
// Content lifecycle
// ============================================================

#[no_mangle]
pub extern "C" fn retro_load_game(info: *const retro_game_info) -> bool {
    guard(false, || unsafe {
        if info.is_null() {
            return fail(MISSING_CONTENT_PATH);
        }
        let game_info = &*info;
        if game_info.path.is_null() {
            return fail(MISSING_CONTENT_PATH);
        }
        let path = match CStr::from_ptr(game_info.path).to_str() {
            Ok(path) => path,
            Err(error) => {
                return fail(&format!(
                    "SnowFish: the content path is not valid UTF-8 ({error})."
                ));
            }
        };

        // EmulatorJS decompresses the selected archive itself and hands the
        // core the first extracted entry matching core.json's extension
        // list, not the archive. Our per-title packages keep the application
        // first, but a user-made archive may list the resource container
        // first, so prefer the sibling main application then — the same
        // entry the ZIP loader boots for the archive on desktop.
        #[cfg(target_os = "emscripten")]
        let requested = snowfishemu_core::archive_loader::prefer_main_app(PathBuf::from(path));
        #[cfg(not(target_os = "emscripten"))]
        let requested = PathBuf::from(path);

        let pixel_format = retro_pixel_format::RETRO_PIXEL_FORMAT_XRGB8888;
        if !callbacks::environment(
            RETRO_ENVIRONMENT_SET_PIXEL_FORMAT,
            &pixel_format as *const _ as *mut c_void,
        ) {
            return fail("SnowFish: this frontend does not support XRGB8888 video.");
        }

        register_input_descriptors();

        callbacks::environment(
            RETRO_ENVIRONMENT_SET_PERFORMANCE_LEVEL,
            &PERFORMANCE_LEVEL as *const _ as *mut c_void,
        );

        let load_result = snowfishemu_core::archive_loader::resolve_content(&requested)
            .map_err(anyhow::Error::from)
            .and_then(|(archive_dir, content)| {
                load_machine(&content).map(|loaded| (loaded, archive_dir))
            });

        match load_result {
            Ok(((container, res_data, machine), archive_dir)) => {
                log::info!("Game loaded: {}", requested.display());
                EMULATOR = Some(Emulator {
                    container,
                    res_data,
                    machine,
                    stopped: false,
                    key_state: [false; 32],
                    tick_pacer: GuestTickPacer::new(),
                    _archive_dir: archive_dir,
                    last_frame: Vec::new(),
                    virtual_keypad: false,
                    keypad: KeypadHold::new(),
                    presented_size: (DISPLAY_WIDTH, DISPLAY_HEIGHT),
                });
                if let Some(emulator) = EMULATOR.as_mut() {
                    apply_core_options(emulator);
                    register_memory_maps(emulator);
                }
                true
            }
            Err(error) => fail(&format!(
                "SnowFish: failed to load this game.\n{error:#}\n\nSupported content: a .app application file or a .zip game package."
            )),
        }
    })
}

const MISSING_CONTENT_PATH: &str =
    "The frontend passed no content path; this core loads content from a file path only.";

/// Report a load failure to both the log and the frontend's on-screen message.
fn fail(message: &str) -> bool {
    log::error!("{message}");
    callbacks::show_message(message, 240);
    false
}

/// Reads the package and boots the guest.
///
/// Returns the kept container and resource bytes together with the machine:
/// the container stays in the core so `retro_reset` can rebuild a machine
/// without a new content load.
fn load_machine(path: &Path) -> anyhow::Result<(Vec<u8>, Vec<Vec<u8>>, SnowFishMachine)> {
    let container = std::fs::read(path)
        .map_err(|error| anyhow::anyhow!("cannot read {}: {error}", path.display()))?;
    let res_data: Vec<Vec<u8>> = find_res_files(path)
        .into_iter()
        .filter_map(|res_path| match std::fs::read(&res_path) {
            Ok(data) => {
                log::info!("Serving sibling resource file {}", res_path.display());
                Some(data)
            }
            Err(error) => {
                log::warn!("Ignoring resource file {}: {error}", res_path.display());
                None
            }
        })
        .collect();
    let machine = rebuild_machine(&container, &res_data)?;
    Ok((container, res_data, machine))
}

/// Builds a freshly booted machine from the kept package bytes.
fn rebuild_machine(container: &[u8], res_data: &[Vec<u8>]) -> anyhow::Result<SnowFishMachine> {
    let mut machine = SnowFishMachine::load(container.to_vec(), res_data)
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    machine
        .boot(INSTRUCTION_BUDGET)
        .map_err(|error| anyhow::anyhow!("boot failed: {error:#}"))?;
    Ok(machine)
}

/// Locates the sibling resource containers that back `res`/`.pak` file
/// opens.
///
/// A libretro frontend only provides the content path, so the lookup
/// follows the shared discovery rule in `snowfishemu_core::res`: an exact
/// `<content-stem>.pak`/`<content-stem>.res` sibling wins, else every
/// sibling whose name mentions `.pak` or `res` is served. A title may ship
/// more than one container (each carries its own pack), so every match is
/// served rather than only an unambiguous one.
fn find_res_files(content_path: &Path) -> Vec<PathBuf> {
    let Some(dir) = content_path.parent() else {
        return Vec::new();
    };
    let stem = content_path.file_stem().and_then(|s| s.to_str());
    let content_name = content_path.file_name().and_then(|s| s.to_str());
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    let names: Vec<String> = entries
        .iter()
        .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
        .map(String::from)
        .collect();
    snowfishemu_core::res::sibling_res_candidates(stem, content_name.unwrap_or_default(), names)
        .into_iter()
        .map(|name| dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

#[no_mangle]
pub extern "C" fn retro_load_game_special(
    _type: u32,
    _info: *const retro_game_info,
    _num: usize,
) -> bool {
    false
}

#[no_mangle]
pub extern "C" fn retro_unload_game() {
    guard((), || {
        unsafe {
            EMULATOR = None;
        }
        log::info!("Game unloaded");
    })
}

#[no_mangle]
pub extern "C" fn retro_run() {
    guard((), || unsafe {
        let Some(emulator) = EMULATOR.as_mut() else {
            log::warn!("retro_run called before loading a game");
            return;
        };

        if options::core_options_changed() {
            apply_core_options(emulator);
        }

        callbacks::input_poll();
        let orientation = host_keypad_orientation();
        update_pointer(emulator, orientation);
        update_phone_keys(emulator);

        if !emulator.stopped {
            for _ in 0..emulator.tick_pacer.advance() {
                if let Err(error) = emulator.machine.run_frame(INSTRUCTION_BUDGET) {
                    log::warn!("guest frame stopped: {error:#}");
                    emulator.stopped = true;
                    break;
                }
            }
        }

        // Toggling the keypad or rotating the host changes the presented
        // frame size; tell the frontend so it resizes instead of stretching
        // the old viewport.
        let (presented_width, presented_height) =
            presented_size(emulator.virtual_keypad, orientation);
        if (presented_width, presented_height) != emulator.presented_size {
            notify_display_geometry(presented_width, presented_height, orientation);
            emulator.presented_size = (presented_width, presented_height);
        }

        // Present the last valid guest framebuffer even after a stop. The
        // surface is a fixed 240x320 RGB565 window converted to XRGB8888,
        // hosted inside the keypad canvas when the keypad is enabled. The
        // buffer is reused across runs so the pointer handed to the frontend
        // stays valid after this call returns.
        emulator.last_frame.clear();
        let guest = emulator.machine.frame_pixels();
        if emulator.virtual_keypad {
            emulator.last_frame.resize(
                (presented_width * presented_height) as usize,
                KEYPAD_BACKDROP,
            );
            let layout = Layout::with_orientation(DISPLAY_WIDTH, DISPLAY_HEIGHT, orientation);
            let guest_x = layout.guest_x() as usize;
            let guest_y = layout.guest_y() as usize;
            for row in 0..DISPLAY_HEIGHT as usize {
                let src = row * DISPLAY_WIDTH as usize;
                let dst = (row + guest_y) * presented_width as usize + guest_x;
                emulator.last_frame[dst..dst + DISPLAY_WIDTH as usize]
                    .copy_from_slice(&guest[src..src + DISPLAY_WIDTH as usize]);
            }
            virtual_keypad::draw_with_orientation(
                &mut emulator.last_frame,
                presented_width,
                presented_height,
                DISPLAY_WIDTH,
                DISPLAY_HEIGHT,
                orientation,
                emulator.keypad.held(),
            );
        } else {
            emulator.last_frame.extend(guest);
        }
        let pixels = &emulator.last_frame;
        callbacks::video_refresh(
            pixels.as_ptr() as *const c_void,
            presented_width,
            presented_height,
            (presented_width * 4) as usize,
        );

        // Keep the sample flow at exactly the reported pacing rate: the
        // frontend paces the core by audio sync, so a quiet guest must
        // still submit the full pacing batch or the frontend would fall
        // back to display-rate pacing and the game would run too fast.
        // The music engine's samples ride on top of that flow; a batch
        // shorter than the pacing count is silence-padded.
        let mut samples = emulator.machine.take_audio_samples(PACING_SAMPLES_PER_RUN);
        samples.resize(PACING_SAMPLES_PER_RUN * 2, 0);
        callbacks::audio_sample_batch(samples.as_ptr(), PACING_SAMPLES_PER_RUN);
    })
}

fn input_descriptors() -> [retro_input_descriptor; 12] {
    [
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_UP,
            description: c"D-Pad Up".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_DOWN,
            description: c"D-Pad Down".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_LEFT,
            description: c"D-Pad Left".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_RIGHT,
            description: c"D-Pad Right".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_A,
            description: c"Left Soft Key".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_B,
            description: c"Right Soft Key".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_X,
            description: c"Phone * Key".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_Y,
            description: c"Phone # Key".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_L,
            description: c"Menu".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_JOYPAD,
            index: 0,
            id: RETRO_DEVICE_ID_JOYPAD_L3,
            description: c"Number Layer (hold)".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: RETRO_DEVICE_POINTER,
            index: 0,
            id: RETRO_DEVICE_ID_POINTER_PRESSED,
            description: c"Touch / Virtual Keypad".as_ptr(),
        },
        retro_input_descriptor {
            port: 0,
            device: 0,
            index: 0,
            id: 0,
            description: ptr::null(),
        },
    ]
}

fn register_input_descriptors() {
    let descriptors = input_descriptors();
    callbacks::environment(
        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS,
        descriptors.as_ptr() as *mut c_void,
    );
}

fn register_memory_maps(emulator: &mut Emulator) {
    let spans = emulator.machine.mem.region_spans();
    let mut descriptors: Vec<retro_memory_descriptor> = Vec::with_capacity(spans.len() + 1);
    for (base, len) in spans {
        let Some(ptr) = emulator.machine.mem.region_pointer(base) else {
            continue;
        };
        descriptors.push(retro_memory_descriptor {
            flags: 0,
            ptr: ptr.cast(),
            offset: 0,
            start: base as usize,
            select: 0,
            disconnect: 0,
            len,
            addrspace: c"SnowFish".as_ptr(),
        });
    }
    descriptors.push(retro_memory_descriptor {
        flags: 0,
        ptr: ptr::null_mut(),
        offset: 0,
        start: 0,
        select: 0,
        disconnect: 0,
        len: 0,
        addrspace: ptr::null(),
    });

    let map = retro_memory_map {
        descriptors: descriptors.as_ptr(),
        num_descriptors: descriptors.len() as u32,
    };
    if callbacks::environment(
        RETRO_ENVIRONMENT_SET_MEMORY_MAPS,
        &map as *const _ as *mut c_void,
    ) {
        log::info!("Registered guest memory descriptors");
    } else {
        log::warn!("Frontend did not accept guest memory descriptors");
    }
}

/// Report a changed presented geometry so the frontend resizes instead of
/// stretching the previous viewport.
fn notify_display_geometry(width: u32, height: u32, orientation: KeypadOrientation) {
    let geometry = retro_game_geometry {
        base_width: width,
        base_height: height,
        max_width: MAX_DISPLAY_WIDTH.max(width),
        max_height: presented_size(true, orientation).1.max(MAX_DISPLAY_HEIGHT),
        aspect_ratio: width as f32 / height as f32,
    };
    if callbacks::environment(
        RETRO_ENVIRONMENT_SET_GEOMETRY,
        &geometry as *const _ as *mut c_void,
    ) {
        log::info!("Frontend accepted display geometry {width}x{height}");
    } else {
        log::warn!("Frontend did not accept display geometry {width}x{height}");
    }
}

/// Apply the frontend core option selections.
///
/// Only the debug logging selection and the virtual keypad toggle are
/// process/presentation state; the guest itself is unaffected.
fn apply_core_options(emulator: &mut Emulator) {
    let options = options::read_core_options(options::get_core_option);
    emulator.virtual_keypad = options.virtual_keypad;
    if !emulator.virtual_keypad {
        emulator.keypad.clear();
    }
    super::logger::set_debug_logging(options.debug_logging);
    log::info!(
        "Core options applied: debug_logging={} virtual_keypad={}",
        options.debug_logging,
        options.virtual_keypad
    );
}

/// Map a RetroArch pointer coordinate (-0x7fff..0x7fff) onto a canvas axis.
fn pointer_to_canvas(value: i16, size: u32) -> i32 {
    let numerator = i32::from(value).saturating_add(0x7fff) as i64 * size as i64 + 0x7fff;
    (numerator / 0xFFFF).clamp(0, size.saturating_sub(1) as i64) as i32
}

/// Resolve a frontend pointer sample to the keypad button under it.
///
/// The pointer arrives in the presented canvas space, so the keypad area is
/// hit in the same coordinates it is drawn in.
fn pointer_key(
    virtual_keypad: bool,
    x: i16,
    y: i16,
    pressed: bool,
    orientation: KeypadOrientation,
) -> Option<u8> {
    if !virtual_keypad || !pressed {
        return None;
    }
    let (canvas_width, canvas_height) = presented_size(true, orientation);
    let canvas_x = pointer_to_canvas(x, canvas_width);
    let canvas_y = pointer_to_canvas(y, canvas_height);
    Layout::with_orientation(DISPLAY_WIDTH, DISPLAY_HEIGHT, orientation)
        .button_at(canvas_x, canvas_y)
        .map(|button| button.key)
}

/// Resolve a pointer sample into the keypad key and guest touch point.
///
/// The keypad area (dock below or side rails around the guest screen) drives
/// the virtual keypad; the guest screen area drives the guest's pen events. A
/// single pointer can only hold one of them at a time.
fn pointer_target(
    virtual_keypad: bool,
    x: i16,
    y: i16,
    pressed: bool,
    orientation: KeypadOrientation,
) -> (Option<u8>, Option<(u16, u16)>) {
    let keypad = virtual_keypad
        .then(|| pointer_key(true, x, y, pressed, orientation))
        .flatten();
    if !pressed {
        return (keypad, None);
    }
    let layout = Layout::with_orientation(DISPLAY_WIDTH, DISPLAY_HEIGHT, orientation);
    let (canvas_width, canvas_height) = presented_size(virtual_keypad, orientation);
    let canvas_x = pointer_to_canvas(x, canvas_width);
    let canvas_y = pointer_to_canvas(y, canvas_height);
    if virtual_keypad && layout.in_keypad_area(canvas_x, canvas_y) {
        return (keypad, None);
    }
    let (guest_x, guest_y) = if virtual_keypad {
        (layout.guest_x(), layout.guest_y())
    } else {
        (0, 0)
    };
    let px = (canvas_x - guest_x).clamp(0, DISPLAY_WIDTH as i32 - 1) as u16;
    let py = (canvas_y - guest_y).clamp(0, DISPLAY_HEIGHT as i32 - 1) as u16;
    (keypad, Some((px, py)))
}

/// Poll the frontend pointer (mouse or touchscreen) into the keypad hold
/// and guest touch state.
fn update_pointer(emulator: &mut Emulator, orientation: KeypadOrientation) {
    let read = |id: u32| callbacks::input_state(0, RETRO_DEVICE_POINTER, 0, id);
    let (held, touch) = pointer_target(
        emulator.virtual_keypad,
        read(RETRO_DEVICE_ID_POINTER_X),
        read(RETRO_DEVICE_ID_POINTER_Y),
        read(RETRO_DEVICE_ID_POINTER_PRESSED) != 0,
        orientation,
    );
    emulator.keypad.set(held);
    emulator.machine.set_touch(touch);
}

/// Analog stick deflection (of the 0x7fff full range) required before a
/// direction counts, matching the standalone gamepad mapper's 0.5 deadzone.
const ANALOG_DEADZONE: i16 = 0x4000;

/// Map RetroPad buttons and analog sticks onto guest key states.
///
/// Returns one entry per mapped guest key (in [`MAPPED_KEYS`] order) so
/// every key is written each poll and releases propagate. Pure so the shared
/// RetroPad layout can be unit-tested without a frontend; kept in lockstep
/// with the standalone gamepad mapping.
///
/// The base layout is: D-pad and sticks move, A (South) is the left soft
/// key, B (East) the right soft key, X (North) `*`, Y (West) `#`, and L
/// opens Menu. Start is unused in the base layer because OK shares its guest
/// slot with digit 6. Holding L3 suppresses the base layout and engages the
/// number layer: directions type 1-4, A/B/X/Y type 5-8 (B is the shared
/// OK/6 slot), Start types 9, and L types 0. L3 alone sends nothing. R,
/// Select, L2, R2 and R3 are unused.
fn retro_pad_key_states(
    is_pressed: impl Fn(u32) -> bool,
    analog: impl Fn(u32, u32) -> i16,
) -> Vec<(u8, bool)> {
    // libretro analog axes report +Y downwards; the guest D-pad does not.
    let stick_up = analog(RETRO_DEVICE_INDEX_ANALOG_LEFT, RETRO_DEVICE_ID_ANALOG_Y)
        < -ANALOG_DEADZONE
        || analog(RETRO_DEVICE_INDEX_ANALOG_RIGHT, RETRO_DEVICE_ID_ANALOG_Y) < -ANALOG_DEADZONE;
    let stick_down = analog(RETRO_DEVICE_INDEX_ANALOG_LEFT, RETRO_DEVICE_ID_ANALOG_Y)
        > ANALOG_DEADZONE
        || analog(RETRO_DEVICE_INDEX_ANALOG_RIGHT, RETRO_DEVICE_ID_ANALOG_Y) > ANALOG_DEADZONE;
    let stick_left = analog(RETRO_DEVICE_INDEX_ANALOG_LEFT, RETRO_DEVICE_ID_ANALOG_X)
        < -ANALOG_DEADZONE
        || analog(RETRO_DEVICE_INDEX_ANALOG_RIGHT, RETRO_DEVICE_ID_ANALOG_X) < -ANALOG_DEADZONE;
    let stick_right = analog(RETRO_DEVICE_INDEX_ANALOG_LEFT, RETRO_DEVICE_ID_ANALOG_X)
        > ANALOG_DEADZONE
        || analog(RETRO_DEVICE_INDEX_ANALOG_RIGHT, RETRO_DEVICE_ID_ANALOG_X) > ANALOG_DEADZONE;

    let up = is_pressed(RETRO_DEVICE_ID_JOYPAD_UP) || stick_up;
    let down = is_pressed(RETRO_DEVICE_ID_JOYPAD_DOWN) || stick_down;
    let left = is_pressed(RETRO_DEVICE_ID_JOYPAD_LEFT) || stick_left;
    let right = is_pressed(RETRO_DEVICE_ID_JOYPAD_RIGHT) || stick_right;
    let number_layer = is_pressed(RETRO_DEVICE_ID_JOYPAD_L3);

    MAPPED_KEYS
        .iter()
        .map(|&index| {
            let pressed = if number_layer {
                match index {
                    0 => up,
                    1 => down,
                    2 => left,
                    3 => right,
                    4 => is_pressed(RETRO_DEVICE_ID_JOYPAD_A),
                    keys::OK => is_pressed(RETRO_DEVICE_ID_JOYPAD_B),
                    6 => is_pressed(RETRO_DEVICE_ID_JOYPAD_X),
                    7 => is_pressed(RETRO_DEVICE_ID_JOYPAD_Y),
                    8 => is_pressed(RETRO_DEVICE_ID_JOYPAD_START),
                    9 => is_pressed(RETRO_DEVICE_ID_JOYPAD_L),
                    _ => false,
                }
            } else {
                match index {
                    keys::UP => up,
                    keys::DOWN => down,
                    keys::LEFT => left,
                    keys::RIGHT => right,
                    keys::SOFT_L => is_pressed(RETRO_DEVICE_ID_JOYPAD_A),
                    keys::SOFT_R => is_pressed(RETRO_DEVICE_ID_JOYPAD_B),
                    keys::STAR => is_pressed(RETRO_DEVICE_ID_JOYPAD_X),
                    keys::HASH => is_pressed(RETRO_DEVICE_ID_JOYPAD_Y),
                    keys::MENU => is_pressed(RETRO_DEVICE_ID_JOYPAD_L),
                    _ => false,
                }
            };
            (index, pressed)
        })
        .collect()
}

/// Map polled keyboard keys onto guest key states.
///
/// The layout mirrors the standalone frontend's key map one-to-one so the
/// same physical keys drive the same guest keys in both frontends: arrows
/// move, X/Z are the soft keys, S is `*`, A is `#`, Q is Menu, and digits
/// 1-9/0 drive the numeric keypad. OK shares its guest slot with digit 6,
/// so `6` is the single entry for both; Enter, W and RShift are unused.
fn keyboard_key_states(is_pressed: impl Fn(u32) -> bool) -> Vec<(u8, bool)> {
    let digit = |d: u32| is_pressed(RETROK_0 + d);
    MAPPED_KEYS
        .iter()
        .map(|&index| {
            let pressed = match index {
                0 => digit(1),
                1 => digit(2),
                2 => digit(3),
                3 => digit(4),
                4 => digit(5),
                keys::OK => digit(6),
                6 => digit(7),
                7 => digit(8),
                8 => digit(9),
                9 => digit(0),
                keys::SOFT_L => is_pressed(RETROK_x),
                keys::SOFT_R => is_pressed(RETROK_z),
                keys::MENU => is_pressed(RETROK_q),
                keys::HASH => is_pressed(RETROK_a),
                keys::STAR => is_pressed(RETROK_s),
                keys::UP => is_pressed(RETROK_UP),
                keys::DOWN => is_pressed(RETROK_DOWN),
                keys::LEFT => is_pressed(RETROK_LEFT),
                keys::RIGHT => is_pressed(RETROK_RIGHT),
                _ => false,
            };
            (index, pressed)
        })
        .collect()
}

/// Merge per-source key states into one per-index state.
///
/// Sources are OR-combined (a plain union: every device can hold a guest key
/// independently), and the optional keypad hold is ORed in last so a dock
/// press survives a simultaneous release on the pad or keyboard. The `seen`
/// map marks which indices this poll can report on, so only those produce
/// edge events.
fn merge_key_states(
    sources: impl IntoIterator<Item = (u8, bool)>,
    keypad: Option<u8>,
) -> ([bool; 32], [bool; 32]) {
    let mut pressed = [false; 32];
    let mut seen = [false; 32];
    for (index, down) in sources {
        pressed[index as usize] |= down;
        seen[index as usize] = true;
    }
    if let Some(key) = keypad {
        pressed[key as usize] = true;
        seen[key as usize] = true;
    }
    (pressed, seen)
}

/// Map RetroPad buttons and the keyboard to guest key indices.
///
/// Keyboard and pad combine as a logical OR per key, matching the standalone
/// frontend's keyboard-plus-gamepad behavior. Only edges reach the core: the
/// machine queues an event per press/release change, so repeating an
/// unchanged state every poll would flood the event queue.
fn update_phone_keys(emulator: &mut Emulator) {
    let joypad = |id: u32| callbacks::input_state(0, RETRO_DEVICE_JOYPAD, 0, id) != 0;
    let analog = |index: u32, id: u32| callbacks::input_state(0, RETRO_DEVICE_ANALOG, index, id);
    let pad = retro_pad_key_states(joypad, analog);
    let keyboard =
        keyboard_key_states(|key| callbacks::input_state(0, RETRO_DEVICE_KEYBOARD, 0, key) != 0);

    let (pressed_now, seen) =
        merge_key_states(pad.into_iter().chain(keyboard), emulator.keypad.held());
    for index in 0..32usize {
        if !seen[index] || pressed_now[index] == emulator.key_state[index] {
            continue;
        }
        let key = index as u8;
        if let Err(error) = emulator.machine.set_phone_key(key, pressed_now[index]) {
            log::warn!("key {key} rejected: {error}");
        }
        emulator.key_state[index] = pressed_now[index];
    }
}

#[no_mangle]
pub extern "C" fn retro_reset() {
    guard((), || unsafe {
        let Some(emulator) = EMULATOR.as_mut() else {
            log::warn!("retro_reset called before loading a game");
            return;
        };
        match rebuild_machine(&emulator.container, &emulator.res_data) {
            Ok(fresh) => {
                // Restore the fresh boot state into the current machine's
                // allocations (same package, same region layout): guest
                // memory pointers registered with the frontend stay valid
                // across the reset.
                let blob = fresh.serialize();
                if let Err(error) = emulator.machine.deserialize(&blob) {
                    log::error!("Failed to reset game: {error}");
                    return;
                }
                emulator.stopped = false;
                emulator.key_state = [false; 32];
                emulator.tick_pacer = GuestTickPacer::new();
                apply_core_options(emulator);
                log::info!("Game reset");
            }
            Err(error) => log::error!("Failed to reset game: {error:#}"),
        }
    })
}

#[no_mangle]
pub extern "C" fn retro_get_region() -> u32 {
    RETRO_REGION_NTSC
}

// ============================================================
// Save states
// ============================================================
//
// The core produces a versioned, content-checked blob (see the core's save
// module); the fixed-size buffer below is the frontend's allocation target.

#[no_mangle]
pub extern "C" fn retro_serialize_size() -> usize {
    guard(0, || unsafe {
        if EMULATOR.is_none() {
            0
        } else {
            SAVE_STATE_MAX_SIZE
        }
    })
}

#[no_mangle]
pub extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    guard(false, || unsafe {
        let Some(emulator) = EMULATOR.as_ref() else {
            return false;
        };
        if data.is_null() {
            return false;
        }
        let blob = emulator.machine.serialize();
        if blob.len() > size {
            log::error!(
                "Save state needs {} bytes but the frontend buffer holds {size}",
                blob.len()
            );
            return false;
        }
        let buffer = std::slice::from_raw_parts_mut(data as *mut u8, size);
        buffer[..blob.len()].copy_from_slice(&blob);
        buffer[blob.len()..].fill(0);
        true
    })
}

#[no_mangle]
pub extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    guard(false, || unsafe {
        let Some(emulator) = EMULATOR.as_mut() else {
            return false;
        };
        if data.is_null() || size == 0 {
            return false;
        }
        let buffer = std::slice::from_raw_parts(data as *const u8, size);
        match emulator.machine.deserialize(buffer) {
            Ok(()) => {
                emulator.stopped = false;
                // apply_core_options re-applies the logging selection, which
                // the save-state codec does not carry.
                apply_core_options(emulator);
                log::info!("Game state restored");
                true
            }
            Err(error) => {
                log::error!("Failed to restore game state: {error}");
                false
            }
        }
    })
}

// ============================================================
// Optional API stubs required for frontend symbol resolution
// ============================================================

#[no_mangle]
pub extern "C" fn retro_cheat_reset() {
    // Cheats are not supported.
}

#[no_mangle]
pub extern "C" fn retro_cheat_set(_index: u32, _enabled: bool, _code: *const c_char) {
    // Cheats are not supported.
}

#[no_mangle]
pub extern "C" fn retro_get_memory_data(_id: u32) -> *mut c_void {
    // This platform has no SRAM/VRAM abstraction; guest memory is exposed
    // through the registered memory maps instead.
    ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn retro_get_memory_size(_id: u32) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use snowfishemu_core::SAVE_STATE_FORMAT;
    use std::ffi::CString;
    use std::sync::Mutex;

    /// Maps a digit (0-9) onto its guest key index: digits 1-9 are indices
    /// 0-8 and digit 0 is index 9.
    fn digit_index(digit: u32) -> u8 {
        if digit == 0 {
            9
        } else {
            (digit - 1) as u8
        }
    }

    /// Captured video frame: width, height, pitch, and raw XRGB8888 bytes.
    type VideoFrame = (u32, u32, usize, Vec<u8>);

    static LAST_VIDEO: Mutex<Option<VideoFrame>> = Mutex::new(None);
    static AUDIO_FRAMES: Mutex<usize> = Mutex::new(0);
    static INPUT: Mutex<Option<(u32, u32)>> = Mutex::new(None);
    /// Geometry passed to the last RETRO_ENVIRONMENT_SET_GEOMETRY call.
    static LAST_GEOMETRY: Mutex<Option<(u32, u32)>> = Mutex::new(None);
    /// Serializes lifecycle tests: the libretro core is a process-wide
    /// singleton, so concurrent content loads would clobber each other.
    static CONTENT_LOCK: Mutex<()> = Mutex::new(());
    /// Raw pointer most recently handed to the test video callback, for the
    /// frame-buffer stability assertions.
    static LAST_VIDEO_PTR: Mutex<Option<usize>> = Mutex::new(None);

    unsafe extern "C" fn test_environment(cmd: u32, data: *mut c_void) -> bool {
        match cmd {
            RETRO_ENVIRONMENT_SET_GEOMETRY => {
                let geometry = &*(data as *const retro_game_geometry);
                *LAST_GEOMETRY.lock().unwrap() = Some((geometry.base_width, geometry.base_height));
                true
            }
            RETRO_ENVIRONMENT_SET_PIXEL_FORMAT
            | RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS
            | RETRO_ENVIRONMENT_SET_PERFORMANCE_LEVEL
            | RETRO_ENVIRONMENT_SET_MEMORY_MAPS
            | RETRO_ENVIRONMENT_SET_VARIABLES => true,
            _ => false,
        }
    }

    unsafe extern "C" fn test_video_refresh(
        data: *const c_void,
        width: u32,
        height: u32,
        pitch: usize,
    ) {
        let bytes = if data.is_null() {
            Vec::new()
        } else {
            let len = pitch
                .saturating_mul(height as usize)
                .min(DISPLAY_WIDTH as usize * DISPLAY_HEIGHT as usize * 4);
            std::slice::from_raw_parts(data as *const u8, len).to_vec()
        };
        *LAST_VIDEO.lock().unwrap() = Some((width, height, pitch, bytes));
        *LAST_VIDEO_PTR.lock().unwrap() = Some(data as usize);
    }

    unsafe extern "C" fn test_input_poll() {}

    unsafe extern "C" fn test_input_state(port: u32, device: u32, index: u32, id: u32) -> i16 {
        i16::from(port == 0 && index == 0 && *INPUT.lock().unwrap() == Some((device, id)))
    }

    unsafe extern "C" fn test_audio_batch(data: *const i16, frames: usize) -> usize {
        assert!(!data.is_null());
        *AUDIO_FRAMES.lock().unwrap() += frames;
        frames
    }

    #[test]
    fn system_info_reports_metadata_and_app_extensions() {
        let mut info = std::mem::MaybeUninit::<retro_system_info>::zeroed();
        retro_get_system_info(info.as_mut_ptr());
        let info = unsafe { info.assume_init() };
        assert_eq!(
            unsafe { CStr::from_ptr(info.library_name) }
                .to_str()
                .unwrap(),
            "SnowFishEmu"
        );
        assert_eq!(
            unsafe { CStr::from_ptr(info.valid_extensions) }
                .to_str()
                .unwrap(),
            "app|zip"
        );
        assert_eq!(
            unsafe { CStr::from_ptr(info.library_version) }
                .to_str()
                .unwrap(),
            env!("CARGO_PKG_VERSION")
        );
        assert!(info.need_fullpath);
        // The core extracts ZIP game packages itself and boots the
        // application inside, so the frontend hands over the whole archive.
        assert!(info.block_extract);
    }

    #[test]
    fn av_info_defaults_to_the_portrait_display_without_content() {
        let mut av = std::mem::MaybeUninit::<retro_system_av_info>::zeroed();
        retro_get_system_av_info(av.as_mut_ptr());
        let av = unsafe { av.assume_init() };
        assert_eq!(av.geometry.base_width, DISPLAY_WIDTH);
        assert_eq!(av.geometry.base_height, DISPLAY_HEIGHT);
        assert_eq!(av.geometry.max_width, MAX_DISPLAY_WIDTH);
        // The maximum always covers the taller canvas the keypad docks into,
        // because the option can be toggled while content is running.
        assert_eq!(
            av.geometry.max_height,
            presented_size(true, KeypadOrientation::Auto).1
        );
        assert!(
            (av.geometry.aspect_ratio - DISPLAY_WIDTH as f32 / DISPLAY_HEIGHT as f32).abs() < 1e-6
        );
        assert_eq!(av.timing.fps, PACING_FPS as f64);
        assert_eq!(av.timing.sample_rate, AUDIO_SAMPLE_RATE as f64);
    }

    #[test]
    fn presented_height_adds_the_keypad_dock_only_when_enabled() {
        assert_eq!(
            presented_size(false, KeypadOrientation::Auto).1,
            DISPLAY_HEIGHT
        );
        assert_eq!(
            presented_size(true, KeypadOrientation::Auto).1,
            Layout::canvas_height(DISPLAY_WIDTH, DISPLAY_HEIGHT)
        );
        assert!(presented_size(true, KeypadOrientation::Auto).1 > DISPLAY_HEIGHT);
    }

    /// The guest must advance its 20 Hz screen tick on every third frontend
    /// frame while the core reports a 60 Hz pacing rate the frontend can
    /// actually pace.
    #[test]
    fn pacer_advances_guest_ticks_at_the_guest_tick_rate() {
        let mut pacer = GuestTickPacer::new();
        let pattern: Vec<u32> = (0..9).map(|_| pacer.advance()).collect();
        assert_eq!(pattern, [0, 0, 1, 0, 0, 1, 0, 0, 1]);

        let mut pacer = GuestTickPacer::new();
        let ticks: u32 = (0..60).map(|_| pacer.advance()).sum();
        assert_eq!(ticks, 20);
    }

    fn pressed_keys(states: Vec<(u8, bool)>) -> Vec<u8> {
        states
            .into_iter()
            .filter_map(|(key, down)| down.then_some(key))
            .collect()
    }

    fn pad_keys(button: u32, layer: bool) -> Vec<u8> {
        pressed_keys(retro_pad_key_states(
            |id| id == button || (layer && id == RETRO_DEVICE_ID_JOYPAD_L3),
            |_, _| 0,
        ))
    }

    #[test]
    fn input_descriptors_cover_retropad_mapping() {
        let descriptors = input_descriptors();
        let ids: Vec<u32> = descriptors[..10]
            .iter()
            .map(|descriptor| descriptor.id)
            .collect();
        assert_eq!(
            ids,
            [
                RETRO_DEVICE_ID_JOYPAD_UP,
                RETRO_DEVICE_ID_JOYPAD_DOWN,
                RETRO_DEVICE_ID_JOYPAD_LEFT,
                RETRO_DEVICE_ID_JOYPAD_RIGHT,
                RETRO_DEVICE_ID_JOYPAD_A,
                RETRO_DEVICE_ID_JOYPAD_B,
                RETRO_DEVICE_ID_JOYPAD_X,
                RETRO_DEVICE_ID_JOYPAD_Y,
                RETRO_DEVICE_ID_JOYPAD_L,
                RETRO_DEVICE_ID_JOYPAD_L3,
            ]
        );
        let labels: Vec<&str> = descriptors[..10]
            .iter()
            .map(|descriptor| {
                assert_eq!(descriptor.device, RETRO_DEVICE_JOYPAD);
                assert!(!descriptor.description.is_null());
                unsafe { CStr::from_ptr(descriptor.description) }
                    .to_str()
                    .unwrap()
            })
            .collect();
        assert_eq!(
            labels,
            [
                "D-Pad Up",
                "D-Pad Down",
                "D-Pad Left",
                "D-Pad Right",
                "Left Soft Key",
                "Right Soft Key",
                "Phone * Key",
                "Phone # Key",
                "Menu",
                "Number Layer (hold)",
            ]
        );
        assert_eq!(descriptors[10].device, RETRO_DEVICE_POINTER);
        assert_eq!(descriptors[10].id, RETRO_DEVICE_ID_POINTER_PRESSED);
        assert_eq!(
            // SAFETY: non-terminator descriptor points at a literal.
            unsafe { CStr::from_ptr(descriptors[10].description) }
                .to_str()
                .unwrap(),
            "Touch / Virtual Keypad"
        );
        assert!(descriptors[11].description.is_null());
    }

    #[test]
    fn retro_pad_mapping_matches_the_shared_layout() {
        for (button, guest) in [
            (RETRO_DEVICE_ID_JOYPAD_UP, keys::UP),
            (RETRO_DEVICE_ID_JOYPAD_DOWN, keys::DOWN),
            (RETRO_DEVICE_ID_JOYPAD_LEFT, keys::LEFT),
            (RETRO_DEVICE_ID_JOYPAD_RIGHT, keys::RIGHT),
            (RETRO_DEVICE_ID_JOYPAD_A, keys::SOFT_L),
            (RETRO_DEVICE_ID_JOYPAD_B, keys::SOFT_R),
            (RETRO_DEVICE_ID_JOYPAD_X, keys::STAR),
            (RETRO_DEVICE_ID_JOYPAD_Y, keys::HASH),
            (RETRO_DEVICE_ID_JOYPAD_L, keys::MENU),
        ] {
            assert_eq!(pad_keys(button, false), [guest], "button {button}");
        }
        for button in [
            RETRO_DEVICE_ID_JOYPAD_START,
            RETRO_DEVICE_ID_JOYPAD_SELECT,
            RETRO_DEVICE_ID_JOYPAD_R,
            RETRO_DEVICE_ID_JOYPAD_L2,
            RETRO_DEVICE_ID_JOYPAD_R2,
            RETRO_DEVICE_ID_JOYPAD_L3,
            RETRO_DEVICE_ID_JOYPAD_R3,
        ] {
            assert!(
                pad_keys(button, false).is_empty(),
                "button {button} must not be mapped"
            );
        }
    }

    #[test]
    fn retro_pad_mapping_reaches_every_guest_key_exactly_once() {
        assert_eq!(MAPPED_KEYS.len(), 19);
        let zero = |_index: u32, _id: u32| 0;
        let mut counts = [0usize; 32];
        for (button, layer) in [
            (RETRO_DEVICE_ID_JOYPAD_UP, false),
            (RETRO_DEVICE_ID_JOYPAD_DOWN, false),
            (RETRO_DEVICE_ID_JOYPAD_LEFT, false),
            (RETRO_DEVICE_ID_JOYPAD_RIGHT, false),
            (RETRO_DEVICE_ID_JOYPAD_A, false),
            (RETRO_DEVICE_ID_JOYPAD_B, false),
            (RETRO_DEVICE_ID_JOYPAD_X, false),
            (RETRO_DEVICE_ID_JOYPAD_Y, false),
            (RETRO_DEVICE_ID_JOYPAD_L, false),
            (RETRO_DEVICE_ID_JOYPAD_START, false),
            (RETRO_DEVICE_ID_JOYPAD_SELECT, false),
            (RETRO_DEVICE_ID_JOYPAD_R, false),
            (RETRO_DEVICE_ID_JOYPAD_L2, false),
            (RETRO_DEVICE_ID_JOYPAD_R2, false),
            (RETRO_DEVICE_ID_JOYPAD_R3, false),
            (RETRO_DEVICE_ID_JOYPAD_UP, true),
            (RETRO_DEVICE_ID_JOYPAD_DOWN, true),
            (RETRO_DEVICE_ID_JOYPAD_LEFT, true),
            (RETRO_DEVICE_ID_JOYPAD_RIGHT, true),
            (RETRO_DEVICE_ID_JOYPAD_A, true),
            (RETRO_DEVICE_ID_JOYPAD_B, true),
            (RETRO_DEVICE_ID_JOYPAD_X, true),
            (RETRO_DEVICE_ID_JOYPAD_Y, true),
            (RETRO_DEVICE_ID_JOYPAD_START, true),
            (RETRO_DEVICE_ID_JOYPAD_L, true),
            (RETRO_DEVICE_ID_JOYPAD_SELECT, true),
            (RETRO_DEVICE_ID_JOYPAD_R, true),
            (RETRO_DEVICE_ID_JOYPAD_L2, true),
            (RETRO_DEVICE_ID_JOYPAD_R2, true),
            (RETRO_DEVICE_ID_JOYPAD_R3, true),
        ] {
            let states = retro_pad_key_states(
                |id| id == button || (layer && id == RETRO_DEVICE_ID_JOYPAD_L3),
                zero,
            );
            assert_eq!(states.len(), MAPPED_KEYS.len());
            for key in pressed_keys(states) {
                counts[usize::from(key)] += 1;
            }
        }
        for slot in MAPPED_KEYS {
            assert_eq!(counts[usize::from(slot)], 1, "guest slot {slot}");
        }
        assert!(counts
            .iter()
            .enumerate()
            .all(|(slot, &count)| count == 0 || MAPPED_KEYS.contains(&(slot as u8))));
    }

    #[test]
    fn retro_pad_analog_sticks_drive_directions() {
        let none = |_id: u32| false;
        // libretro +Y is downwards: full up deflection reaches only the up key.
        let states = retro_pad_key_states(none, |index, id| {
            if index == RETRO_DEVICE_INDEX_ANALOG_LEFT && id == RETRO_DEVICE_ID_ANALOG_Y {
                -i16::MAX
            } else {
                0
            }
        });
        assert_eq!(pressed_keys(states), [keys::UP]);

        // Full +X deflection reaches only the right key.
        let states = retro_pad_key_states(none, |index, id| {
            if index == RETRO_DEVICE_INDEX_ANALOG_RIGHT && id == RETRO_DEVICE_ID_ANALOG_X {
                i16::MAX
            } else {
                0
            }
        });
        assert_eq!(pressed_keys(states), [keys::RIGHT]);

        // Values inside the deadzone report nothing.
        let states = retro_pad_key_states(none, |_index, _id| ANALOG_DEADZONE - 1);
        assert!(states.into_iter().all(|(_, pressed)| !pressed));
    }

    /// The keyboard layout must mirror the standalone key map and reach
    /// every mapped guest key exactly once.
    #[test]
    fn keyboard_mapping_reaches_every_guest_key_exactly_once() {
        let none = |_key: u32| false;
        let idle = keyboard_key_states(none);
        assert_eq!(idle.len(), MAPPED_KEYS.len());
        assert!(idle.into_iter().all(|(_, pressed)| !pressed));

        let bindings = [
            (RETROK_1, 0),
            (RETROK_2, 1),
            (RETROK_3, 2),
            (RETROK_4, 3),
            (RETROK_5, 4),
            (RETROK_6, keys::OK),
            (RETROK_7, 6),
            (RETROK_8, 7),
            (RETROK_9, 8),
            (RETROK_0, 9),
            (RETROK_x, keys::SOFT_L),
            (RETROK_z, keys::SOFT_R),
            (RETROK_s, keys::STAR),
            (RETROK_a, keys::HASH),
            (RETROK_q, keys::MENU),
            (RETROK_UP, keys::UP),
            (RETROK_DOWN, keys::DOWN),
            (RETROK_LEFT, keys::LEFT),
            (RETROK_RIGHT, keys::RIGHT),
        ];
        assert_eq!(bindings.len(), MAPPED_KEYS.len());
        let mut counts = [0usize; 32];
        for (keysym, guest) in bindings {
            assert_eq!(
                pressed_keys(keyboard_key_states(|key| key == keysym)),
                [guest],
                "keysym {keysym}"
            );
            counts[usize::from(guest)] += 1;
        }
        for slot in MAPPED_KEYS {
            assert_eq!(counts[usize::from(slot)], 1, "guest slot {slot}");
        }
    }

    #[test]
    fn keyboard_unused_keys_and_enter_do_not_press_anything() {
        for keysym in [RETROK_RETURN, RETROK_w, RETROK_RSHIFT, RETROK_m, RETROK_h] {
            assert!(
                pressed_keys(keyboard_key_states(|key| key == keysym)).is_empty(),
                "keysym {keysym} must not be mapped"
            );
        }
    }

    #[test]
    fn ok_and_digit_six_have_only_one_keyboard_entry() {
        assert_eq!(
            pressed_keys(keyboard_key_states(|key| key == RETROK_6)),
            [keys::OK]
        );
        assert!(pressed_keys(keyboard_key_states(|key| key == RETROK_RETURN)).is_empty());
    }

    #[test]
    fn retroarch_default_bindings_match_the_keyboard_table() {
        let zero = |_index: u32, _id: u32| 0;
        for (keysym, pad_button) in [
            (RETROK_x, RETRO_DEVICE_ID_JOYPAD_A),
            (RETROK_z, RETRO_DEVICE_ID_JOYPAD_B),
            (RETROK_s, RETRO_DEVICE_ID_JOYPAD_X),
            (RETROK_a, RETRO_DEVICE_ID_JOYPAD_Y),
            (RETROK_q, RETRO_DEVICE_ID_JOYPAD_L),
            (RETROK_UP, RETRO_DEVICE_ID_JOYPAD_UP),
            (RETROK_DOWN, RETRO_DEVICE_ID_JOYPAD_DOWN),
            (RETROK_LEFT, RETRO_DEVICE_ID_JOYPAD_LEFT),
            (RETROK_RIGHT, RETRO_DEVICE_ID_JOYPAD_RIGHT),
            (RETROK_RETURN, RETRO_DEVICE_ID_JOYPAD_START),
            (RETROK_w, RETRO_DEVICE_ID_JOYPAD_R),
        ] {
            let keyboard = pressed_keys(keyboard_key_states(|key| key == keysym));
            let pad = pressed_keys(retro_pad_key_states(|id| id == pad_button, zero));
            assert_eq!(
                keyboard, pad,
                "keysym {keysym} -> joypad {pad_button} must agree"
            );
        }
        assert_eq!(
            pressed_keys(keyboard_key_states(|key| key == RETROK_x)),
            [keys::SOFT_L]
        );
        assert_eq!(
            pressed_keys(keyboard_key_states(|key| key == RETROK_z)),
            [keys::SOFT_R]
        );
        assert_eq!(
            pressed_keys(keyboard_key_states(|key| key == RETROK_s)),
            [keys::STAR]
        );
        assert_eq!(
            pressed_keys(keyboard_key_states(|key| key == RETROK_a)),
            [keys::HASH]
        );
        assert_eq!(
            pressed_keys(keyboard_key_states(|key| key == RETROK_q)),
            [keys::MENU]
        );
        assert!(pressed_keys(keyboard_key_states(|key| key == RETROK_RETURN)).is_empty());
        assert!(pressed_keys(retro_pad_key_states(
            |id| id == RETRO_DEVICE_ID_JOYPAD_START,
            zero
        ))
        .is_empty());
    }

    /// Keyboard and pad must combine as a plain union per guest key, matching
    /// the standalone frontend.
    #[test]
    fn keyboard_and_pad_combine_as_a_union() {
        // Digit 3 and the D-pad Up are independent.
        let keyboard = keyboard_key_states(|key| key == RETROK_3);
        let pad = retro_pad_key_states(|id| id == RETRO_DEVICE_ID_JOYPAD_UP, |_, _| 0);
        let (merged, seen) = merge_key_states(keyboard.into_iter().chain(pad), None);
        assert!(seen[usize::from(keys::UP)]);
        assert!(merged[usize::from(keys::UP)]);
        assert!(seen[2]);
        assert!(merged[2]);

        // Keyboard 6 and pad L3+B both reach the single OK/6 slot.
        let keyboard = keyboard_key_states(|key| key == RETROK_6);
        let pad = retro_pad_key_states(
            |id| id == RETRO_DEVICE_ID_JOYPAD_L3 || id == RETRO_DEVICE_ID_JOYPAD_B,
            |_, _| 0,
        );
        let (merged, _) = merge_key_states(keyboard.into_iter().chain(pad), None);
        assert!(merged[usize::from(keys::OK)]);
        assert!(!merged[usize::from(keys::SOFT_R)]);

        // Keyboard X and pad A both reach the left soft key.
        let keyboard = keyboard_key_states(|key| key == RETROK_x);
        let pad = retro_pad_key_states(|id| id == RETRO_DEVICE_ID_JOYPAD_A, |_, _| 0);
        let (merged, _) = merge_key_states(keyboard.into_iter().chain(pad), None);
        assert!(merged[usize::from(keys::SOFT_L)]);

        // A held keyboard key is never suppressed by the pad.
        let keyboard = keyboard_key_states(|key| key == RETROK_z);
        let pad = retro_pad_key_states(|id| id == RETRO_DEVICE_ID_JOYPAD_A, |_, _| 0);
        let (merged, _) = merge_key_states(keyboard.into_iter().chain(pad), None);
        assert!(merged[usize::from(keys::SOFT_R)]);
        assert!(merged[usize::from(keys::SOFT_L)]);
    }

    /// Inverse of `pointer_to_canvas`: a pointer sample that lands on `pixel`.
    fn pointer_for(pixel: i32, size: u32) -> i16 {
        let shifted = (i64::from(pixel) * 0xFFFF + i64::from(size) / 2) / i64::from(size);
        (shifted - 0x7fff) as i16
    }

    fn press_at(rect: virtual_keypad::Rect) -> Option<u8> {
        let x = pointer_for(rect.x + rect.width / 2, DISPLAY_WIDTH);
        let y = pointer_for(
            rect.y + rect.height / 2,
            presented_size(true, KeypadOrientation::Auto).1,
        );
        pointer_key(true, x, y, true, KeypadOrientation::Auto)
    }

    #[test]
    fn pointer_resolves_the_dock_button_under_it() {
        let layout = Layout::new(DISPLAY_WIDTH, DISPLAY_HEIGHT);
        // Row 3 column 0 is digit 1, row 6 column 0/1 are * and 0, and the
        // centre of row 1 is the shared OK confirm key.
        assert_eq!(press_at(layout.button_rect(3, 0).unwrap()), Some(0));
        assert_eq!(
            press_at(layout.button_rect(6, 0).unwrap()),
            Some(keys::STAR)
        );
        assert_eq!(press_at(layout.button_rect(6, 1).unwrap()), Some(9));
        assert_eq!(press_at(layout.button_rect(1, 1).unwrap()), Some(keys::OK));
    }

    #[test]
    fn pointer_guest_area_maps_to_guest_touch() {
        let x = pointer_for(120, DISPLAY_WIDTH);
        let y = pointer_for(160, presented_size(false, KeypadOrientation::Auto).1);
        assert_eq!(
            pointer_target(false, x, y, true, KeypadOrientation::Auto),
            (None, Some((120, 160)))
        );

        let y = pointer_for(160, presented_size(true, KeypadOrientation::Auto).1);
        assert_eq!(
            pointer_target(true, x, y, true, KeypadOrientation::Auto),
            (None, Some((120, 160)))
        );

        let layout = Layout::new(DISPLAY_WIDTH, DISPLAY_HEIGHT);
        let ok = layout.button_rect(1, 1).unwrap();
        let dock_x = pointer_for(ok.x + ok.width / 2, DISPLAY_WIDTH);
        let dock_y = pointer_for(
            ok.y + ok.height / 2,
            presented_size(true, KeypadOrientation::Auto).1,
        );
        assert_eq!(
            pointer_target(true, dock_x, dock_y, true, KeypadOrientation::Auto),
            (Some(keys::OK), None)
        );
        assert_eq!(
            pointer_target(true, dock_x, dock_y, false, KeypadOrientation::Auto),
            (None, None)
        );
    }

    #[test]
    fn pointer_outside_the_dock_or_released_holds_nothing() {
        let height = presented_size(true, KeypadOrientation::Auto).1;
        let guest_x = pointer_for(DISPLAY_WIDTH as i32 / 2, DISPLAY_WIDTH);
        let guest_y = pointer_for(DISPLAY_HEIGHT as i32 / 2, height);
        assert_eq!(
            pointer_key(true, guest_x, guest_y, true, KeypadOrientation::Auto),
            None
        );

        let digit_one = Layout::new(DISPLAY_WIDTH, DISPLAY_HEIGHT)
            .button_rect(3, 0)
            .unwrap();
        let x = pointer_for(digit_one.x + digit_one.width / 2, DISPLAY_WIDTH);
        let y = pointer_for(digit_one.y + digit_one.height / 2, height);
        assert_eq!(
            pointer_key(true, x, y, false, KeypadOrientation::Auto),
            None
        );
        assert_eq!(
            pointer_key(false, x, y, true, KeypadOrientation::Auto),
            None
        );
    }

    /// A dock press must survive a simultaneous release on another source:
    /// the merged state only changes when every source lets the key go.
    #[test]
    fn keypad_hold_is_ored_into_the_merged_state() {
        let (pressed, seen) = merge_key_states([(keys::OK, false)], Some(keys::OK));
        assert!(seen[keys::OK as usize]);
        assert!(pressed[keys::OK as usize]);

        let (pressed, _) = merge_key_states([(keys::OK, false)], None);
        assert!(!pressed[keys::OK as usize]);

        let (pressed, seen) = merge_key_states([], Some(9));
        assert!(seen[9]);
        assert!(pressed[9]);
    }

    /// Holding L3 turns the pad into the number layer — directions 1-4,
    /// face buttons 5-8, Start 9, L 0 — with no other entry per digit.
    #[test]
    fn number_layer_maps_digits_in_grouped_order() {
        let chords = [
            (RETRO_DEVICE_ID_JOYPAD_UP, 1u32),
            (RETRO_DEVICE_ID_JOYPAD_DOWN, 2),
            (RETRO_DEVICE_ID_JOYPAD_LEFT, 3),
            (RETRO_DEVICE_ID_JOYPAD_RIGHT, 4),
            (RETRO_DEVICE_ID_JOYPAD_A, 5),
            (RETRO_DEVICE_ID_JOYPAD_B, 6),
            (RETRO_DEVICE_ID_JOYPAD_X, 7),
            (RETRO_DEVICE_ID_JOYPAD_Y, 8),
            (RETRO_DEVICE_ID_JOYPAD_START, 9),
            (RETRO_DEVICE_ID_JOYPAD_L, 0),
        ];
        for (button, digit) in chords {
            assert_eq!(
                pad_keys(button, true),
                [digit_index(digit)],
                "L3 + button {button} -> digit {digit}"
            );
        }
        for button in [
            RETRO_DEVICE_ID_JOYPAD_SELECT,
            RETRO_DEVICE_ID_JOYPAD_R,
            RETRO_DEVICE_ID_JOYPAD_L2,
            RETRO_DEVICE_ID_JOYPAD_R2,
            RETRO_DEVICE_ID_JOYPAD_R3,
        ] {
            assert!(
                pad_keys(button, true).is_empty(),
                "L3 + button {button} must not be mapped"
            );
        }
    }

    #[test]
    fn number_layer_suppresses_the_normal_pad_keys() {
        // L3 + X is digit 7 only, never the `*` key.
        assert_eq!(pad_keys(RETRO_DEVICE_ID_JOYPAD_X, true), [6]);
        // L3 + B is digit 6 (the shared OK/6 slot), never the right soft key.
        assert_eq!(pad_keys(RETRO_DEVICE_ID_JOYPAD_B, true), [keys::OK]);
        // L3 + A is digit 5 only, never the left soft key.
        assert_eq!(pad_keys(RETRO_DEVICE_ID_JOYPAD_A, true), [4]);
        // L3 + Up is digit 1 only, never the up key.
        assert_eq!(pad_keys(RETRO_DEVICE_ID_JOYPAD_UP, true), [0]);
        // L3 + L is digit 0 only, never Menu.
        assert_eq!(pad_keys(RETRO_DEVICE_ID_JOYPAD_L, true), [9]);
        // L3 alone sends nothing and is a pure modifier.
        assert!(pressed_keys(retro_pad_key_states(
            |id| id == RETRO_DEVICE_ID_JOYPAD_L3,
            |_, _| 0
        ))
        .is_empty());
    }

    #[test]
    fn number_layer_direction_chords_accept_the_sticks() {
        // Stick up past the deadzone while L3 is held produces digit 1.
        let states = retro_pad_key_states(
            |id| id == RETRO_DEVICE_ID_JOYPAD_L3,
            |index, id| {
                if index == RETRO_DEVICE_INDEX_ANALOG_LEFT && id == RETRO_DEVICE_ID_ANALOG_Y {
                    -i16::MAX
                } else {
                    0
                }
            },
        );
        assert_eq!(pressed_keys(states), [digit_index(1)]);
    }

    #[test]
    fn load_game_rejects_null_and_missing_paths() {
        let _content_lock = CONTENT_LOCK.lock().unwrap();
        retro_set_environment(test_environment);
        assert!(!retro_load_game(ptr::null()));

        let missing = CString::new("does-not-exist.app").unwrap();
        let info = retro_game_info {
            path: missing.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        assert!(!retro_load_game(&info));
        unsafe {
            assert!(EMULATOR.is_none());
        }
    }

    #[test]
    fn lifecycle_without_content_is_safe() {
        let _content_lock = CONTENT_LOCK.lock().unwrap();
        retro_set_environment(test_environment);
        retro_set_video_refresh(test_video_refresh);
        retro_set_input_poll(test_input_poll);
        retro_set_input_state(test_input_state);
        retro_init();
        retro_run();
        retro_reset();
        assert_eq!(retro_serialize_size(), 0);
        assert!(!retro_serialize(ptr::null_mut(), 0));
        assert!(!retro_unserialize(ptr::null(), 0));
        retro_deinit();
    }

    /// The save-state buffer must always hold the largest possible snapshot:
    /// the guest memory map is bounded by the loader's fixed region sizes.
    #[test]
    fn save_state_max_size_bounds_the_snapshot() {
        // Sum of the loader's worst-case region sizes (2 MiB code page,
        // 1 MiB stack, 1 MiB app data, 256 KiB platform table, 1 MiB heap),
        // with room for up to 1 MiB of MIDI and the codec bookkeeping.
        let region_max: usize = (2 + 1 + 1 + 1) * 1024 * 1024 + 256 * 1024;
        assert!(
            SAVE_STATE_MAX_SIZE >= region_max + 2 * 1024 * 1024,
            "SAVE_STATE_MAX_SIZE must exceed the largest possible guest memory map"
        );
    }

    #[test]
    fn android_profile_matches_the_core_identity() {
        let profile = include_str!("../../android.json");

        // The cdylib is named after the [lib] target, and the profile must
        // install exactly that file so the frontend can dlopen it.
        assert!(profile.contains("\"so_name\": \"libsnowfishemu.so\""));
        // Keep the profile in step with retro_get_system_info() and the
        // state format; both are checked above and in the save-state tests.
        assert!(profile.contains("\"supported_extensions\": [\"app\", \"zip\"]"));
        assert!(profile.contains(&format!("\"save_state_format\": {SAVE_STATE_FORMAT}")));
    }

    #[test]
    fn metadata_manifests_match_implemented_features() {
        let core_info = include_str!("../../snowfishemu_libretro.info");
        let libretro_manifest = include_str!("../../Cargo.toml");
        let workspace_manifest = include_str!("../../../../Cargo.toml");

        assert!(libretro_manifest.contains("name = \"snowfishemu-libretro\""));
        assert!(libretro_manifest.contains("name = \"snowfishemu\""));
        assert!(libretro_manifest.contains("\"cdylib\", \"staticlib\""));
        assert!(workspace_manifest.contains("\"crates/snowfishemu-libretro\""));
        assert!(core_info.contains("corename = \"snowfishemu\""));
        assert!(core_info.contains("savestate = \"true\""));
        assert!(core_info.contains("cheats = \"false\""));
        assert!(core_info.contains("input_descriptors = \"true\""));
        assert!(core_info.contains("memory_descriptors = \"true\""));
        assert!(core_info.contains("core_options = \"true\""));
        // The .info display version tracks the workspace version reported
        // through retro_get_system_info().
        assert!(core_info.contains(&format!(
            "display_version = \"{}\"",
            env!("CARGO_PKG_VERSION")
        )));
    }

    #[test]
    fn res_file_lookup_prefers_the_stem_named_siblings() {
        let root =
            std::env::temp_dir().join(format!("snowfishemu-libretro-res-{}", std::process::id()));
        let content = root.join("game.app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&content, b"").unwrap();

        // No sibling files: no resource.
        assert!(find_res_files(&content).is_empty());

        // A single "res"-named sibling matches.
        std::fs::write(root.join("res.bin"), b"x").unwrap();
        assert_eq!(find_res_files(&content), vec![root.join("res.bin")]);

        // The stem-named candidate wins over the loose match.
        std::fs::write(root.join("game.res"), b"y").unwrap();
        assert_eq!(find_res_files(&content), vec![root.join("game.res")]);

        // Without a stem match every candidate is served: a title may
        // ship several resource containers.
        std::fs::remove_file(root.join("game.res")).unwrap();
        std::fs::write(root.join("other.pak"), b"z").unwrap();
        let found = find_res_files(&content);
        assert!(found.contains(&root.join("res.bin")));
        assert!(found.contains(&root.join("other.pak")));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore = "requires local .app assets (set SF_GAME_DIR)"]
    fn real_content_boots_and_renders_frames() {
        let _content_lock = CONTENT_LOCK.lock().unwrap();
        let game_dir = std::env::var_os("SF_GAME_DIR").expect("SF_GAME_DIR is not set");
        let game_path = std::path::PathBuf::from(game_dir)
            .join("黄金矿工")
            .join("hjkg_QVGA_SNOWFISHV2.app");
        assert!(game_path.is_file(), "missing {}", game_path.display());
        let game_path = CString::new(game_path.to_string_lossy().as_bytes()).unwrap();

        retro_set_environment(test_environment);
        retro_set_video_refresh(test_video_refresh);
        retro_set_audio_sample_batch(test_audio_batch);
        retro_set_input_poll(test_input_poll);
        retro_set_input_state(test_input_state);
        retro_init();

        let info = retro_game_info {
            path: game_path.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        assert!(
            retro_load_game(&info),
            "failed to load {}",
            game_path.to_string_lossy()
        );

        for _ in 0..120 {
            retro_run();
        }

        // Debug aid: dump the last presented frame for offline inspection.
        if let Ok(dir) = std::env::var("SF_FRAME_DUMP") {
            let last = LAST_VIDEO.lock().unwrap();
            if let Some((_, _, _, bytes)) = last.as_ref() {
                let _ = std::fs::write(std::path::Path::new(&dir).join("core_last.raw"), &**bytes);
            }
        }

        for _ in 0..30 {
            retro_run();
        }

        {
            let last = LAST_VIDEO.lock().unwrap();
            let (width, height, _, bytes) = last.as_ref().expect("video refresh was never called");
            assert_eq!(*width, DISPLAY_WIDTH);
            assert_eq!(*height, DISPLAY_HEIGHT);
            assert_eq!(bytes.len(), (DISPLAY_WIDTH * DISPLAY_HEIGHT * 4) as usize);
        }

        retro_reset();
        for _ in 0..5 {
            retro_run();
        }
        assert!(LAST_VIDEO.lock().unwrap().is_some());

        let state_size = retro_serialize_size();
        assert_eq!(state_size, SAVE_STATE_MAX_SIZE);
        let mut state = vec![0u8; state_size];
        assert!(retro_serialize(state.as_mut_ptr().cast(), state.len()));
        assert!(retro_unserialize(state.as_ptr().cast(), state.len()));
        for _ in 0..5 {
            retro_run();
        }
        assert!(LAST_VIDEO.lock().unwrap().is_some());

        retro_unload_game();
        retro_deinit();
    }

    #[test]
    #[ignore = "requires the QVGA Three Kingdoms package and its sibling resources (set SF_SANGUO_TD8_APP)"]
    fn three_kingdoms_starts_the_first_enemy_wave_from_keyboard_and_pad() {
        let _content_lock = CONTENT_LOCK.lock().unwrap();
        let path = std::env::var("SF_SANGUO_TD8_APP").expect("set SF_SANGUO_TD8_APP");
        let path = CString::new(path).unwrap();
        let info = retro_game_info {
            path: path.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        retro_set_environment(test_environment);
        retro_set_video_refresh(test_video_refresh);
        retro_set_input_poll(test_input_poll);
        retro_set_input_state(test_input_state);
        retro_init();

        let enemy_pixels = |rows: std::ops::Range<usize>| {
            let last = LAST_VIDEO.lock().unwrap();
            let (_, _, pitch, pixels) = last.as_ref().expect("video was not submitted");
            rows.flat_map(|y| {
                let road = &pixels[y * pitch + 98 * 4..y * pitch + 126 * 4];
                road.as_chunks::<4>().0
            })
            .filter(|&&pixel| pixel == 0xfff8_9028u32.to_ne_bytes())
            .count()
        };
        let wave_inputs = [
            (RETRO_DEVICE_KEYBOARD, RETROK_a),
            (RETRO_DEVICE_JOYPAD, RETRO_DEVICE_ID_JOYPAD_Y),
        ];
        let observations = wave_inputs.map(|wave_input| {
            assert!(retro_load_game(&info));
            let confirms = [120, 300, 350, 400, 450, 500, 555, 605, 655, 705, 755, 805];
            let advance = |frames: std::ops::Range<u32>| {
                for frame in frames {
                    *INPUT.lock().unwrap() = if confirms.contains(&frame) {
                        Some((RETRO_DEVICE_KEYBOARD, RETROK_x))
                    } else {
                        (frame == 830).then_some(wave_input)
                    };
                    for _ in 0..PACING_FPS / GUEST_TICK_RATE {
                        retro_run();
                    }
                }
            };
            advance(0..830);
            let before = enemy_pixels(109..205);
            advance(830..875);
            let gate = enemy_pixels(109..155);
            let road_before = enemy_pixels(170..205);
            advance(875..930);
            let road_after = enemy_pixels(170..205);
            retro_unload_game();
            [before, gate, road_before, road_after]
        });
        retro_deinit();

        for (input, [before, gate, road_before, road_after]) in
            wave_inputs.into_iter().zip(observations)
        {
            assert_eq!(before, 0, "empty road before input {input:?}");
            assert!(gate > 20, "enemies leave the gate after input {input:?}");
            assert_eq!(road_before, 0, "enemies have yet to reach the lower road");
            assert!(road_after > 20, "enemies advance down the road");
        }
    }

    #[test]
    #[ignore = "requires the QVGA Three Kingdoms package and its sibling resources (set SF_SANGUO_TD8_APP)"]
    fn three_kingdoms_opens_the_overview_map_from_keyboard_and_pad() {
        let _content_lock = CONTENT_LOCK.lock().unwrap();
        let path = std::env::var("SF_SANGUO_TD8_APP").expect("set SF_SANGUO_TD8_APP");
        let path = CString::new(path).unwrap();
        let info = retro_game_info {
            path: path.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        retro_set_environment(test_environment);
        retro_set_video_refresh(test_video_refresh);
        retro_set_input_poll(test_input_poll);
        retro_set_input_state(test_input_state);
        retro_init();

        let star_inputs = [
            (RETRO_DEVICE_KEYBOARD, RETROK_s),
            (RETRO_DEVICE_JOYPAD, RETRO_DEVICE_ID_JOYPAD_X),
        ];
        let observations = star_inputs.map(|star_input| {
            assert!(retro_load_game(&info));
            let confirms = [120, 300, 350, 400, 450, 500, 555, 605, 655, 705, 755, 805];
            let advance = |frames: std::ops::Range<u32>| {
                for frame in frames {
                    *INPUT.lock().unwrap() = if confirms.contains(&frame) {
                        Some((RETRO_DEVICE_KEYBOARD, RETROK_x))
                    } else {
                        (frame == 900).then_some(star_input)
                    };
                    for _ in 0..PACING_FPS / GUEST_TICK_RATE {
                        retro_run();
                    }
                }
            };
            let snapshot = || {
                LAST_VIDEO
                    .lock()
                    .unwrap()
                    .as_ref()
                    .expect("video was not submitted")
                    .3
                    .clone()
            };
            advance(0..899);
            let before = snapshot();
            advance(899..940);
            let after = snapshot();
            retro_unload_game();
            before
                .as_chunks::<4>()
                .0
                .iter()
                .zip(after.as_chunks::<4>().0.iter())
                .filter(|(a, b)| a != b)
                .count()
        });
        retro_deinit();

        for (input, changed) in star_inputs.into_iter().zip(observations) {
            assert!(
                changed > 20_000,
                "input {input:?} opens the overview map: {changed} pixels"
            );
        }
    }

    /// RetroArch's menu path re-reads the submitted frame buffer after
    /// `retro_run` returns: the Ozone background shows the paused last
    /// frame. A per-run temporary exposed freed heap to that read, and the
    /// menu's own allocations smeared garbage over the game art
    /// (2026-11-29 ghosting report). The core must hand `video_refresh`
    /// one stable allocation that is refreshed in place.
    #[test]
    #[ignore = "requires local .app assets (set SF_GAME_DIR)"]
    fn video_refresh_hands_out_one_stable_frame_buffer() {
        let _content_lock = CONTENT_LOCK.lock().unwrap();
        let game_dir = std::env::var_os("SF_GAME_DIR").expect("SF_GAME_DIR is not set");
        let game_path = std::path::PathBuf::from(game_dir)
            .join("黄金矿工")
            .join("hjkg_QVGA_SNOWFISHV2.app");
        assert!(game_path.is_file(), "missing {}", game_path.display());
        let game_path = CString::new(game_path.to_string_lossy().as_bytes()).unwrap();

        retro_set_environment(test_environment);
        retro_set_video_refresh(test_video_refresh);
        retro_set_audio_sample_batch(test_audio_batch);
        retro_set_input_poll(test_input_poll);
        retro_set_input_state(test_input_state);
        retro_init();

        let info = retro_game_info {
            path: game_path.as_ptr(),
            data: ptr::null(),
            size: 0,
            meta: ptr::null(),
        };
        assert!(
            retro_load_game(&info),
            "failed to load {}",
            game_path.to_string_lossy()
        );

        retro_run();
        let first_ptr = LAST_VIDEO_PTR
            .lock()
            .unwrap()
            .expect("video was not submitted");
        let frame_len = (DISPLAY_WIDTH * DISPLAY_HEIGHT * 4) as usize;

        // A same-size decoy kept alive across the next run. With a per-run
        // temporary the allocator serves it the just-freed frame block, so
        // the second run would submit a different pointer.
        let mut decoy = vec![0x5Au32; DISPLAY_WIDTH as usize * DISPLAY_HEIGHT as usize];
        std::hint::black_box(&mut decoy);

        retro_run();
        let second_ptr = LAST_VIDEO_PTR
            .lock()
            .unwrap()
            .expect("video was not submitted");
        assert_eq!(
            first_ptr, second_ptr,
            "the frame buffer must stay valid across runs"
        );

        // The stable buffer is refreshed in place: the pointer handed out
        // for frame 1 now reads back frame 2's submitted bytes.
        let submitted = LAST_VIDEO
            .lock()
            .unwrap()
            .clone()
            .expect("video was not submitted");
        let (_, _, _, bytes2) = submitted;
        let readback = unsafe { std::slice::from_raw_parts(first_ptr as *const u8, frame_len) };
        assert_eq!(
            readback,
            bytes2.as_slice(),
            "the buffer must hold the newest frame"
        );

        retro_unload_game();
        retro_deinit();
        std::hint::black_box(decoy);
    }
}
