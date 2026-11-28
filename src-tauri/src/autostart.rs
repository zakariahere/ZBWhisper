//! "Start with Windows": one value under the current user's `Run` key.
//!
//! Windows owns this state, so nothing about it is kept in the settings file: the
//! registry is asked every time. The value is named after the product, which is the
//! name the NSIS uninstaller deletes.

use std::path::Path;

use serde::Serialize;

/// Passed on the command line at sign-in, so the app stays in the tray.
pub const HIDDEN_FLAG: &str = "--hidden";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Windows will launch this very executable at sign-in.
    pub enabled: bool,
    /// False in development builds, which must not register their build-folder exe.
    pub available: bool,
}

/// True when this process was launched by the sign-in entry.
pub fn launched_hidden() -> bool {
    std::env::args().any(|arg| arg == HIDDEN_FLAG)
}

/// What Windows runs at sign-in.
fn command_line(exe: &Path) -> String {
    format!("\"{}\" {HIDDEN_FLAG}", exe.display())
}

/// Task Manager's "Startup apps" switch is a separate binary value: an even first byte
/// (or no value at all) means allowed, an odd one means the user turned the entry off.
fn approved(bytes: Option<&[u8]>) -> bool {
    bytes.and_then(|b| b.first()).map_or(true, |first| first % 2 == 0)
}

pub fn status() -> Status {
    Status { enabled: sys::is_enabled(), available: sys::AVAILABLE }
}

pub fn set(enabled: bool) -> anyhow::Result<Status> {
    anyhow::ensure!(sys::AVAILABLE, "starting with Windows is only offered by the installed app");
    if enabled {
        sys::enable()?;
    } else {
        sys::disable()?;
    }
    Ok(status())
}

#[cfg(windows)]
mod sys {
    use anyhow::Context;
    use winreg::enums::{RegType, HKEY_CURRENT_USER};
    use winreg::{RegKey, RegValue};

    use super::{approved, command_line};

    pub const AVAILABLE: bool = !cfg!(debug_assertions);

    const VALUE: &str = "ZBWhisper";

    /// The two keys involved. A struct so the tests can aim at a scratch key.
    pub struct Keys {
        pub run: &'static str,
        pub approved: &'static str,
    }

    pub const KEYS: Keys = Keys {
        run: r"Software\Microsoft\Windows\CurrentVersion\Run",
        approved: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
    };

    fn expected() -> anyhow::Result<String> {
        Ok(command_line(&std::env::current_exe().context("cannot find this executable")?))
    }

    pub fn is_enabled() -> bool {
        expected().is_ok_and(|command| is_enabled_in(&KEYS, &command))
    }

    pub fn enable() -> anyhow::Result<()> {
        enable_in(&KEYS, &expected()?)
    }

    pub fn disable() -> anyhow::Result<()> {
        disable_in(&KEYS)
    }

    /// On only if the entry points at `command` (an entry left by another copy of the
    /// app does not count) and Task Manager has not switched it off.
    pub fn is_enabled_in(keys: &Keys, command: &str) -> bool {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let registered = user.open_subkey(keys.run).and_then(|key| key.get_value::<String, _>(VALUE));
        let Ok(registered) = registered else { return false };
        let verdict = user.open_subkey(keys.approved).and_then(|key| key.get_raw_value(VALUE)).ok();
        registered.eq_ignore_ascii_case(command) && approved(verdict.as_ref().map(|v| &v.bytes[..]))
    }

    pub fn enable_in(keys: &Keys, command: &str) -> anyhow::Result<()> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (run, _) = user.create_subkey(keys.run).context("cannot open the startup list")?;
        run.set_value(VALUE, &command).context("cannot add ZBWhisper to the startup list")?;
        // Asking for it here overrides an earlier "Disabled" in Task Manager.
        if let Ok((verdicts, _)) = user.create_subkey(keys.approved) {
            let mut bytes = vec![0u8; 12];
            bytes[0] = 2;
            let _ = verdicts.set_raw_value(VALUE, &RegValue { bytes: bytes.into(), vtype: RegType::REG_BINARY });
        }
        Ok(())
    }

    pub fn disable_in(keys: &Keys) -> anyhow::Result<()> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok((verdicts, _)) = user.create_subkey(keys.approved) {
            let _ = verdicts.delete_value(VALUE);
        }
        let (run, _) = user.create_subkey(keys.run).context("cannot open the startup list")?;
        match run.delete_value(VALUE) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).context("cannot remove ZBWhisper from the startup list")
            }
            _ => Ok(()),
        }
    }
}

#[cfg(not(windows))]
mod sys {
    pub const AVAILABLE: bool = false;

    pub fn is_enabled() -> bool {
        false
    }
    pub fn enable() -> anyhow::Result<()> {
        Ok(())
    }
    pub fn disable() -> anyhow::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_quotes_the_path_and_asks_for_the_tray() {
        let line = command_line(Path::new(r"C:\Program Files\ZBWhisper\zbwhisper.exe"));
        assert_eq!(line, r#""C:\Program Files\ZBWhisper\zbwhisper.exe" --hidden"#);
    }

    #[test]
    fn task_manager_verdict() {
        assert!(approved(None), "no verdict means nobody switched it off");
        assert!(approved(Some(&[2, 0, 0, 0])));
        assert!(approved(Some(&[6, 0, 0, 0])));
        assert!(!approved(Some(&[3, 0, 0, 0])));
        assert!(!approved(Some(&[7, 0, 0, 0])));
        assert!(approved(Some(&[])));
    }

    /// The real registry calls, against a scratch key instead of the startup list.
    #[cfg(windows)]
    #[test]
    fn registry_roundtrip() {
        use winreg::enums::{RegType, HKEY_CURRENT_USER};
        use winreg::{RegKey, RegValue};

        const ROOT: &str = r"Software\ZBWhisper-autostart-test";
        let keys = sys::Keys {
            run: r"Software\ZBWhisper-autostart-test\Run",
            approved: r"Software\ZBWhisper-autostart-test\Approved",
        };
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let _ = user.delete_subkey_all(ROOT);
        let mine = r#""C:\Apps\ZBWhisper\zbwhisper.exe" --hidden"#;

        assert!(!sys::is_enabled_in(&keys, mine), "nothing registered yet");

        sys::enable_in(&keys, mine).unwrap();
        assert!(sys::is_enabled_in(&keys, mine));
        assert!(sys::is_enabled_in(&keys, &mine.to_uppercase()), "Windows paths ignore case");
        assert!(
            !sys::is_enabled_in(&keys, r#""C:\Elsewhere\zbwhisper.exe" --hidden"#),
            "an entry for another copy is not ours"
        );

        // Task Manager switches the entry off without deleting it.
        let (verdicts, _) = user.create_subkey(keys.approved).unwrap();
        let off = RegValue { bytes: vec![3u8, 0, 0, 0].into(), vtype: RegType::REG_BINARY };
        verdicts.set_raw_value("ZBWhisper", &off).unwrap();
        assert!(!sys::is_enabled_in(&keys, mine));

        sys::enable_in(&keys, mine).unwrap();
        assert!(sys::is_enabled_in(&keys, mine), "switching it on here wins over Task Manager");

        sys::disable_in(&keys).unwrap();
        assert!(!sys::is_enabled_in(&keys, mine));
        sys::disable_in(&keys).unwrap(); // already off is not an error

        user.delete_subkey_all(ROOT).unwrap();
    }
}
