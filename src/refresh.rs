//! Local snapshots for manual and scheduled USB upgrades.
use crate::{
    sign, usb,
    workflow::{self, Inputs, Options, Receipt, Stage, hash_json},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
pub struct Recipe {
    key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build: Option<String>,
    bundle_id: String,
    device: String,
    expires: i64,
    team: String,
    options: Options,
    source_digest: String,
    digest: String,
    profiles: usize,
    libraries: Vec<String>,
    #[serde(default)]
    paused: bool,
}

fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("HOME").context("Missing home directory")?,
    ))
}
fn root() -> Result<PathBuf> {
    let root = home()?.join("Library/Application Support/IPA Inspect/Recipes");
    fs::create_dir_all(&root)?;
    ensure!(root.symlink_metadata()?.is_dir(), "Invalid recipe storage");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    Ok(root)
}
pub(crate) fn lock() -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root()?.join(".lock"))?;
    file.try_lock()
        .context("An installation or refresh is in progress")?;
    Ok(file)
}
fn path(key: &str) -> Result<PathBuf> {
    ensure!(
        key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid recipe key"
    );
    Ok(root()?.join(key))
}
fn load(key: &str) -> Result<Recipe> {
    let dir = path(key)?;
    ensure!(dir.symlink_metadata()?.is_dir(), "Invalid recipe");
    let record = dir.join("recipe.json");
    let meta = record.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 4 << 20,
        "Invalid recipe file"
    );
    let r: Recipe = serde_json::from_reader(File::open(record)?)?;
    ensure!(
        r.key == key
            && r.key == hash_json(&(&r.device, &r.bundle_id))?
            && r.options.device.as_ref() == Some(&r.device)
            && (1..=257).contains(&r.profiles)
            && r.libraries.len() <= 32
            && r.libraries
                .iter()
                .all(|n| Path::new(n).file_name() == Some(n.as_ref())),
        "Invalid saved settings"
    );
    Ok(r)
}
fn write(dir: &Path, r: &Recipe) -> Result<()> {
    let file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&file, r)?;
    file.as_file().sync_all()?;
    file.persist(dir.join("recipe.json"))?;
    Ok(())
}
#[derive(Serialize)]
pub struct Entry {
    #[serde(flatten)]
    pub recipe: Recipe,
    revision: String,
}

#[derive(Default, Serialize)]
pub struct Listing {
    pub items: Vec<Entry>,
    pub unreadable: usize,
}

impl Listing {
    pub(crate) fn using_identity(&self, identity: &str) -> Option<usize> {
        (self.unreadable == 0).then(|| {
            self.items
                .iter()
                .filter(|entry| entry.recipe.options.identity.eq_ignore_ascii_case(identity))
                .count()
        })
    }
}

pub fn list() -> Result<Listing> {
    let mut listing = Listing::default();
    for dir in fs::read_dir(root()?)? {
        let name = match dir {
            Ok(dir) => dir.file_name(),
            Err(_) => {
                listing.unreadable += 1;
                continue;
            }
        };
        let key = name.to_string_lossy();
        if key.starts_with('.') {
            continue;
        }
        match load(&key) {
            Ok(recipe) => listing.items.push(Entry {
                revision: hash_json(&recipe)?,
                recipe,
            }),
            Err(_) => listing.unreadable += 1,
        }
    }
    listing.items.sort_by_key(|r| r.recipe.expires);
    Ok(listing)
}

// The caller holds the same lock as pause/save and the scheduler. A device
// and bundle key can refer to an entirely different build after review.
fn reviewed(key: &str, revision: &str) -> Result<Recipe> {
    let recipe = load(key).context("Saved app unavailable. Reload Saved apps.")?;
    ensure!(
        hash_json(&recipe)? == revision,
        "Saved app changed. Review it again."
    );
    Ok(recipe)
}
pub fn forget(key: &str, revision: &str) -> Result<()> {
    let _guard = lock()?;
    reviewed(key, revision)?;
    fs::remove_dir_all(path(key)?)?;
    Ok(())
}
fn key(s: &Stage) -> Result<String> {
    hash_json(&(&s.inputs.options.device, &s.review.bundle_id))
}
pub(crate) fn pause(s: &Stage) -> Result<()> {
    let k = key(s)?;
    let dir = path(&k)?;
    if dir.exists() {
        let mut r = load(&k)?;
        r.paused = true;
        write(&dir, &r)?;
    }
    Ok(())
}

