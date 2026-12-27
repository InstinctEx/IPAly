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

const APPLICATIONS: &str = "/Applications/iOS";

#[derive(serde::Serialize)]
pub struct Wrapper {
    name: String,
    bundle_id: String,
    build: String,
    team: String,
    application: String,
    pub digest: String,
}

fn signed_identity(path: &Path) -> Result<(String, String)> {
    let output = Command::new("/usr/bin/codesign")
        .args(["--display", "--entitlements", "-", "--xml"])
        .arg(path)
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() <= 1024 * 1024,
        "Unable to verify this wrapper's signing identity"
    );
    let claims: plist::Dictionary = plist::from_bytes(&output.stdout)?;
    let value = |key: &str| {
        claims
            .get(key)
            .and_then(plist::Value::as_string)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .context("Missing development signature")
    };
    Ok((
        value("com.apple.developer.team-identifier")?,
        value("application-identifier")?,
    ))
}

// Only an exact IPAly wrapper with the expected relative link is manageable.
// An arbitrary .app or redirected path must never be treated as an old build.
fn inner(applications: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        name.ends_with(".app")
            && !name.starts_with('.')
            && !name.contains(['/', ':', '\\'])
            && !name.chars().any(char::is_control),
        "Invalid wrapper name"
    );
    let outer = applications.join(name);
    let rel = Path::new("Wrapper").join(name);
    for path in [
        applications,
        outer.as_path(),
        &outer.join("Wrapper"),
        &outer.join(&rel),
    ] {
        ensure!(
            path.symlink_metadata()?.is_dir(),
            "Unexpected wrapper directory"
        );
    }
    ensure!(
        fs::read_link(outer.join("WrappedBundle"))? == rel
            && fs::read_dir(&outer)?.count() == 2
            && fs::read_dir(outer.join("Wrapper"))?.count() == 1,
        "This is not a supported IPAly wrapper"
    );
    Ok(outer.join(rel))
}
pub fn review(name: &str) -> Result<Wrapper> {
    review_at(Path::new(APPLICATIONS), name)
}

fn review_at(root: &Path, name: &str) -> Result<Wrapper> {
    use std::os::unix::fs::MetadataExt;
    let inside = inner(root, name)?;
    let metadata = root.join(name).symlink_metadata()?;
    let info = inside.join("Info.plist");
    ensure!(
        info.symlink_metadata()?.is_file() && info.metadata()?.len() <= 1024 * 1024,
        "Invalid application metadata"
    );
    let bytes = fs::read(info)?;
    crate::check_structure(&bytes, "wrapper metadata")?;
    let dict: plist::Dictionary = plist::from_bytes(&bytes)?;
    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        .context("Missing application identifier")?
        .to_owned();
    let build = dict
        .get("CFBundleVersion")
        .and_then(plist::Value::as_string)
        .unwrap_or("Unknown")
        .to_owned();
    let (team, application) = signed_identity(&inside)?;
    ensure!(
        application
            .split_once('.')
            .is_some_and(|(_, id)| id == bundle_id),
        "Mismatched wrapper identity"
    );
    let digest = crate::workflow::hash_json(&(
        name,
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        &team,
        &application,
        &build,
    ))?;
    Ok(Wrapper {
        name: name.into(),
        bundle_id,
        build,
        team,
        application,
        digest,
    })
}
pub fn wrappers() -> Result<Vec<Wrapper>> {
    let root = Path::new(APPLICATIONS);
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    let mut result = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && let Ok(wrapper) = review(name)
        {
            result.push(wrapper);
        }
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(result)
}
pub(crate) fn install(app: &Path, replace: Option<&str>, suffix: Option<&str>) -> Result<PathBuf> {
    let filename = app
        .file_name()
        .and_then(|v| v.to_str())
        .context("Invalid app name")?;
    let name = if let Some(suffix) = suffix {
        ensure!(
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "Invalid suffix"
        );
        format!(
            "{}-{suffix}.app",
            filename
                .strip_suffix(".app")
                .context("Invalid app extension")?
        )
    } else {
        filename.to_string()
    };
    let expected = if let Some(token) = replace {
        let old = review(&name)?;
        ensure!(
            old.digest == token && signed_identity(app)? == (old.team, old.application),
            "The installed Mac app or signing team changed. Review again."
        );
        Some(token)
    } else {
        None
    };
    install_into(app, Path::new(APPLICATIONS), &name, expected)
}

