use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const UNIT: &str = "browser-gpui-try.service";
const WANTS_DIR: &str = "graphical-session.target.wants";
const EXECUTABLE: &str = ".local/libexec/browser/bin/browser";

pub(super) fn read_enabled() -> Result<bool, String> {
    LoginStart::read_from_env()?.read_enabled()
}

pub(super) fn set_enabled(enabled: bool) -> Result<(), String> {
    LoginStart::read_from_env()?.set_enabled(enabled, Command::output)
}

enum LoginStart {
    Systemd { wants_link: PathBuf },
    Desktop { entry: PathBuf, executable: PathBuf },
}

impl LoginStart {
    fn read_from_env() -> Result<Self, String> {
        let home = env::var_os("HOME")
            .filter(|path| !path.is_empty())
            .ok_or("HOME is not set")?;
        let config = env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        Self::read_from_paths(Path::new(&home), config.as_deref())
    }

    fn read_from_paths(home: &Path, xdg_config: Option<&Path>) -> Result<Self, String> {
        let default_config = home.join(".config");
        let config = xdg_config
            .filter(|path| path.is_absolute())
            .unwrap_or(&default_config);
        let user_units = config.join("systemd/user");
        let unit = user_units.join(UNIT);
        if read_presence(&unit, fs::metadata(&unit))? {
            return Ok(Self::Systemd {
                wants_link: user_units.join(WANTS_DIR).join(UNIT),
            });
        }

        Ok(Self::Desktop {
            entry: config.join("autostart/browser.desktop"),
            executable: home.join(EXECUTABLE),
        })
    }

    fn read_enabled(&self) -> Result<bool, String> {
        match self {
            Self::Systemd { wants_link } => read_presence(wants_link, fs::read_link(wants_link)),
            Self::Desktop { entry, .. } => read_presence(entry, fs::symlink_metadata(entry)),
        }
    }

    fn set_enabled(
        &self,
        enabled: bool,
        run_systemctl: impl FnOnce(&mut Command) -> io::Result<Output>,
    ) -> Result<(), String> {
        if self.read_enabled()? == enabled {
            return Ok(());
        }
        match self {
            Self::Systemd { .. } => set_unit_enabled(enabled, run_systemctl),
            Self::Desktop { entry, executable } if enabled => {
                write_desktop_entry(entry, executable)
                    .map_err(|error| format!("write {}: {error}", entry.display()))
            }
            Self::Desktop { entry, .. } => fs::remove_file(entry)
                .map_err(|error| format!("remove {}: {error}", entry.display())),
        }
    }
}

fn read_presence<T>(path: &Path, result: io::Result<T>) -> Result<bool, String> {
    match result {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn set_unit_enabled(
    enabled: bool,
    run_systemctl: impl FnOnce(&mut Command) -> io::Result<Output>,
) -> Result<(), String> {
    let action = if enabled { "enable" } else { "disable" };
    let mut command = Command::new("systemctl");
    command.args(["--user", action, UNIT]);
    let describe = || format!("systemctl --user {action} {UNIT}");
    let output = run_systemctl(&mut command).map_err(|error| format!("{}: {error}", describe()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "{} ({}): {}",
        describe(),
        output.status,
        stderr.trim()
    ))
}

fn write_desktop_entry(entry: &Path, executable: &Path) -> io::Result<()> {
    let data = encode_desktop_entry(executable)?;
    let directory = entry.parent().expect("autostart entry has a parent");
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(data.as_bytes())?;
    file.persist_noclobber(entry)?;
    Ok(())
}

fn encode_desktop_entry(executable: &Path) -> io::Result<String> {
    let path = executable.to_str().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "executable path is not UTF-8")
    })?;
    // Escape the Exec argument first, then let KeyFile escape the enclosing string value.
    let arg = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    let desktop = glib::KeyFile::new();
    desktop.set_string("Desktop Entry", "Type", "Application");
    desktop.set_string("Desktop Entry", "Name", "Browser");
    desktop.set_string("Desktop Entry", "Exec", &format!("\"{arg}\""));
    Ok(desktop.to_data().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_uses_wants_link_and_toggles_only_the_unit() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("xdg-config");
        let unit_dir = config.join("systemd/user");
        fs::create_dir_all(&unit_dir).unwrap();
        let unit = unit_dir.join(UNIT);
        fs::write(
            &unit,
            "[Service]\nExecStart=/usr/bin/true\n[Install]\nWantedBy=graphical-session.target\n",
        )
        .unwrap();
        let wants_link = unit_dir.join(WANTS_DIR).join(UNIT);
        let login = LoginStart::read_from_paths(home.path(), Some(&config)).unwrap();

        assert!(!login.read_enabled().unwrap());
        for enabled in [true, false] {
            login
                .set_enabled(enabled, |command| {
                    command
                        .env_clear()
                        .env("SYSTEMD_OFFLINE", "1")
                        .env("HOME", home.path())
                        .env("XDG_CONFIG_HOME", &config)
                        .env("XDG_RUNTIME_DIR", home.path())
                        .output()
                })
                .unwrap();
            assert_eq!(wants_link.is_symlink(), enabled);
            let restarted = LoginStart::read_from_paths(home.path(), Some(&config)).unwrap();
            assert_eq!(restarted.read_enabled().unwrap(), enabled);
            assert!(!config.join("autostart/browser.desktop").exists());
        }
    }

    #[test]
    fn unreadable_registration_is_an_error_instead_of_disabled() {
        let read = |config: &Path| {
            LoginStart::read_from_paths(config, Some(config)).and_then(|login| login.read_enabled())
        };
        // A file in place of a directory makes the lookup fail with ENOTDIR, even for root.
        for blocked in ["systemd", "autostart"] {
            let config = tempfile::tempdir().unwrap();
            fs::write(config.path().join(blocked), "").unwrap();
            assert!(read(config.path()).unwrap_err().contains(blocked));
        }

        let config = tempfile::tempdir().unwrap();
        let unit_dir = config.path().join("systemd/user");
        fs::create_dir_all(&unit_dir).unwrap();
        fs::write(unit_dir.join(UNIT), "").unwrap();
        fs::write(unit_dir.join(WANTS_DIR), "").unwrap();
        assert!(read(config.path()).unwrap_err().contains(WANTS_DIR));
    }

    #[test]
    fn xdg_toggles_desktop_entry_with_stable_executable_and_no_arguments() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("browser home");
        let config = directory.path().join("xdg-config");
        let entry = config.join("autostart/browser.desktop");
        let login = LoginStart::read_from_paths(&home, Some(&config)).unwrap();
        let unexpected_systemctl = |_: &mut Command| panic!("systemctl used without the RM unit");

        assert!(!login.read_enabled().unwrap());
        login.set_enabled(true, unexpected_systemctl).unwrap();
        assert!(login.read_enabled().unwrap());
        let desktop = glib::KeyFile::new();
        desktop
            .load_from_file(&entry, glib::KeyFileFlags::NONE)
            .unwrap();
        let exec = desktop.string("Desktop Entry", "Exec").unwrap();
        let argv = glib::shell_parse_argv(exec.as_str()).unwrap();
        let executable = home.join(".local/libexec/browser/bin/browser");
        assert_eq!(argv, [executable.into_os_string()]);
        login.set_enabled(false, unexpected_systemctl).unwrap();
        assert!(!login.read_enabled().unwrap());
        assert!(!entry.exists());
    }
}