pub(crate) fn save(s: &Stage) -> Result<()> {
    let k = key(s)?;
    let final_dir = path(&k)?;
    let tmp = tempfile::tempdir_in(root()?)?;
    let dir = tmp.path();
    fs::copy(&s.inputs.ipa, dir.join("input.ipa"))?;
    for (i, p) in s.inputs.profiles.iter().enumerate() {
        fs::copy(p, dir.join(format!("{i}.mobileprovision")))?;
    }
    let mut libraries = vec![];
    fs::create_dir(dir.join("libraries"))?;
    for p in &s.inputs.libraries {
        let name = p
            .file_name()
            .and_then(|v| v.to_str())
            .context("Missing filename")?;
        fs::copy(p, dir.join("libraries").join(name))?;
        libraries.push(name.to_string());
    }
    let recipe = Recipe {
        key: k,
        build: s.review.selected_build.clone(),
        bundle_id: s.review.bundle_id.clone(),
        device: s.inputs.options.device.clone().context("Missing device")?,
        expires: s.review.expires,
        team: s.review.team.clone(),
        options: s.inputs.options.clone(),
        source_digest: s.source_digest.clone(),
        digest: s.review.digest.clone(),
        profiles: s.inputs.profiles.len(),
        libraries,
        paused: false,
    };
    write(dir, &recipe)?;
    let old = tempfile::tempdir_in(root()?)?;
    let backup = old.path().join("previous");
    if final_dir.exists() {
        fs::rename(&final_dir, &backup)?;
    }
    if let Err(e) = fs::rename(dir, &final_dir) {
        if backup.exists() {
            fs::rename(backup, final_dir)?;
        }
        return Err(e.into());
    }
    Ok(())
}
pub fn refresh(key: &str, revision: &str, profiles: Vec<PathBuf>) -> Result<Receipt> {
    let _guard = lock()?;
    renew(reviewed(key, revision)?, profiles, false)
}
fn renew(r: Recipe, mut profiles: Vec<PathBuf>, automatic: bool) -> Result<Receipt> {
    let dir = path(&r.key)?;
    let direct = profiles.is_empty() && r.options.auto_renew;
    let replacement = !profiles.is_empty() || direct;
    if profiles.is_empty() {
        profiles = (0..r.profiles)
            .map(|i| dir.join(format!("{i}.mobileprovision")))
            .collect();
    }
    let s = workflow::stage_with_renewal(
        Inputs {
            ipa: dir.join("input.ipa"),
            options: r.options,
            profiles,
            libraries: r
                .libraries
                .iter()
                .map(|n| dir.join("libraries").join(n))
                .collect(),
        },
        direct.then_some((&r.source_digest, &r.team, &r.bundle_id)),
    )?;
    ensure!(
        s.source_digest == r.source_digest
            && s.review.team == r.team
            && s.review.bundle_id == r.bundle_id,
        "Recipe inputs changed. Review the app again"
    );
    ensure!(
        replacement || s.review.digest == r.digest,
        "Stored profiles changed"
    );
    require_new_expiry(automatic, direct, r.paused, r.expires, s.review.expires)?;
    let mut receipt = workflow::finish(s, workflow::Destination::Phone(None, false), true, true)?;
    if receipt.expires <= r.expires && receipt.warning.is_none() {
        receipt.warning =
            Some("The profile expiry did not advance. Choose a newer profile to extend it.".into());
    }
    Ok(receipt)
}

fn require_new_expiry(
    automatic: bool,
    direct: bool,
    paused: bool,
    previous: i64,
    current: i64,
) -> Result<()> {
    ensure!(!automatic || !paused, "Review the paused recipe manually");
    ensure!(
        !(automatic || direct) || current > previous,
        Attention::Unchanged
    );
    Ok(())
}

