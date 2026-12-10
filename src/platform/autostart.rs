use super::registry;
use anyhow::Context;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "usage-meter";

fn current_exe() -> anyhow::Result<String> {
    let exe = std::env::current_exe().context("locating current executable")?;
    Ok(exe.to_string_lossy().into_owned())
}

/// Stored command line → executable path (strips surrounding quotes / trailing args).
fn exe_from_command(cmd: &str) -> &str {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest)
    } else {
        cmd
    }
}

/// Adds/removes `usage-meter` under HKCU\Software\Microsoft\Windows\CurrentVersion\Run.
pub fn set_enabled(enabled: bool) -> anyhow::Result<()> {
    if enabled {
        registry::write_string(RUN_KEY, VALUE, &format!("\"{}\"", current_exe()?))
    } else {
        registry::delete_value(RUN_KEY, VALUE)
    }
}

pub fn is_enabled() -> bool {
    let (Some(stored), Ok(exe)) = (registry::read_string(RUN_KEY, VALUE), current_exe()) else {
        return false;
    };
    exe_from_command(&stored).eq_ignore_ascii_case(&exe)
}

#[cfg(test)]
mod tests {
    use super::exe_from_command;

    #[test]
    fn parses_stored_command() {
        assert_eq!(exe_from_command(r#""C:\a b\x.exe""#), r"C:\a b\x.exe");
        assert_eq!(
            exe_from_command(r#""C:\a b\x.exe" --flag"#),
            r"C:\a b\x.exe"
        );
        assert_eq!(exe_from_command(r"C:\x.exe"), r"C:\x.exe");
    }
}
