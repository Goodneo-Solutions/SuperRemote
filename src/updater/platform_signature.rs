//! SuperRemote (SRM42): an update is installed only when the platform's own signature of the
//! downloaded file is Superroute's, on top of the list's two signatures and the SHA-256.

#[cfg(any(target_os = "macos", target_os = "windows"))]
use hbb_common::bail;
use hbb_common::ResultType;
use std::path::Path;

/// The Apple team of Superroute's Developer ID.
#[cfg(target_os = "macos")]
pub(crate) const APPLE_TEAM_ID: &str = "PB7CG5AT97";
/// The subject's common name of Superroute's Authenticode certificate.
#[cfg(target_os = "windows")]
const AUTHENTICODE_SUBJECT_CN: &str = "Superroute Inc.";

/// The team identifier `codesign -dv` reports, from its output.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn team_identifier(codesign_display: &str) -> Option<&str> {
    codesign_display
        .lines()
        .find_map(|line| line.trim().strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|team| !team.is_empty() && *team != "not set")
}

/// The CN of an X.500 subject as PowerShell prints it (`CN=…, O=…`).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn subject_common_name(subject: &str) -> Option<&str> {
    subject
        .split(',')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("CN="))
        .map(|cn| cn.trim_matches('"').trim())
}

/// A signed file (a .dmg or an .app) of Superroute's team, signature intact.
#[cfg(target_os = "macos")]
pub(crate) fn verify(path: &Path) -> ResultType<()> {
    use std::process::Command;
    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(path)
        .output()?;
    if !verify.status.success() {
        bail!(
            "The update's code signature is not valid: {}",
            String::from_utf8_lossy(&verify.stderr).trim()
        );
    }
    let display = Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=2"])
        .arg(path)
        .output()?;
    // codesign -d writes its report to stderr.
    let report = String::from_utf8_lossy(&display.stderr);
    match team_identifier(&report) {
        Some(team) if team == APPLE_TEAM_ID => Ok(()),
        Some(team) => bail!("The update is signed by another team: {}", team),
        None => bail!("The update is not signed with a Developer ID"),
    }
}

/// An executable whose Authenticode signature is valid and Superroute's.
#[cfg(target_os = "windows")]
pub(crate) fn verify(path: &Path) -> ResultType<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The path goes in as an environment variable, never into the script's text.
    let script = "$s = Get-AuthenticodeSignature -LiteralPath $env:SR_UPDATE_FILE; \
                  Write-Output $s.Status; Write-Output $s.SignerCertificate.Subject";
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("SR_UPDATE_FILE", path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let status = lines.next().unwrap_or_default();
    let subject = lines.next().unwrap_or_default();
    if status != "Valid" {
        bail!("The update's Authenticode signature is not valid: {}", status);
    }
    if subject_common_name(subject) != Some(AUTHENTICODE_SUBJECT_CN) {
        bail!("The update is signed by someone else: {}", subject);
    }
    Ok(())
}

/// Linux packages and Android APKs carry no platform signature of ours to check here: the .deb
/// rests on the list's signatures and its SHA-256, the APK also on Android's own check that an
/// update is signed with the installed app's key.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[allow(dead_code)]
pub(crate) fn verify(_path: &Path) -> ResultType<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_team_of_a_codesign_report() {
        let report = "Executable=/x\nIdentifier=ca.superroute.SuperRemote\nAuthority=Developer ID Application: Superroute Inc. (PB7CG5AT97)\nTeamIdentifier=PB7CG5AT97\n";
        assert_eq!(Some("PB7CG5AT97"), team_identifier(report));
        assert_eq!(None, team_identifier("Signature=adhoc\nTeamIdentifier=not set\n"));
        assert_eq!(None, team_identifier("Executable=/x\n"));
    }

    #[test]
    fn reads_the_common_name_of_a_subject() {
        assert_eq!(
            Some("Superroute Inc."),
            subject_common_name("CN=Superroute Inc., O=Superroute Inc., L=SAINT-JEROME, S=Québec, C=CA")
        );
        assert_eq!(Some("Other"), subject_common_name("O=Superroute Inc., CN=Other"));
        assert_eq!(None, subject_common_name("O=Superroute Inc."));
    }
}