fn newer(r: &Recipe) -> Result<PathBuf> {
    ensure!(r.profiles == 1, "Choose renewed profiles manually");
    let mut best = None;
    let mut expires = r.expires;
    for folder in [
        "Library/Developer/Xcode/UserData/Provisioning Profiles",
        "Library/MobileDevice/Provisioning Profiles",
    ] {
        let Ok(entries) = fs::read_dir(home()?.join(folder)) else {
            continue;
        };
        for entry in entries.take(512).flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|s| s == "mobileprovision")
                && entry.file_type()?.is_file()
            {
                match sign::candidate(&path, &r.options.identity, &r.device, &r.team, &r.bundle_id)
                {
                    Ok(next) if next > expires => {
                        best = Some(path);
                        expires = next;
                    }
                    Err(error) if error.is::<Attention>() => return Err(error),
                    _ => {}
                }
            }
        }
    }
    best.ok_or_else(|| Attention::Unchanged.into())
}
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum Attention {
    #[error("Unlock the login Keychain and allow IPAly to access its saved session.")]
    Unlock,
    #[error("Sign in again using your selected authentication provider.")]
    SignIn,
    #[error("Provider setup changed. Sign out, review your selected provider and sign in again.")]
    Provider,
    #[error("Apple or local storage returned no newer profile. No installation was attempted.")]
    Unchanged,
    #[error("Signing tool timed out. Check Keychain access before retrying.")]
    Timeout,
}

// Keep only aggregate outcomes. Never persist raw helper errors, account
// details, app identifiers, device names or provisioning metadata here.
#[derive(Serialize, Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(default)]
struct CheckSummary {
    needs_unlock: usize,
    sign_in: usize,
    provider_changed: usize,
    unchanged: usize,
    timed_out: usize,
    unreadable: usize,
    checked_at: u64,
    refreshed: usize,
    disconnected: usize,
    failed: usize,
    paused: usize,
}

const LAST_CHECK: &str = ".last-check.json";
fn write_summary(dir: &Path, summary: &CheckSummary) -> Result<()> {
    let file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&file, summary)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(LAST_CHECK))?;
    Ok(())
}

// The interaction guard applies only to this process. Do not start
// external signing tools if the default Keychain is locked or unavailable.
fn default_keychain_unlocked() -> bool {
    unsafe extern "C" {
        fn SecKeychainGetStatus(keychain: *const std::ffi::c_void, status: *mut u32) -> i32;
    }
    const UNLOCKED: u32 = 1;
    let mut status = 0;
    // SAFETY: Security.framework accepts null for the default Keychain.
    // The out parameter points to a live SecKeychainStatus (UInt32).
    let result = unsafe { SecKeychainGetStatus(std::ptr::null(), &mut status) };
    result == 0 && status & UNLOCKED != 0
}

pub fn check_due() -> Result<()> {
    let _guard = lock()?;
    // This guard is process-wide. Only the standalone check-due process
    // uses it, never an interactive refresh.
    let quiet = security_framework::os::macos::keychain::SecKeychain::disable_user_interaction();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut summary = CheckSummary {
        checked_at: now,
        ..CheckSummary::default()
    };
    let deadline = now as i64 + 48 * 3600;
    let recipes = match list() {
        Ok(recipes) => recipes,
        Err(error) => {
            summary.failed += 1;
            write_summary(&root()?, &summary)?;
            return Err(error);
        }
    };
    visit_due(recipes, deadline, &mut summary, |r| {
        if !usb::reachable(&r.device, r.options.wifi_refresh)? {
            return Ok(false);
        }
        ensure!(
            quiet.is_ok() && default_keychain_unlocked(),
            Attention::Unlock
        );
        let receipt = if r.options.auto_renew {
            renew(r, vec![], true)?
        } else {
            let profile = newer(&r)?;
            renew(r, vec![profile], true)?
        };
        ensure!(receipt.warning.is_none(), "Review saved app storage");
        Ok(true)
    });
    write_summary(&root()?, &summary)?;
    ensure!(
        summary.failed == 0,
        "One or more refreshes require attention. Review Saved apps."
    );
    Ok(())
}

