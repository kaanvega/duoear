//! "Start with Windows": a value in HKCU\Software\Microsoft\Windows\CurrentVersion\Run.
//! Other platforms have no autostart; the checkbox is hidden there.

#[cfg(any(windows, test))]
use std::path::Path;

/// Name of the Run value.
pub const VALUE_NAME: &str = "DuoEar";

#[cfg(any(windows, test))]
/// The command line stored in the Run value: quoted exe path plus `--minimized`.
pub fn command_for(exe: &Path) -> String {
    format!("\"{}\" --minimized", exe.display())
}

#[cfg(any(windows, test))]
/// Whether a stored Run value points to `exe` (case-insensitive, like Windows paths).
pub fn value_matches(stored: &str, exe: &Path) -> bool {
    stored.trim().eq_ignore_ascii_case(&command_for(exe))
}

#[cfg(windows)]
mod imp {
    use super::*;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;

    pub const SUPPORTED: bool = true;
    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn exe() -> Result<std::path::PathBuf, String> {
        std::env::current_exe().map_err(|e| format!("could not read the program path: {e}"))
    }

    pub fn is_enabled_as(name: &str) -> bool {
        let Ok(exe) = exe() else { return false };
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_READ)
            .and_then(|k| k.get_value::<String, _>(name))
            .map(|v| value_matches(&v, &exe))
            .unwrap_or(false)
    }

    pub fn set_enabled_as(name: &str, on: bool) -> Result<(), String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        // The Run key is missing on a fresh profile until something creates it.
        let key = if on {
            hkcu.create_subkey_with_flags(RUN_KEY, KEY_SET_VALUE | KEY_READ).map(|(k, _)| k)
        } else {
            match hkcu.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE | KEY_READ) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                other => other,
            }
        }
        .map_err(|e| format!("could not open the registry: {e}"))?;
        if on {
            key.set_value(name, &command_for(&exe()?)).map_err(|e| format!("could not write to the registry: {e}"))
        } else {
            match key.delete_value(name) {
                Ok(()) => Ok(()),
                // Already gone is the state we want.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("could not delete from the registry: {e}")),
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub const SUPPORTED: bool = false;
    pub fn is_enabled_as(_name: &str) -> bool {
        false
    }
    pub fn set_enabled_as(_name: &str, _on: bool) -> Result<(), String> {
        Ok(())
    }
}

pub use imp::SUPPORTED;

/// The Run value exists and points to the running exe.
pub fn is_enabled() -> bool {
    imp::is_enabled_as(VALUE_NAME)
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    imp::set_enabled_as(VALUE_NAME, on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_the_path_and_starts_minimized() {
        let c = command_for(Path::new(r"C:\Program Files\DuoEar\duoear.exe"));
        assert_eq!(c, r#""C:\Program Files\DuoEar\duoear.exe" --minimized"#);
    }

    #[test]
    fn stored_value_must_point_to_this_exe() {
        let exe = Path::new(r"C:\Apps\duoear.exe");
        assert!(value_matches(r#""c:\apps\DUOEAR.exe" --minimized"#, exe));
        assert!(!value_matches(r#""C:\Other\duoear.exe" --minimized"#, exe));
        assert!(!value_matches(r#""C:\Apps\duoear.exe""#, exe), "without --minimized it is not our entry");
    }

    /// Real registry round trip, but under a different value name so the
    /// user's own "DuoEar" entry is never touched; the value is removed again.
    #[cfg(windows)]
    #[test]
    fn registry_round_trip_with_a_test_value_name() {
        const NAME: &str = "DuoEarUnitTest";
        imp::set_enabled_as(NAME, false).unwrap();
        assert!(!imp::is_enabled_as(NAME));
        imp::set_enabled_as(NAME, true).unwrap();
        let enabled = imp::is_enabled_as(NAME);
        imp::set_enabled_as(NAME, false).unwrap();
        assert!(enabled, "value written for the current exe must read back as enabled");
        assert!(!imp::is_enabled_as(NAME), "value must be gone again");
    }
}
