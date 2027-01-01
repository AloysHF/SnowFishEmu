//! GUI launcher used when `snowfishemu` is started without command-line arguments.
//!
//! Any argument (including `--help`, `--version`, a game path, or a headless
//! flag) keeps the existing CLI path untouched. Only the bare executable opens
//! the shared [`emu_shell`] window, which collects the application package and
//! spawns this same executable with explicit CLI arguments.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::CommandFactory;
use emu_shell::{ArgCategory, ArgSpec, FirmwareState, LaunchRequest, LauncherSpec, SystemDirMode};

/// Open the launcher window.
pub fn run() -> anyhow::Result<()> {
    emu_shell::run(launcher_spec()).map_err(anyhow::Error::msg)
}

fn launcher_spec() -> LauncherSpec {
    LauncherSpec {
        app_id: "snowfishemu",
        window_title: "SnowFishEmu 启动器".to_string(),
        heading: "SnowFishEmu 启动器".to_string(),
        intro: "选择应用包 (.app) 后启动。命令行用法保持不变：snowfishemu --help。".to_string(),
        models: Vec::new(),
        default_model: None,
        system_dir_mode: SystemDirMode::Hidden,
        default_system_dir: PathBuf::new(),
        system_dir_label: "系统目录".to_string(),
        firmware_hint: String::new(),
        game_label: "应用包 (.app)".to_string(),
        game_extensions: vec!["app".to_string()],
        allow_launch_without_game: false,
        game_accepts_directory: false,
        args: cli_arg_specs(),
        firmware_check: firmware_state,
        build_args,
    }
}

struct ArgMeta {
    help: &'static str,
    value_hint: Option<&'static str>,
    category: ArgCategory,
}

fn arg_meta(long: &str) -> Option<ArgMeta> {
    let (help, value_hint, category) = match long {
        "no-free-play" => (
            "关闭已注册手机的购买应答（仅诊断用；SF_FREE_PLAY=0 为环境变量开关）",
            None,
            ArgCategory::Interactive,
        ),
        "no-offline-http" => (
            "关闭本地 HTTP 应答器（仅诊断用；SF_OFFLINE_HTTP=0 为环境变量开关）",
            None,
            ArgCategory::Interactive,
        ),
        "scale" => (
            "窗口缩放倍数（默认 2）",
            Some("倍数"),
            ArgCategory::Interactive,
        ),
        "headless" => ("无窗口运行", None, ArgCategory::Batch),
        "frames" => ("无界面模式运行的帧数", Some("帧数"), ArgCategory::Batch),
        "instruction-limit" => (
            "每次客户机调用的指令预算",
            Some("指令数"),
            ArgCategory::Interactive,
        ),
        "screenshot" => (
            "无界面运行后保存 PNG 截图并退出",
            Some("路径"),
            ArgCategory::Batch,
        ),
        "screenshot-frames" => ("截图前运行的帧数", Some("帧数"), ArgCategory::Batch),
        "press" => (
            "在指定帧按下手机按键（frame:key，可重复，仅无界面/截图）",
            Some("帧:按键"),
            ArgCategory::Batch,
        ),
        "virtual-keypad" => (
            "在游戏下方绘制可点击的手机键盘并支持鼠标点击",
            None,
            ArgCategory::Interactive,
        ),
        "remap" => (
            "重映射客户机按键（GUEST_KEY:KEY，可重复）",
            Some("GUEST_KEY:KEY"),
            ArgCategory::Interactive,
        ),
        "verbose" => ("输出详细日志", None, ArgCategory::Interactive),
        _ => return None,
    };
    Some(ArgMeta {
        help,
        value_hint,
        category,
    })
}

/// Build the launcher's option list from the real CLI definition so the
/// picker, autocomplete and validation never drift from `snowfishemu --help`.
fn cli_arg_specs() -> Vec<ArgSpec> {
    let command = crate::Args::command();
    let mut specs = Vec::new();
    for arg in command.get_arguments() {
        let id = arg.get_id().as_str();
        if arg.is_positional() || arg.is_hide_set() || matches!(id, "help" | "version") {
            continue;
        }
        let Some(long) = arg.get_long() else {
            continue;
        };
        let meta = arg_meta(long);
        let takes_value = arg.get_action().takes_values();
        let category = meta
            .as_ref()
            .map(|meta| meta.category)
            .unwrap_or(ArgCategory::Interactive);
        let value_name = if takes_value {
            Some(
                meta.as_ref()
                    .and_then(|meta| meta.value_hint)
                    .map(str::to_string)
                    .or_else(|| {
                        arg.get_value_names()
                            .and_then(|names| names.first())
                            .map(|name| name.to_string())
                    })
                    .unwrap_or_else(|| id.to_ascii_uppercase()),
            )
        } else {
            None
        };
        let choices = arg
            .get_possible_values()
            .into_iter()
            .filter(|value| !value.is_hide_set())
            .map(|value| value.get_name().to_string())
            .collect();
        let default = arg
            .get_default_values()
            .first()
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.is_empty());
        let help = meta
            .as_ref()
            .map(|meta| meta.help.to_string())
            .or_else(|| arg.get_help().map(|help| help.to_string()))
            .unwrap_or_default();
        let multiple = matches!(
            arg.get_action(),
            clap::ArgAction::Append | clap::ArgAction::Count
        );
        specs.push(ArgSpec {
            long: long.to_string(),
            short: arg.get_short(),
            takes_value,
            value_name,
            choices,
            default,
            multiple,
            help,
            category,
        });
    }
    specs
}

