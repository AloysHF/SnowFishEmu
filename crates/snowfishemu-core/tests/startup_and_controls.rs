use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use snowfishemu_core::{res::sibling_res_candidates, SnowFishMachine};

const BUDGET: u64 = 200_000_000;
const WIDTH: usize = 240;
const LEFT: u8 = 4;
const RIGHT: u8 = 6;
const DOWN: u8 = 14;
const OK: u8 = 5;
const SOFT_L: u8 = 10;
const SOFT_R: u8 = 25;

fn boot(directory: &str, package: &str) -> SnowFishMachine {
    let root = PathBuf::from(std::env::var_os("SF_GAME_DIR").expect("set SF_GAME_DIR"));
    let directory = root.join(directory);
    let names: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let stem = Path::new(package).file_stem().and_then(OsStr::to_str);
    let companions = sibling_res_candidates(stem, package, names)
        .into_iter()
        .map(|name| std::fs::read(directory.join(name)).unwrap())
        .collect::<Vec<_>>();
    let bytes = std::fs::read(directory.join(package)).unwrap();
    let mut machine = SnowFishMachine::load(bytes, &companions).unwrap();
    machine.boot(BUDGET).unwrap();
    machine
}

fn advance(machine: &mut SnowFishMachine, frame: u64) {
    while machine.frame_count() < frame {
        machine.run_frame(BUDGET).unwrap();
    }
}

fn press(machine: &mut SnowFishMachine, frame: u64, key: u8) {
    advance(machine, frame);
    machine.set_key(key, true).unwrap();
    machine.run_frame(BUDGET).unwrap();
    machine.set_key(key, false).unwrap();
    machine.run_frame(BUDGET).unwrap();
}