fn visit_due(
    list: Listing,
    deadline: i64,
    summary: &mut CheckSummary,
    mut attempt: impl FnMut(Recipe) -> Result<bool>,
) {
    summary.unreadable = list.unreadable;
    summary.failed += list.unreadable;
    for entry in list.items {
        let r = entry.recipe;
        if r.paused {
            summary.paused += 1;
            continue;
        }
        if r.expires > deadline {
            continue;
        }
        match attempt(r) {
            Ok(true) => summary.refreshed += 1,
            Ok(false) => summary.disconnected += 1,
            Err(error) => {
                summary.failed += 1;
                match error.downcast_ref::<Attention>() {
                    Some(Attention::SignIn) => summary.sign_in += 1,
                    Some(Attention::Unlock) => summary.needs_unlock += 1,
                    Some(Attention::Provider) => summary.provider_changed += 1,
                    Some(Attention::Unchanged) => summary.unchanged += 1,
                    Some(Attention::Timeout) => summary.timed_out += 1,
                    None => {}
                }
            }
        }
    }
}

#[derive(Serialize)]
pub struct Schedule {
    enabled: bool,
    needs_repair: bool,
    last: Option<CheckSummary>,
}

fn points_here(file: &Path, program: &Path) -> bool {
    if !file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 65536)
    {
        return false;
    }
    let Ok(dict) = plist::from_file::<_, plist::Dictionary>(file) else {
        return false;
    };
    dict.get("Label").and_then(plist::Value::as_string) == Some(LABEL)
        && dict.get("StartInterval").and_then(plist::Value::as_unsigned_integer) == Some(3600)
        && dict.get("RunAtLoad").and_then(plist::Value::as_boolean) == Some(true)
        && dict.get("ProgramArguments").and_then(plist::Value::as_array).is_some_and(|args|
            matches!(args.as_slice(), [plist::Value::String(path), plist::Value::String(action)] if action=="check-due" && Path::new(path) == program && program.is_file()))
}

fn job_data(program: &Path) -> Result<plist::Dictionary> {
    let mut job = plist::Dictionary::new();
    job.insert("Label".into(), LABEL.into());
    job.insert(
        "ProgramArguments".into(),
        plist::Value::Array(vec![
            program.to_str().context("Unsupported helper path")?.into(),
            "check-due".into(),
        ]),
    );
    job.insert("StartInterval".into(), 3600i64.into());
    job.insert("RunAtLoad".into(), true.into());
    Ok(job)
}

const LABEL: &str = "local.sideloader.ipa-inspect.refresh";
fn launchctl(args: &[&str]) -> Result<bool> {
    Ok(Command::new("/bin/launchctl")
        .args(args)
        .output()?
        .status
        .success())
}