fn firmware_state(_model_id: &str, _system_dir: &Path) -> FirmwareState {
    FirmwareState::NotRequired
}

fn build_args(request: &LaunchRequest) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(game) = &request.game_file {
        args.push(game.as_os_str().to_os_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_args_maps_request_to_existing_cli() {
        let request = LaunchRequest {
            model: None,
            system_dir: PathBuf::new(),
            game_file: Some(PathBuf::from("D:/games/demo.app")),
            firmware_only: false,
        };
        assert_eq!(
            build_args(&request),
            vec![OsString::from("D:/games/demo.app")]
        );
    }

    #[test]
    fn build_args_without_game_is_empty() {
        let request = LaunchRequest {
            model: None,
            system_dir: PathBuf::new(),
            game_file: None,
            firmware_only: false,
        };
        assert!(build_args(&request).is_empty());
    }

    #[test]
    fn firmware_is_not_required() {
        assert_eq!(
            firmware_state("", Path::new("missing-system")),
            FirmwareState::NotRequired
        );
    }

    #[test]
    fn launcher_spec_hides_system_dir_and_has_no_models() {
        let spec = launcher_spec();
        assert_eq!(spec.system_dir_mode, SystemDirMode::Hidden);
        assert!(spec.models.is_empty());
        assert!(spec.default_model.is_none());
        assert!(!spec.allow_launch_without_game);
        assert!(!spec.game_accepts_directory);
        assert_eq!(spec.game_extensions, vec!["app".to_string()]);
    }

    #[test]
    fn arg_specs_cover_every_cli_option() {
        let specs = cli_arg_specs();
        let mut cli_longs: Vec<String> = crate::Args::command()
            .get_arguments()
            .filter(|arg| !arg.is_positional() && !arg.is_hide_set())
            .filter_map(|arg| arg.get_long().map(str::to_string))
            .filter(|long| long != "help" && long != "version")
            .collect();
        cli_longs.sort();
        let mut spec_longs: Vec<String> = specs.iter().map(|spec| spec.long.clone()).collect();
        spec_longs.sort();
        assert_eq!(spec_longs, cli_longs);

        let screenshot = specs
            .iter()
            .find(|spec| spec.long == "screenshot")
            .expect("--screenshot missing");
        assert_eq!(screenshot.short, Some('S'));
        assert_eq!(screenshot.category, ArgCategory::Batch);
        assert!(screenshot.takes_value);
        assert_eq!(screenshot.value_name.as_deref(), Some("路径"));

        let headless = specs
            .iter()
            .find(|spec| spec.long == "headless")
            .expect("--headless missing");
        assert!(!headless.takes_value);
        assert_eq!(headless.category, ArgCategory::Batch);

        let frames = specs
            .iter()
            .find(|spec| spec.long == "frames")
            .expect("--frames missing");
        assert_eq!(frames.default.as_deref(), Some("60"));
        assert_eq!(frames.category, ArgCategory::Batch);

        let press = specs
            .iter()
            .find(|spec| spec.long == "press")
            .expect("--press missing");
        assert!(press.multiple);
        assert_eq!(press.category, ArgCategory::Batch);

        let scale = specs
            .iter()
            .find(|spec| spec.long == "scale")
            .expect("--scale missing");
        assert_eq!(scale.category, ArgCategory::Interactive);
        assert!(scale.help.contains("缩放"), "{}", scale.help);

        let verbose = specs
            .iter()
            .find(|spec| spec.long == "verbose")
            .expect("--verbose missing");
        assert_eq!(verbose.short, Some('v'));
        assert_eq!(verbose.category, ArgCategory::Interactive);

        let remap = specs
            .iter()
            .find(|spec| spec.long == "remap")
            .expect("--remap missing");
        assert!(remap.multiple);
        assert_eq!(remap.value_name.as_deref(), Some("GUEST_KEY:KEY"));
    }
}
