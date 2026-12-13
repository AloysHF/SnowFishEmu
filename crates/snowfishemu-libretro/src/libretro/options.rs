// Core option registration and parsing for the SnowFishEmu libretro core.

use super::callbacks;
use super::constants::*;
use super::types::retro_variable;
use std::ffi::{c_void, CStr};
use std::ptr;

/// Option keys exposed to the frontend.
pub const OPTION_DEBUG_LOGGING: &CStr = c"snowfishemu_debug_logging";
pub const OPTION_VIRTUAL_KEYPAD: &CStr = c"snowfishemu_virtual_keypad";

/// Resolved core option values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoreOptions {
    pub debug_logging: bool,
    pub virtual_keypad: bool,
}

/// Register the core's configurable options with the frontend.
///
/// Uses the legacy `RETRO_ENVIRONMENT_SET_VARIABLES` interface, which every
/// libretro frontend supports. Each value string is "Description; " plus a
/// pipe-separated list of choices whose first entry is the default.
pub fn set_core_options() {
    let variables = core_option_variables();

    // The frontend copies the data during the call, so a stack array is fine.
    callbacks::environment(
        RETRO_ENVIRONMENT_SET_VARIABLES,
        variables.as_ptr() as *const _ as *mut c_void,
    );
}

/// The option list advertised to the frontend, terminated by a null entry.
fn core_option_variables() -> [retro_variable; 3] {
    [
        retro_variable {
            key: OPTION_DEBUG_LOGGING.as_ptr(),
            value: c"CPU/HLE Debug Logging; disabled|enabled".as_ptr(),
        },
        retro_variable {
            key: OPTION_VIRTUAL_KEYPAD.as_ptr(),
            value: c"Virtual Phone Keypad; disabled|enabled".as_ptr(),
        },
        // Terminator.
        retro_variable {
            key: ptr::null(),
            value: ptr::null(),
        },
    ]
}

/// Read a single core option value from the frontend by key.
///
/// Returns `None` if the option is unset or the frontend does not support
/// variables.
pub fn get_core_option(key: &CStr) -> Option<String> {
    let mut variable = retro_variable {
        key: key.as_ptr(),
        value: ptr::null(),
    };
    let ok = callbacks::environment(
        RETRO_ENVIRONMENT_GET_VARIABLE,
        &mut variable as *mut _ as *mut c_void,
    );
    if ok && !variable.value.is_null() {
        unsafe {
            CStr::from_ptr(variable.value)
                .to_str()
                .ok()
                .map(str::to_owned)
        }
    } else {
        None
    }
}

/// Ask the frontend whether any core option changed since the last query.
pub fn core_options_changed() -> bool {
    let mut updated = false;
    let ok = callbacks::environment(
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE,
        &mut updated as *mut _ as *mut c_void,
    );
    ok && updated
}

/// Parse the current frontend selections, falling back to defaults for any
/// option the frontend leaves unset or reports with an invalid value.
pub fn read_core_options(mut get: impl FnMut(&CStr) -> Option<String>) -> CoreOptions {
    let mut options = CoreOptions::default();
    if let Some(debug) = get(OPTION_DEBUG_LOGGING) {
        if debug == "enabled" {
            options.debug_logging = true;
        } else if debug == "disabled" {
            options.debug_logging = false;
        }
    }
    if let Some(keypad) = get(OPTION_VIRTUAL_KEYPAD) {
        if keypad == "enabled" {
            options.virtual_keypad = true;
        } else if keypad == "disabled" {
            options.virtual_keypad = false;
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a fake option getter that answers from a key-value map.
    fn fake_get<'a>(values: &'a [(&'a CStr, &'a str)]) -> impl FnMut(&CStr) -> Option<String> + 'a {
        move |key| {
            values
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, value)| value.to_string())
        }
    }

    #[test]
    fn variable_list_is_terminated_and_has_unique_keys() {
        let variables = core_option_variables();

        let mut keys = Vec::new();
        for variable in variables.iter().take(variables.len() - 1) {
            let key = unsafe { CStr::from_ptr(variable.key) }.to_str().unwrap();
            assert!(!key.is_empty(), "option key must not be empty");
            assert!(!keys.contains(&key), "duplicate option key: {key}");
            keys.push(key);
        }
        assert!(variables.last().unwrap().key.is_null());
        assert!(variables.last().unwrap().value.is_null());
    }

    #[test]
    fn unset_options_fall_back_to_defaults() {
        let options = read_core_options(fake_get(&[]));
        assert_eq!(options, CoreOptions::default());
    }

    #[test]
    fn frontend_values_override_defaults() {
        let options = read_core_options(fake_get(&[
            (OPTION_DEBUG_LOGGING, "enabled"),
            (OPTION_VIRTUAL_KEYPAD, "enabled"),
        ]));
        assert_eq!(
            options,
            CoreOptions {
                debug_logging: true,
                virtual_keypad: true,
            }
        );
    }

    #[test]
    fn invalid_values_fall_back_to_defaults() {
        let options = read_core_options(fake_get(&[
            (OPTION_DEBUG_LOGGING, "verbose"),
            (OPTION_VIRTUAL_KEYPAD, "sometimes"),
        ]));
        assert_eq!(options, CoreOptions::default());
    }

    #[test]
    fn value_strings_start_with_the_default_choice() {
        let variables = core_option_variables();
        for variable in variables.iter().take(variables.len() - 1) {
            let key = unsafe { CStr::from_ptr(variable.key) }.to_str().unwrap();
            let value = unsafe { CStr::from_ptr(variable.value) }.to_str().unwrap();
            let choices = value.split("; ").nth(1).unwrap();
            assert_eq!(
                choices.split('|').next().unwrap(),
                "disabled",
                "first choice of {key:?} must be its default"
            );
        }
    }
}
