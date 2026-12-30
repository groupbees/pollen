//! The user's directories on this platform.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use pollen_core::config::{self, UserDirs};

/// The user's directories, for the core to resolve a scope with.
#[must_use]
pub fn current() -> UserDirs {
    UserDirs {
        home: dirs::home_dir(),
        xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
    }
}

/// Replace a leading `~` with the user's home directory.
#[must_use]
pub fn expand_home(path: &Path) -> PathBuf {
    config::expand_home(path, dirs::home_dir().as_deref())
}

/// The user-level config `--global` reads: `pollen/pollen.yaml` in the
/// user's configuration directory.
#[must_use]
pub fn global_config_path() -> PathBuf {
    user_config_dir(
        std::env::var_os("XDG_CONFIG_HOME"),
        dirs::home_dir(),
        dirs::config_dir(),
    )
    .join("pollen")
    .join("pollen.yaml")
}

/// The user's configuration directory: an absolute `$XDG_CONFIG_HOME` wins
/// everywhere (a relative one is ignored, as the XDG spec says), then the
/// platform's own directory on Windows (`%APPDATA%`), else `~/.config` — on
/// macOS too, where CLI tools follow XDG rather than `~/Library`.
///
/// It places pollen's own files. Where a client reads its configuration is
/// another rule, on purpose: `pollen_core::config` mirrors that client.
fn user_config_dir(
    xdg: Option<OsString>,
    home: Option<PathBuf>,
    platform: Option<PathBuf>,
) -> PathBuf {
    if let Some(xdg) = xdg.map(PathBuf::from).filter(|dir| dir.is_absolute()) {
        return xdg;
    }
    let fallback = if cfg!(windows) {
        platform
    } else {
        home.map(|home| home.join(".config"))
    };
    fallback.unwrap_or_else(|| PathBuf::from("."))
}

/// The user-level credentials file: `pollen/credentials.yaml` in the user's
/// configuration directory, beside the `--global` config.
#[must_use]
pub fn default_credentials_path() -> PathBuf {
    user_config_dir(
        std::env::var_os("XDG_CONFIG_HOME"),
        dirs::home_dir(),
        dirs::config_dir(),
    )
    .join("pollen")
    .join("credentials.yaml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_global_config_is_pollen_yaml_in_a_pollen_directory() {
        assert!(global_config_path().ends_with("pollen/pollen.yaml"));
    }

    #[test]
    fn an_absolute_xdg_config_home_wins() {
        let xdg = std::env::temp_dir().join("xdg");

        assert_eq!(
            user_config_dir(
                Some(xdg.clone().into_os_string()),
                Some(PathBuf::from("/home/me")),
                None
            ),
            xdg
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_xdg_config_home_is_ignored_for_dot_config() {
        assert_eq!(
            user_config_dir(
                Some(OsString::from("relative")),
                Some(PathBuf::from("/home/me")),
                Some(PathBuf::from("/home/me/Library/Application Support"))
            ),
            PathBuf::from("/home/me/.config")
        );
    }

    #[cfg(windows)]
    #[test]
    fn falls_back_to_appdata_on_windows() {
        let appdata = PathBuf::from(r"C:\Users\me\AppData\Roaming");

        assert_eq!(
            user_config_dir(
                None,
                Some(PathBuf::from(r"C:\Users\me")),
                Some(appdata.clone())
            ),
            appdata
        );
    }
}
