//! Prepare an immutable snapshot, review it and require matching content to execute.
use crate::{package, sign, usb};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};
use tempfile::{NamedTempFile, TempDir};

#[derive(Clone, Serialize, Deserialize)]
pub struct Options {
    #[serde(
        default,
        skip_serializing_if = "crate::customize::Customization::is_default"
    )]
    pub customization: crate::customize::Customization,
    pub identity: String,
    pub device: Option<String>,
    #[serde(default)]
    pub wifi_refresh: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_renew: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_team: Option<String>,
    // Missing in legacy recipes which used the team's suffix.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub original_id: bool,
    pub separate: bool,
    pub remove_extensions: bool,
    #[serde(default)]
    pub remove_paths: Vec<String>,
}
pub struct Inputs {
    pub ipa: PathBuf,
    pub profiles: Vec<PathBuf>,
    pub libraries: Vec<PathBuf>,
    pub options: Options,
}

#[derive(Serialize)]
pub struct Review {
    pub selected_build: Option<String>,
    pub permissions: Vec<sign::PermissionReview>,
    pub inspected: Vec<String>,
    pub retained: Vec<String>,
    pub team: String,
    pub bundle_id: String,
    pub expires: i64,
    pub digest: String,
    pub input_digest: String,
    pub removed: Vec<String>,
    pub new_registrations: u32,
}

#[derive(Serialize)]
pub struct Receipt {
    pub installed_app: Option<PathBuf>,
    pub preparation_ms: u128,
    pub signing_ms: u128,
    pub installation_ms: u128,
    pub expires: i64,
    pub warning: Option<String>,
}

pub(crate) struct Stage {
    _tmp: TempDir,
    pub(crate) inputs: Inputs,
    pub(crate) source_digest: String,
    pub(crate) review: Review,
    source_id: Option<String>,
    app: PathBuf,
    prep: u128,
}

pub(crate) fn snapshot(src: &Path, dst: &Path, limit: u64) -> Result<String> {
    let mut file = File::open(src).context("Cannot read selected input")?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "Expected a regular file within size limit"
    );
    let mut out = File::create_new(dst)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    let mut total = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= limit, "Input grew during preparation");
        hash.update(&buffer[..n]);
        out.write_all(&buffer[..n])?;
    }
    ensure!(total == meta.len(), "Input changed during preparation");
    Ok(hex(hash.finalize().as_slice()))
}

type LibraryHashes = Vec<(String, String)>;
pub(crate) fn snapshot_libraries(
    root: &Path,
    sources: &[PathBuf],
) -> Result<(Vec<PathBuf>, LibraryHashes)> {
    ensure!(sources.len() <= 32, "Too many libraries");
    let mut files = vec![];
    let mut libs = vec![];
    let dir = root.join("libraries");
    fs::create_dir(&dir)?;
    for source in sources {
        let name = source
            .file_name()
            .and_then(|s| s.to_str())
            .context("Invalid library name")?
            .to_owned();
        let dest = dir.join(&name);
        libs.push((name, snapshot(source, &dest, 128 << 20)?));
        files.push(dest);
    }
    Ok((files, libs))
}
pub fn inspect_snapshot(ipa: &Path) -> Result<(crate::Inventory, String)> {
    let dir = tempfile::tempdir()?;
    fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let copy = dir.path().join("input.ipa");
    let hash = snapshot(ipa, &copy, 4 << 30)?;
    Ok((crate::inspect(io::BufReader::new(File::open(copy)?))?, hash))
}

pub fn library_digests(sources: &[PathBuf]) -> Result<Vec<String>> {
    let dir = tempfile::tempdir()?;
    fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let (_, libs) = snapshot_libraries(dir.path(), sources)?;
    libs.iter().map(hash_json).collect()
}

pub(crate) fn inspected(hash: &str, libs: &LibraryHashes) -> Result<Vec<String>> {
    let mut result = vec![hash.to_owned()];
    for item in libs {
        result.push(hash_json(item)?);
    }
    Ok(result)
}