pub fn schedule(action: &str) -> Result<Schedule> {
    let dir = home()?.join("Library/LaunchAgents");
    let file = dir.join(format!("{LABEL}.plist"));
    let uid = Command::new("/usr/bin/id").arg("-u").output()?;
    let gui = format!("gui/{}", std::str::from_utf8(&uid.stdout)?.trim());
    let service = format!("{gui}/{LABEL}");
    let running = launchctl(&["print", &service])?;
    let program = std::env::current_exe()?;
    let enabled = running && points_here(&file, &program);
    let status = Schedule {
        enabled,
        needs_repair: !enabled && (running || file.exists()),
        last: fs::read(root()?.join(LAST_CHECK))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok()),
    };
    match action {
        "status" => return Ok(status),
        "retry" => {
            // Kick only a healthy, previously authorized job. No -k flag:
            // a wake or USB reconnect must never interrupt a running transfer.
            if enabled && lock().is_ok() {
                ensure!(
                    launchctl(&["kickstart", &service])?,
                    "Could not start background checks"
                );
            }
            return Ok(status);
        }
        "enable" | "repair" if enabled => return Ok(status),
        "enable" => ensure!(
            !status.needs_repair,
            "Use Repair to update the background helper path"
        ),
        "repair" => ensure!(status.needs_repair, "No existing schedule to repair"),
        "disable" => {}
        _ => anyhow::bail!("Expected enable, disable, repair, retry or status"),
    }
    // Never unload a LaunchAgent while it is transferring an app.
    let guard = lock()?;
    if running {
        ensure!(
            launchctl(&["bootout", &service])?,
            "Cannot stop background checks"
        );
    }
    if action == "disable" {
        if file.exists() {
            fs::remove_file(file)?;
        }
        return Ok(Schedule {
            enabled: false,
            needs_repair: false,
            ..status
        });
    }
    fs::create_dir_all(&dir)?;
    let job = job_data(&program)?;
    let temp = tempfile::NamedTempFile::new_in(&dir)?;
    plist::to_writer_xml(&temp, &job)?;
    temp.persist(&file)?;
    drop(guard);
    if !launchctl(&[
        "bootstrap",
        &gui,
        file.to_str().context("Unsupported LaunchAgent path")?,
    ])? {
        if action == "enable" {
            fs::remove_file(file)?;
        }
        anyhow::bail!("Cannot enable checks. Check Login Items & Extensions in System Settings")
    }
    Ok(Schedule {
        enabled: true,
        needs_repair: false,
        ..status
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn detect_moved_or_missing_background_helper() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("job.plist");
        let binary = dir.path().join("helper");
        let old = dir.path().join("old");
        std::fs::write(&binary, b"fixture")?;
        assert!(!super::points_here(&file, &binary));
        plist::to_file_xml(&file, &super::job_data(&old)?)?;
        assert!(!super::points_here(&file, &binary));
        plist::to_file_xml(&file, &super::job_data(&binary)?)?;
        assert!(super::points_here(&file, &binary));
        std::fs::remove_file(binary.clone())?;
        assert!(!super::points_here(&file, &binary));
        Ok(())
    }

    #[test]
    fn last_check_replaces_previous_outcome_without_identifiers() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut status = super::CheckSummary {
            checked_at: 123,
            failed: 1,
            ..Default::default()
        };
        super::write_summary(dir.path(), &status)?;
        status.failed = 0;
        status.refreshed = 1;
        super::write_summary(dir.path(), &status)?;
        let bytes = std::fs::read(dir.path().join(super::LAST_CHECK))?;
        assert_eq!(
            serde_json::from_slice::<super::CheckSummary>(&bytes)?,
            status
        );
        assert!(super::LAST_CHECK.starts_with('.'));
        Ok(())
    }

    #[test]
    fn renewal_requires_later_expiry_before_install() {
        for (automatic, direct) in [(true, false), (true, true), (false, true)] {
            assert!(super::require_new_expiry(automatic, direct, false, 100, 100).is_err());
            assert!(super::require_new_expiry(automatic, direct, false, 100, 99).is_err());
            assert!(super::require_new_expiry(automatic, direct, false, 100, 101).is_ok());
        }
        assert!(super::require_new_expiry(true, true, true, 100, 101).is_err());
        assert!(super::require_new_expiry(false, false, true, 100, 100).is_ok());
    }
    #[test]
    fn due_checks_continue_after_local_failures_and_report_safe_recovery() -> anyhow::Result<()> {
        use super::*;
        let rows = |count: usize| -> anyhow::Result<Listing> {
            let mut list = Listing {
                unreadable: 1,
                ..Default::default()
            };
            for i in 0..count {
                let recipe = serde_json::from_value(serde_json::json!({
                    "key":"fake","device":"fixture","bundle_id":"org.example","team":"TEST",
                    "expires":if i == 0 { 900 } else { 100 },"paused":i == 1,"options":{
                    "identity":"fake","device":"fixture","separate":false,"remove_extensions":false},
                    "digest":"example","source_digest":"example","libraries":[],"profiles":1
                }))?;
                list.items.push(Entry {
                    recipe,
                    revision: String::new(),
                });
            }
            Ok(list)
        };
        let mut summary = CheckSummary::default();
        let mut failures = [
            Attention::SignIn,
            Attention::Unlock,
            Attention::Unchanged,
            Attention::Provider,
            Attention::Timeout,
        ]
        .into_iter();
        visit_due(rows(8)?, 200, &mut summary, |r| {
            assert!(!r.paused && r.expires < 200);
            match failures.next() {
                Some(e) => Err(e.into()),
                None => Ok(true),
            }
        });
        assert_eq!(
            (summary.refreshed, summary.paused, summary.failed),
            (1, 1, 6)
        );
        assert_eq!(
            (
                summary.sign_in,
                summary.needs_unlock,
                summary.unchanged,
                summary.provider_changed,
                summary.timed_out
            ),
            (1, 1, 1, 1, 1)
        );
        assert!(!serde_json::to_string(&summary)?.contains("fixture"));
        Ok(())
    }

    #[test]
    fn unsafe_key() {
        assert!(super::path("../other").is_err())
    }
}
