//! Menu bar "Install Command Line Tool…": links /usr/local/bin/stashling to this
//! executable (Queryfolio's installer, adapted). The administrator password is
//! asked for only when /usr/local/bin is not writable by the user.

use std::path::Path;
use std::process::{Command, Stdio};

pub const CLI_LINK_PATH: &str = "/usr/local/bin/stashling";
const EXISTS_EXIT_CODE: i32 = 3;

pub fn install() -> Result<String, String> {
    let executable = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|e| format!("Cannot locate the application: {e}"))?;
    // A quarantined app run from where it was downloaded gets a random path that
    // changes on the next launch, so a link to it would break.
    if executable.to_string_lossy().contains("/AppTranslocation/") {
        return Err("Move Stashling to the Applications folder, open it from there, and try again.".into());
    }
    let link = Path::new(CLI_LINK_PATH);
    if let Ok(metadata) = link.symlink_metadata() {
        if !metadata.file_type().is_symlink() {
            return Err(format!("{CLI_LINK_PATH} already exists and is not a symlink."));
        }
    }
    let script = install_script(&executable, link);
    let as_user = Command::new("/bin/sh")
        .arg("-c")
        .arg(&script)
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Cannot run sh: {e}"))?;
    if as_user.code() == Some(EXISTS_EXIT_CODE) {
        return Err(format!("{CLI_LINK_PATH} already exists and is not a symlink."));
    }
    if !as_user.success() {
        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(format!(
                "do shell script \"{}\" with administrator privileges",
                applescript_escape(&script)
            ))
            .output()
            .map_err(|e| format!("Cannot run osascript: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
    }
    Ok(format!(
        "{CLI_LINK_PATH} -> {}. Run `stashling --help` in a terminal.",
        executable.display()
    ))
}

/// Checks again inside the script: the password prompt can take long, and a
/// root `ln -sf` would delete a file that appeared meanwhile. Only an existing
/// symlink is replaced; a free path is linked without -f.
fn install_script(executable: &Path, link: &Path) -> String {
    let link = link.to_string_lossy();
    let directory = Path::new(link.as_ref())
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "/usr/local/bin".into());
    format!(
        "if [ -L {link_q} ]; then ln -sfn {target_q} {link_q}; elif [ -e {link_q} ]; then exit {EXISTS_EXIT_CODE}; else mkdir -p {dir_q} && ln -s {target_q} {link_q}; fi",
        dir_q = sh_quote(&directory),
        target_q = sh_quote(&executable.to_string_lossy()),
        link_q = sh_quote(&link),
    )
}

fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn applescript_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_quotes_paths_and_never_forces_over_a_regular_file() {
        // Act
        let script = install_script(
            Path::new("/Applications/It's \"S\".app/Contents/MacOS/stashling"),
            Path::new("/usr/local/bin/stashling"),
        );
        // Assert
        assert!(script.contains("'/Applications/It'\\''s \"S\".app/Contents/MacOS/stashling'"));
        assert!(script.contains("elif [ -e '/usr/local/bin/stashling' ]; then exit 3;"));
        assert!(script.contains("else mkdir -p '/usr/local/bin' && ln -s "));
    }

    #[test]
    fn script_runs_against_a_temp_dir() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("stashling-cli-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target");
        std::fs::write(&target, "x").unwrap();
        let link = dir.join("bin/stashling");
        let blocked = dir.join("file");
        std::fs::write(&blocked, "keep me").unwrap();
        let run = |link: &Path| {
            Command::new("/bin/sh").arg("-c").arg(install_script(&target, link)).status().unwrap()
        };
        // Act
        let created = run(&link);
        let replaced = run(&link);
        let refused = run(&blocked);
        // Assert
        assert!(created.success() && replaced.success());
        assert_eq!(std::fs::read_link(&link).unwrap(), target);
        assert_eq!(refused.code(), Some(EXISTS_EXIT_CODE));
        assert_eq!(std::fs::read_to_string(&blocked).unwrap(), "keep me");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