fn install_into(
    app: &Path,
    applications: &Path,
    name: &str,
    replace: Option<&str>,
) -> Result<PathBuf> {
    let app_name = std::ffi::OsStr::new(name);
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
    let flags = if let Some(token) = replace {
        ensure!(
            review_at(applications, name)?.digest == token,
            "The target changed before replacement"
        );
        RenameFlags::EXCHANGE
    } else {
        RenameFlags::NOREPLACE
    };
    renameat_with(
        CWD,
        &outer_app_dir,
        CWD,
        &destination,
        flags,
    )
    .context("Cannot install in the iOS applications folder. Check the reviewed destination and permissions")?;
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
        let installed = install_into(&app, &root, "Example App.app", None)?;
        assert_eq!(
            fs::read_link(installed.join("WrappedBundle"))?,
            Path::new("Wrapper/Example App.app")
        );
        fs::create_dir(&app)?;
        assert!(install_into(&app, &root, "Example App.app", None).is_err());
        assert_eq!(
            fs::read(installed.join("WrappedBundle/Example"))?,
            b"signed"
        );
        assert_eq!(root.read_dir()?.count(), 1);
        assert!(inner(&root, "Example App.app")?.ends_with("Wrapper/Example App.app"));
        assert!(inner(&root, "../Example App.app").is_err());
        fs::write(installed.join("unrelated"), b"keep")?;
        assert!(inner(&root, "Example App.app").is_err());
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn replacement_requires_current_review() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("iOS");
        let name = "Fixture.app";
        let app = tmp.path().join(name);
        let claims = tmp.path().join("entitlements.plist");
        let mut entitlements = plist::Dictionary::new();
        entitlements.insert(
            "application-identifier".into(),
            "TEST.org.example.fixture".into(),
        );
        entitlements.insert("com.apple.developer.team-identifier".into(), "TEST".into());
        plist::to_file_xml(&claims, &entitlements)?;
        let stage = |build: &str| -> Result<()> {
            fs::create_dir(&app)?;
            fs::copy("/usr/bin/true", app.join("Fixture"))?;
            let mut info = plist::Dictionary::new();
            info.insert("CFBundleIdentifier".into(), "org.example.fixture".into());
            info.insert("CFBundleExecutable".into(), "Fixture".into());
            info.insert("CFBundleVersion".into(), build.into());
            plist::to_file_xml(app.join("Info.plist"), &info)?;
            ensure!(
                Command::new("/usr/bin/codesign")
                    .args(["--force", "--sign", "-", "--entitlements"])
                    .arg(&claims)
                    .arg(&app)
                    .status()?
                    .success(),
                "Fixture signing failed"
            );
            Ok(())
        };
        stage("1")?;
        install_into(&app, &root, name, None)?;
        let review = review_at(&root, name)?;
        stage("2")?;
        install_into(&app, &root, name, Some(&review.digest))?;
        stage("3")?;
        assert!(install_into(&app, &root, name, Some(&review.digest)).is_err());
        assert_eq!(review_at(&root, name)?.build, "2");
        Ok(())
    }

    #[test]
    fn rejects_redirected_destination() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("iOS");
        symlink(tmp.path(), &root)?;
        let app = tmp.path().join("Example.app");
        fs::create_dir(&app)?;
        assert!(install_into(&app, &root, "Example App.app", None).is_err());
        assert!(app.exists());
        Ok(())
    }
}