// Shared by account preparation and signing, independent of the selected
// certificate, device, profiles and refresh consent.
pub(crate) fn input_digest(
    hash: &str,
    libs: &LibraryHashes,
    separate: bool,
    removed: &[String],
    personal_team: Option<&str>,
) -> Result<String> {
    hash_json(&(hash, libs, separate, removed, personal_team))
}

pub fn check_libraries(ipa: &Path, sources: &[PathBuf]) -> Result<Vec<String>> {
    ensure!((1..=32).contains(&sources.len()), "Select 1–32 libraries");
    let tmp = tempfile::tempdir()?;
    fs::set_permissions(
        tmp.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let copy = tmp.path().join("input.ipa");
    snapshot(ipa, &copy, 4 << 30)?;
    let inv = package::unpack(&copy, tmp.path(), false)?;
    let (libraries, _) = snapshot_libraries(tmp.path(), sources)?;
    package::validate(tmp.path(), &inv, false, &libraries)
}

pub(crate) fn stage(inputs: Inputs) -> Result<Stage> {
    stage_with_renewal(inputs, None)
}
pub(crate) fn stage_with_renewal(
    mut inputs: Inputs,
    renewal: Option<(&str, &str, &str)>,
) -> Result<Stage> {
    let start = Instant::now();
    let tmp = tempfile::tempdir()?;
    fs::set_permissions(
        tmp.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    let opt = &inputs.options;
    ensure!(
        !opt.remove_extensions || !opt.separate,
        "Choose one extension policy"
    );
    ensure!(
        inputs.libraries.len() <= 32 && (1..=257).contains(&inputs.profiles.len()),
        "Select 1–257 profiles and at most 32 libraries"
    );
    let ipa = tmp.path().join("input.ipa");
    let hash = snapshot(&inputs.ipa, &ipa, 4 << 30)?;
    inputs.ipa = ipa;
    let (libraries, libs) = snapshot_libraries(tmp.path(), &inputs.libraries)?;
    inputs.libraries = libraries;
    let input_digest = input_digest(
        &hash,
        &libs,
        opt.separate,
        &opt.remove_paths,
        opt.personal_team.as_deref(),
    )?;
    let input_digest = opt.customization.bind(input_digest)?;
    let inspected = inspected(&hash, &libs)?;
    let source_digest = hash_json(&(opt, hash, libs))?;
    let mut inv = package::unpack(&inputs.ipa, tmp.path(), opt.remove_extensions)?;
    ensure!(
        !opt.auto_renew
            || opt.personal_team.is_some()
            || opt.separate
            || opt.remove_extensions
            || inv
                .extensions
                .iter()
                .all(|ext| opt.remove_paths.contains(&ext.path)),
        "Apple Account renewal of an exact main profile requires removing retained extensions or using separate profiles"
    );
    let removed = package::omit(
        tmp.path(),
        &mut inv,
        opt.remove_extensions,
        &opt.remove_paths,
    )?;
    package::validate(tmp.path(), &inv, opt.remove_extensions, &inputs.libraries)?;
    let source_id = inv.app.info.bundle_id.clone();
    ensure!(
        opt.customization.suffix.is_none() || opt.personal_team.is_none() || opt.original_id,
        "Choose a custom suffix or the installed team suffix"
    );
    crate::customize::apply(tmp.path(), &mut inv, &opt.customization)?;
    if let Some(team) = &opt.personal_team {
        if opt.original_id {
            crate::portal::validate_bundle_ids(&crate::account::ids(&inv, true)?)?;
        } else {
            package::personal_copy(tmp.path(), &mut inv, team)?;
        }
    }
    if let Some((expected, team, bundle)) = renewal {
        ensure!(
            opt.auto_renew
                && source_digest == expected
                && inv.app.info.bundle_id.as_deref() == Some(bundle),
            "Saved inputs changed. Review the app again"
        );
        let ids = crate::account::ids(&inv, opt.separate)?;
        let dir = tmp.path().join("renewed");
        fs::create_dir(&dir)?;
        let device = opt
            .device
            .as_deref()
            .context("Reconnect your saved device")?;
        ensure!(
            usb::reachable(device, opt.wifi_refresh)?,
            "Reconnect your saved device"
        );
        inputs.profiles = crate::account::renew(team, device, &ids, &opt.identity, &dir)?;
    }
    let mut profiles = vec![];
    for (n, source) in inputs.profiles.iter_mut().enumerate() {
        let dest = tmp.path().join(format!("{n}.mobileprovision"));
        profiles.push(snapshot(source, &dest, 4 << 20)?);
        *source = dest;
    }
    let app = tmp.path().join(&inv.app.path);
    let summary = sign::preview(
        &app,
        &opt.identity,
        &inputs.profiles,
        opt.device.as_deref(),
        sign::Signing {
            separate: opt.separate,
            personal_team: opt.personal_team.as_deref(),
            debug: opt.customization.debug,
            source_id: source_id.as_deref(),
            previous: None,
        },
    )?;
    let bundle_id = inv.app.info.bundle_id.context("Missing bundle ID")?;
    let digest = hash_json(&(&source_digest, profiles, &summary))?;
    Ok(Stage {
        source_id,
        inputs,
        app,
        _tmp: tmp,
        source_digest,
        review: Review {
            selected_build: inv.app.info.build,
            permissions: summary.permissions,
            retained: inv.extensions.into_iter().map(|b| b.path).collect(),
            inspected,
            team: summary.team,
            bundle_id,
            expires: summary.expires,
            digest,
            input_digest,
            removed,
            new_registrations: 0,
        },
        prep: start.elapsed().as_millis(),
    })
}

pub(crate) fn hash_json(value: &impl Serialize) -> Result<String> {
    Ok(hex(Sha256::digest(serde_json::to_vec(value)?).as_slice()))
}

pub fn preflight(inputs: Inputs) -> Result<Review> {
    Ok(stage(inputs)?.review)
}

pub(crate) fn publish(source: &Path, out: &Path) -> Result<()> {
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = NamedTempFile::new_in(parent)?;
    io::copy(&mut File::open(source)?, &mut tmp)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(out)
        .context("Choose a new output file. Existing files are never replaced")?;
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Destination<'a> {
    Export(&'a Path),
    Mac(Option<&'a str>),
    Phone(Option<&'a str>, bool),
}

pub fn execute(
    inputs: Inputs,
    confirm: &str,
    destination: Destination<'_>,
    remember: bool,
) -> Result<Receipt> {
    if matches!(destination, Destination::Mac(_)) {
        ensure!(
            !remember && !inputs.options.wifi_refresh && !inputs.options.auto_renew,
            "Refresh is available only for iPhone"
        );
        ensure!(
            inputs.options.device.as_deref()
                == Some(crate::mac_target::provisioning_udid()?.as_str()),
            "Review this Mac again"
        );
    }
    let stage = stage(inputs)?;
    ensure!(
        stage.review.digest == confirm,
        "Inputs or options changed. Review again"
    );
    if matches!(destination, Destination::Phone(..)) {
        let _guard = crate::refresh::lock()?;
        return finish(stage, destination, remember, false);
    }
    finish(stage, destination, false, false)
}
pub(crate) fn finish(
    s: Stage,
    destination: Destination<'_>,
    remember: bool,
    update_only: bool,
) -> Result<Receipt> {
    let opt = &s.inputs.options;
    let mut previous = None;
    if let Destination::Phone(update_from, allow_reset) = destination {
        let device = opt.device.as_ref().context("Select a USB device")?;
        ensure!(
            usb::reachable(device, update_only && opt.wifi_refresh)?,
            "Reconnect the selected device"
        );
        if !update_only {
            ensure!(
                usb::installed_build(device, &s.review.bundle_id)?.as_deref() == update_from,
                "The installed app changed. Review the selected IPA again."
            );
        }
        if update_only || update_from.is_some() {
            let storage = usb::installed_storage(
                device,
                &s.review.bundle_id,
                update_only && opt.wifi_refresh,
            )?;
            storage.check_owner(&s.review.team, &s.review.bundle_id)?;
            previous = Some((storage, allow_reset && !update_only));
        }
    }
    let start = Instant::now();
    let summary = sign::sign(
        &s.app,
        &opt.identity,
        &s.inputs.profiles,
        opt.device.as_deref(),
        sign::Signing {
            separate: opt.separate,
            personal_team: opt.personal_team.as_deref(),
            debug: opt.customization.debug,
            source_id: s.source_id.as_deref(),
            previous: previous.as_ref().map(|(storage, allow)| (storage, *allow)),
        },
    )?;
    ensure!(
        summary.team == s.review.team && summary.expires == s.review.expires,
        "Profile changed"
    );
    let archive = s._tmp.path().join("signed.ipa");
    if !matches!(destination, Destination::Mac(_)) {
        package::pack(s._tmp.path(), &archive)?;
    }
    let signing_ms = start.elapsed().as_millis();
    let start = Instant::now();
    let mut installed_app = None;
    match destination {
        Destination::Export(path) => publish(&archive, path)?,
        Destination::Mac(replace) => {
            installed_app = Some(crate::mac_target::install(
                &s.app,
                replace,
                opt.customization.suffix.as_deref(),
            )?)
        }
        Destination::Phone(update_from, _) => {
            usb::confirm_transfer()?;
            crate::refresh::pause(&s)?;
            usb::install(
                opt.device.as_deref().context("Missing device")?,
                &archive,
                update_only,
                opt.wifi_refresh,
                update_from,
            )?;
        }
    }
    let installation_ms = if matches!(destination, Destination::Export(_)) {
        0
    } else {
        start.elapsed().as_millis()
    };
    let warning = if remember && crate::refresh::save(&s).is_err() {
        Some("Installation succeeded but refresh storage failed. Check free space and remove any outdated recipe.".into())
    } else {
        None
    };
    Ok(Receipt {
        installed_app,
        preparation_ms: s.prep,
        signing_ms,
        installation_ms,
        expires: summary.expires,
        warning,
    })
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_never_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("input.ipa");
        let out = dir.path().join("signed.ipa");
        fs::write(&src, "before")?;
        publish(&src, &out)?;
        fs::write(&src, "after")?;
        assert!(publish(&src, &out).is_err());
        assert_eq!(fs::read(&out)?, b"before");
        Ok(())
    }
    #[test]
    fn account_and_signing_input_fingerprint_detects_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let lib = dir.path().join("Example.dylib");
        fs::write(&lib, b"original")?;
        let first = tempfile::tempdir()?;
        let (_, hashes) = snapshot_libraries(first.path(), std::slice::from_ref(&lib))?;
        let digest = input_digest("ipa", &hashes, false, &[], None)?;
        assert_ne!(
            digest,
            input_digest("ipa", &hashes, false, &[], Some("TEAM123456"))?
        );
        assert_eq!(digest, input_digest("ipa", &hashes, false, &[], None)?);
        assert_ne!(digest, input_digest("new ipa", &hashes, false, &[], None)?);
        assert_ne!(digest, input_digest("ipa", &hashes, true, &[], None)?);
        assert_ne!(
            digest,
            input_digest("ipa", &hashes, false, &["extension".into()], None)?
        );
        fs::write(&lib, b"changed!")?;
        let second = tempfile::tempdir()?;
        let (_, changed) = snapshot_libraries(second.path(), &[lib])?;
        assert_ne!(digest, input_digest("ipa", &changed, false, &[], None)?);
        Ok(())
    }
    #[test]
    fn source_and_device_are_bound_to_the_review() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source");
        fs::write(&path, "original")?;
        let first = snapshot(&path, &dir.path().join("one"), 100)?;
        fs::write(&path, "replacement")?;
        let second = snapshot(&path, &dir.path().join("two"), 100)?;
        assert_ne!(first, second);
        assert_ne!(hash_json(&(&first, "a"))?, hash_json(&(&first, "b"))?);
        assert!(snapshot(&path, &dir.path().join("three"), 2).is_err());
        assert_eq!(fs::read(dir.path().join("one"))?, b"original");
        Ok(())
    }
}
