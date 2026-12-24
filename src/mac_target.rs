//! Apple Silicon Macs have a separate provisioning UDID for iOS development.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::process::Command;

#[derive(Deserialize)]
struct HardwareReport {
    #[serde(rename = "SPHardwareDataType")]
    hardware: Vec<Hardware>,
}
#[derive(Deserialize)]
struct Hardware {
    #[serde(rename = "provisioning_UDID")]
    provisioning_udid: String,
}

fn parse(report: &[u8]) -> Result<String> {
    let report: HardwareReport =
        serde_json::from_slice(report).context("Mac provisioning information unavailable")?;
    ensure!(
        report.hardware.len() == 1,
        "Mac provisioning information unavailable"
    );
    let id = &report.hardware[0].provisioning_udid;
    ensure!(
        id.split_once('-').is_some_and(|(a, b)| a.len() == 8
            && b.len() == 16
            && a.bytes().chain(b.bytes()).all(|b| b.is_ascii_hexdigit())),
        "Mac provisioning identifier unavailable"
    );
    Ok(id.clone())
}

pub fn provisioning_udid() -> Result<String> {
    ensure!(
        cfg!(target_arch = "aarch64"),
        "An Apple silicon Mac is required"
    );
    let output = Command::new("/usr/sbin/system_profiler")
        .args(["SPHardwareDataType", "-json", "-timeout", "10"])
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() <= 65536,
        "Cannot read Mac provisioning information"
    );
    parse(&output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uses_provisioning_identifier_only() {
        let report = br#"{"SPHardwareDataType":[{"platform_UUID":"irrelevant","provisioning_UDID":"00000000-0000000000000000"}]}"#;
        assert_eq!(parse(report).unwrap(), "00000000-0000000000000000");
        assert!(parse(br#"{"SPHardwareDataType":[{"platform_UUID":"irrelevant"}]}"#).is_err());
    }
}

// Adapted from Impactor 2ba32ea, crates/plume_utils/src/device.rs,
// install_app_mac. Copyright 2025 Samara M. See desktop/Impactor-LICENSE.txt.
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

pub(crate) fn install(app: &Path) -> Result<PathBuf> {
    install_into(app, Path::new("/Applications/iOS"))
}

// The source is the private, verified signing stage, never the user's original.
fn install_into(app: &Path, applications: &Path) -> Result<PathBuf> {
    let app_name = app.file_name().context("Invalid app path")?;
    ensure!(
        !app_name.as_encoded_bytes().starts_with(b"."),
        "Hidden app names cannot be installed"
    );
    fs::create_dir_all(applications).context("Cannot create the iOS applications folder")?;
    ensure!(
        applications.symlink_metadata()?.is_dir(),
        "Expected an iOS applications directory"
    );
    let destination = applications.join(app_name);
    let stage = tempfile::tempdir_in(applications)
        .context("Cannot write to the iOS applications folder")?;
    let outer_app_dir = stage.path().join(app_name);
    let wrapper_dir = outer_app_dir.join("Wrapper");
    fs::create_dir_all(&wrapper_dir)?;
    fs::rename(app, wrapper_dir.join(app_name)).context("Cannot move signed app into wrapper. Use the same volume for temporary files and Applications")?;
    let wrapped_bundle_path = outer_app_dir.join("WrappedBundle");
    symlink(Path::new("Wrapper").join(app_name), wrapped_bundle_path)?;
    renameat_with(
        CWD,
        &outer_app_dir,
        CWD,
        &destination,
        RenameFlags::NOREPLACE,
    )
    .context("Cannot install in the iOS applications folder. Existing apps are never replaced")?;
    Ok(destination)
}

#[cfg(test)]
mod installation_tests {
    use super::*;
    #[test]
    fn wraps_signed_payload_and_protects_existing_apps() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("iOS");
        let app = tmp.path().join("Example App.app");
        fs::create_dir(&app)?;
        fs::write(app.join("Example"), b"signed")?;
        let installed = install_into(&app, &root)?;
        assert_eq!(
            fs::read_link(installed.join("WrappedBundle"))?,
            Path::new("Wrapper/Example App.app")
        );
        fs::create_dir(&app)?;
        assert!(install_into(&app, &root).is_err());
        assert_eq!(
            fs::read(installed.join("WrappedBundle/Example"))?,
            b"signed"
        );
        assert_eq!(root.read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn rejects_redirected_destination() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("iOS");
        symlink(tmp.path(), &root)?;
        let app = tmp.path().join("Example.app");
        fs::create_dir(&app)?;
        assert!(install_into(&app, &root).is_err());
        assert!(app.exists());
        Ok(())
    }
}