fn color_count(pixels: &[u32]) -> usize {
    pixels.iter().copied().collect::<HashSet<_>>().len()
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn three_player_landlord_reaches_the_title_and_character_selection() {
    let mut machine = boot("斗地主3人", "LanderPoker3_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    press(&mut machine, 105, SOFT_L);
    advance(&mut machine, 170);
    let title = machine.frame_pixels();
    assert!(
        color_count(&title) > 30,
        "title artwork after two soft-key presses"
    );

    press(&mut machine, 320, SOFT_L);
    advance(&mut machine, 395);
    let selection = machine.frame_pixels();
    assert_ne!(selection, title);
    assert_eq!(selection[50 * WIDTH + 40], 0xfff0_ece0, "character panel");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn super_girl_dream_factory_enters_the_city_map() {
    let mut machine = boot("超级女生梦工场", "cjns_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    press(&mut machine, 130, SOFT_L);
    advance(&mut machine, 165);
    let city = machine.frame_pixels();
    assert_eq!(city[100 * WIDTH + 3], 0xff80_8480, "street on the city map");
    assert_eq!(city[318 * WIDTH + 200], 0xfff8_d4e0, "city prompt panel");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn counter_terrorism_unit_returns_from_the_pause_menu() {
    let mut machine = boot("CS反恐特警", "fktj_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    press(&mut machine, 105, SOFT_L);
    press(&mut machine, 145, SOFT_R);
    press(&mut machine, 195, SOFT_L);
    advance(&mut machine, 230);
    assert_eq!(machine.frame_pixels()[100 * WIDTH + 3], 0xff10_2828);

    press(&mut machine, 245, SOFT_R);
    advance(&mut machine, 280);
    let gameplay = machine.frame_pixels();
    assert_eq!(
        gameplay[100 * WIDTH + 3],
        0xffa0_b8c8,
        "sky after closing pause"
    );
    assert_eq!(gameplay[170 * WIDTH + 3], 0xffd8_c498, "mission wall");
    assert!(color_count(&gameplay) > 30, "player sprites and HUD");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn strikers_1945_draws_the_ocean_on_both_sides() {
    let mut machine = boot("打击者1945", "djz1945_QVGA_SNOWFISHV2.app");
    for frame in [60, 105, 150, 195] {
        press(&mut machine, frame, SOFT_L);
    }
    advance(&mut machine, 235);
    let gameplay = machine.frame_pixels();
    for x in [0, 130] {
        let ocean = (28..265)
            .flat_map(|y| &gameplay[y * WIDTH + x..y * WIDTH + x + 110])
            .filter(|&&pixel| matches!(pixel, 0xff00_5888 | 0xff00_6498 | 0xff00_6ca8))
            .count();
        assert!(ocean > 10_000, "ocean pixels at x={x}: {ocean}");
    }
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn landlord_2009_draws_the_left_half_of_the_cover() {
    let mut machine = boot("斗地主2009", "newLander_QVGA_SNOWFISHV2.app");
    advance(&mut machine, 110);
    let title = machine.frame_pixels();
    let left_colors = (28..265)
        .flat_map(|y| &title[y * WIDTH..y * WIDTH + 110])
        .collect::<HashSet<_>>();
    assert!(
        left_colors.len() > 20,
        "left half contains the title artwork"
    );
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn counter_strike_leaves_the_audio_prompt_and_opens_weapon_selection() {
    let mut machine = boot("反恐精英", "cs_QVGA_SNOWFISHV2.app");
    advance(&mut machine, 106);
    assert_eq!(color_count(&machine.frame_pixels()), 2, "audio prompt");
    press(&mut machine, 110, SOFT_L);
    advance(&mut machine, 150);
    assert!(
        color_count(&machine.frame_pixels()) > 1_000,
        "title artwork"
    );

    press(&mut machine, 165, OK);
    advance(&mut machine, 230);
    let weapons = machine.frame_pixels();
    assert_eq!(
        weapons[55 * WIDTH + 15],
        0xffe0_7c08,
        "weapon selection outline"
    );
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn counter_strike_right_soft_key_resumes_play_after_revive() {
    const GAME_STATE: u32 = 0x12_9624;
    let mut machine = boot("反恐精英", "cs_QVGA_SNOWFISHV2.app");
    for (frame, key) in [
        (110, SOFT_L),
        (165, OK),
        (230, OK),
        (280, SOFT_L),
        (350, SOFT_L),
    ] {
        press(&mut machine, frame, key);
    }
    advance(&mut machine, 500);
    assert_eq!(
        machine.mem.read_u32(GAME_STATE + 0xd0).unwrap(),
        11,
        "revive question"
    );
    assert_eq!(
        machine.mem.read_u32(GAME_STATE + 0xc4).unwrap(),
        0,
        "player died in the mission"
    );

    press(&mut machine, 510, SOFT_L);
    advance(&mut machine, 530);
    assert_eq!(
        machine.mem.read_u32(GAME_STATE + 0xd0).unwrap(),
        1,
        "revive result"
    );
    assert_eq!(
        machine.mem.read_u32(GAME_STATE + 0xc4).unwrap(),
        120,
        "restored health"
    );

    press(&mut machine, 535, SOFT_R);
    advance(&mut machine, 550);
    assert_eq!(
        machine.mem.read_u32(GAME_STATE + 0x10).unwrap(),
        6,
        "return to the mission"
    );
    assert!(
        color_count(&machine.frame_pixels()) > 1_000,
        "mission scenery"
    );

    let aim_x = machine.mem.read_u32(GAME_STATE + 0x48).unwrap();
    press(&mut machine, 565, 6);
    advance(&mut machine, 585);
    assert!(
        machine.mem.read_u32(GAME_STATE + 0x48).unwrap() > aim_x,
        "aim responds after revive"
    );
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn thunder_fighter_starts_the_level_and_responds_to_left() {
    let run = |move_left| {
        let mut machine = boot("雷电战机", "ldzj_QVGA_SNOWFISHV2.app");
        press(&mut machine, 60, SOFT_L);
        press(&mut machine, 130, SOFT_L);
        if move_left {
            press(&mut machine, 145, LEFT);
        }
        advance(&mut machine, 165);
        machine.frame_pixels()
    };
    let idle = run(false);
    assert!(color_count(&idle) > 120, "level HUD and sprites");
    for x in [65, 145] {
        let terrain = (40..180)
            .flat_map(|y| &idle[y * WIDTH + x..y * WIDTH + x + 40])
            .filter(|&&pixel| matches!(pixel, 0xff90_8418 | 0xffa8_a430 | 0xffb8_b848))
            .count();
        assert!(terrain > 3_000, "first-level terrain at x={x}: {terrain}");
    }
    let moved = run(true);
    let shot_color = 0xfff0_f000;
    let original_shot = 160 * WIDTH + 125;
    let shifted_shot = 160 * WIDTH + 101;
    assert_eq!(idle[original_shot], shot_color, "original shot column");
    assert_ne!(idle[shifted_shot], shot_color);
    assert_eq!(
        moved[shifted_shot], shot_color,
        "shot column after moving left"
    );
    assert_ne!(moved[original_shot], shot_color);
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn magic_tower_renders_the_floor_and_erases_the_old_player_position() {
    let mut machine = boot("魔塔2(宝莲灯)", "mota2_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    press(&mut machine, 115, SOFT_L);
    for frame in (170..570).step_by(8) {
        press(&mut machine, frame, DOWN);
    }
    advance(&mut machine, 575);
    let before = machine.frame_pixels();
    assert_eq!(before[40 * WIDTH + 25], 0xff50_5450, "stone tile");
    assert_eq!(before[218 * WIDTH + 120], 0xfff0_7c48, "player sprite");

    press(&mut machine, 580, LEFT);
    advance(&mut machine, 610);
    let after = machine.frame_pixels();
    assert_eq!(after[218 * WIDTH + 100], 0xfff0_7c48, "player moved left");
    assert_eq!(after[218 * WIDTH + 120], 0xff58_0808, "old tile repainted");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn happy_landlord_draws_the_mirrored_background_and_enters_bidding() {
    let mut machine = boot("欢天喜地斗地主", "htxdddz_QVGA_SNOWFISHV2.app");
    for frame in [60, 115, 170] {
        press(&mut machine, frame, SOFT_L);
    }
    advance(&mut machine, 220);
    let selection = machine.frame_pixels();
    assert_eq!(selection[245 * WIDTH + 222], 0xffe0_2840, "right lantern");

    press(&mut machine, 235, SOFT_L);
    advance(&mut machine, 250);
    let table = machine.frame_pixels();
    assert_eq!(
        table[229 * WIDTH + 16],
        0xff60_7ca0,
        "left side of the table"
    );
    assert_eq!(
        table[229 * WIDTH + 210],
        0xff60_88b8,
        "right side of the table"
    );
    let cards = (250..283)
        .flat_map(|y| &table[y * WIDTH + 10..y * WIDTH + 195])
        .filter(|&&pixel| pixel == 0xfff8_f8f8)
        .count();
    assert!(cards > 3_000, "the player's hand has been dealt");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn princess_pool_leaves_the_trial_prompt_for_the_game_menu() {
    let mut machine = boot("公主台球2008", "pool2008_QVGA_SNOWFISHV2.app");
    for frame in [60, 115, 220] {
        press(&mut machine, frame, SOFT_L);
    }
    advance(&mut machine, 350);
    let menu = machine.frame_pixels();
    assert_eq!(menu[100 * WIDTH + 12], 0xfff8_b828, "portrait frame");
    assert_eq!(menu[99 * WIDTH + 137], 0xff88_2848, "player portrait");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn seven_books_draws_and_advances_the_opening_dialogue() {
    let mut machine = boot("金庸群侠七书篇", "jyqx_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    press(&mut machine, 115, OK);
    press(&mut machine, 170, SOFT_L);
    advance(&mut machine, 285);
    let dialogue = machine.frame_pixels();
    assert_eq!(dialogue[210 * WIDTH + 2], 0xffd8_8c08, "left border");
    assert_eq!(dialogue[210 * WIDTH + 237], 0xffd8_8c08, "right border");
    assert_eq!(
        dialogue[211 * WIDTH + 78],
        0xfff8_fc00,
        "first dialogue text"
    );

    press(&mut machine, 300, SOFT_L);
    advance(&mut machine, 345);
    let next = machine.frame_pixels();
    let changed = (194..246)
        .flat_map(|y| y * WIDTH + 74..y * WIDTH + 210)
        .filter(|&index| dialogue[index] != next[index])
        .count();
    assert!(changed > 200, "dialogue text advanced");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn counter_strike_weapon_sprites_show_the_black_background() {
    let mut machine = boot("反恐精英", "cs_QVGA_SNOWFISHV2.app");
    press(&mut machine, 110, SOFT_L);
    press(&mut machine, 165, OK);
    advance(&mut machine, 230);
    let weapons = machine.frame_pixels();
    assert_eq!(weapons[70 * WIDTH + 53], 0xff00_0008, "behind pistol");
    assert_ne!(weapons[73 * WIDTH + 52], 0xff00_0000, "pistol sprite");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn seven_books_map_remains_visible_behind_the_player_sprite() {
    let mut machine = boot("金庸群侠七书篇", "jyqx_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    for frame in (115..2500).step_by(8) {
        press(&mut machine, frame, OK);
    }
    advance(&mut machine, 2500);
    let map = machine.frame_pixels();
    assert_eq!(map[80 * WIDTH + 58], 0xff18_3068, "player sprite");
    assert_ne!(map[70 * WIDTH + 51], 0xfff8_fcf8, "map behind the player");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn hundred_floors_rises_falls_and_bounces_on_a_spring_at_timer_speed() {
    const SCENE: u32 = 0x12_c9e8;
    const PLAYER_X: u32 = 0x12_d3e4;
    const PLAYER_Y: u32 = PLAYER_X + 2;
    const VERTICAL_SPEED: u32 = 0x12_d3c0;
    let mut machine = boot("是男人就上100层", "men_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    press(&mut machine, 115, SOFT_L);

    let y = |machine: &SnowFishMachine| machine.mem.read_u16(PLAYER_Y).unwrap();
    let speed = |machine: &SnowFishMachine| {
        let high = u64::from(machine.mem.read_u32(VERTICAL_SPEED).unwrap());
        let low = u64::from(machine.mem.read_u32(VERTICAL_SPEED + 4).unwrap());
        f64::from_bits(high << 32 | low)
    };
    advance(&mut machine, 216);
    assert_eq!(machine.mem.read_u32(SCENE).unwrap(), 2, "first run");
    let start_y = y(&machine);
    assert_eq!(speed(&machine), 30.0, "opening launch speed");
    advance(&mut machine, 217);
    assert_eq!(y(&machine), start_y, "no movement between timer polls");
    advance(&mut machine, 218);
    assert!(y(&machine) < start_y, "opening launch raises the player");

    advance(&mut machine, 236);
    let apex = y(&machine);
    assert_eq!(speed(&machine), 0.0, "opening launch reaches its apex");
    press(&mut machine, 236, RIGHT);
    advance(&mut machine, 242);
    assert!(
        y(&machine) > apex && speed(&machine) < 0.0,
        "player falls toward the spring"
    );
    assert!(
        machine.mem.read_u16(PLAYER_X).unwrap() > 120,
        "player steers right"
    );
    advance(&mut machine, 244);
    let spring_y = y(&machine);
    assert_eq!(speed(&machine), 70.0, "the spring boosts upward speed");
    advance(&mut machine, 246);
    assert!(y(&machine) < spring_y, "the bounce raises the player again");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn tetris_centers_the_title_prompt_above_the_lower_border() {
    let mut machine = boot("俄罗斯方块", "FangKuai_QVGA_SNOWFISHV2.app");
    advance(&mut machine, 45);
    let title = machine.frame_pixels();
    let ink = (0..WIDTH)
        .filter(|&x| (206..222).any(|y| title[y * WIDTH + x] == 0xfff8_fcf8))
        .collect::<Vec<_>>();
    let center = (ink.first().unwrap() + ink.last().unwrap()) / 2;
    assert!(
        center.abs_diff(WIDTH / 2) <= 4,
        "title prompt center: {center}"
    );
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn tetris_enters_the_board_and_keeps_the_round_running() {
    let mut machine = boot("俄罗斯方块", "FangKuai_QVGA_SNOWFISHV2.app");
    for frame in [60, 115, 170, 225] {
        press(&mut machine, frame, SOFT_L);
    }
    advance(&mut machine, 265);
    let board = machine.frame_pixels();
    assert_eq!(board[70 * WIDTH + 53], 0xffa8_c038, "first-level backdrop");
    advance(&mut machine, 280);
    let later = machine.frame_pixels();
    assert_eq!(later[70 * WIDTH + 53], 0xffa8_c038, "round remains active");
    assert!(
        (25..125).any(|y| board[y * WIDTH..y * WIDTH + 150] != later[y * WIDTH..y * WIDTH + 150]),
        "piece advanced during the round"
    );
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn three_kingdoms_counts_down_in_seconds() {
    let mut machine = boot("(终身)三国危城无双", "SanguoTD8_QVGA_SNOWFISHV2.app");
    press(&mut machine, 120, SOFT_L);
    advance(&mut machine, 200);
    let red = |pixel: u32| pixel & 0x00ff_ff00 == 0x00e8_4000;
    let first = machine.frame_pixels();
    assert!(red(first[30 * WIDTH + 189]), "left stroke of 8 in 298");
    assert!(first[29 * WIDTH + 193..29 * WIDTH + 209]
        .iter()
        .all(|&pixel| pixel == 0xfff8_fcf8));

    advance(&mut machine, 230);
    let next = machine.frame_pixels();
    assert!(!red(next[30 * WIDTH + 189]), "left stroke absent in 297");
    assert!(red(next[30 * WIDTH + 191]), "right stroke of 7 in 297");
}

#[test]
#[ignore = "requires the local title packages (set SF_GAME_DIR)"]
fn princess_pool_shows_its_one_minute_trial_countdown() {
    let mut machine = boot("公主台球2008", "pool2008_QVGA_SNOWFISHV2.app");
    press(&mut machine, 60, SOFT_L);
    advance(&mut machine, 100);
    let green = |pixel: u32| pixel & 0x0000_ff00 > 0x0000_b800;
    let first = machine.frame_pixels();
    assert!(green(first[7 * WIDTH + 188]), "left stroke of 9 in 59");
    assert!(first[6 * WIDTH + 194..6 * WIDTH + 209]
        .iter()
        .all(|&pixel| !green(pixel)));

    press(&mut machine, 115, SOFT_L);
    advance(&mut machine, 180);
    let next = machine.frame_pixels();
    assert!(!green(next[7 * WIDTH + 188]), "left stroke absent in 57");
    assert!(green(next[7 * WIDTH + 192]), "right stroke of 7 in 57");
}
