//! Local development signing for a disposable, validated staging tree.
//! No private key leaves the Keychain. No portal calls or registrations.
use anyhow::{Context, Result, bail, ensure};
use plist::{Dictionary, Value};
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::{
    collections::BTreeSet,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const APP_ID: &str = "application-identifier";
const TEAM: &str = "com.apple.developer.team-identifier";
const GROUPS: &str = "keychain-access-groups";
const SECURITY: &str = "/usr/bin/security";
const CODESIGN: &str = "/usr/bin/codesign";

#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
pub struct Summary {
    pub team: String,
    /// Earliest profile expiration, in Unix seconds.
    pub expires: i64,
}

fn fingerprint(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn identities() -> Result<Vec<String>> {
    let output = Command::new(SECURITY)
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()?;
    ensure!(
        output.status.success(),
        "Unlock your login Keychain and retry identity discovery"
    );
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| {
            line.contains("\"Apple Development:") || line.contains("\"iPhone Developer:")
        })
        .filter_map(|line| line.split_ascii_whitespace().nth(1))
        .filter(|s| fingerprint(s))
        .map(str::to_ascii_uppercase)
        .collect())
}

fn read_small(path: &Path) -> Result<Vec<u8>> {
    ensure!(fs::metadata(path)?.is_file(), "Expected a regular file");
    let file = fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "Expected a regular file");
    let mut data = Vec::new();
    file.take(4 * 1024 * 1024 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= 4 * 1024 * 1024, "Metadata exceeds 4 MiB");
    Ok(data)
}

fn dictionary(data: &[u8]) -> Result<Dictionary> {
    crate::check_structure(data, "signing metadata")?;
    Ok(plist::from_reader(Cursor::new(data))?)
}

fn text<'a>(dict: &'a Dictionary, key: &str) -> Result<&'a str> {
    dict.get(key)
        .and_then(Value::as_string)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("Missing {key}"))
}

fn list<'a>(dict: &'a Dictionary, key: &str) -> Result<&'a [Value]> {
    dict.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .with_context(|| format!("Missing {key}"))
}

struct Profile {
    raw: Vec<u8>,
    grants: Dictionary,
    prefix: String,
    summary: Summary,
}

fn validate(
    raw: Vec<u8>,
    metadata: Dictionary,
    identity: &str,
    device: Option<&str>,
    now: i64,
) -> Result<Profile> {
    let grants = metadata
        .get("Entitlements")
        .and_then(Value::as_dictionary)
        .context("Missing profile entitlements")?
        .clone();
    let team = text(&grants, TEAM)?.to_string();
    ensure!(
        team.len() == 10
            && team.bytes().all(|b| b.is_ascii_alphanumeric())
            && list(&metadata, "TeamIdentifier")?
                .iter()
                .any(|v| v.as_string() == Some(&team)),
        "Inconsistent profile team"
    );
    let (prefix, _) = text(&grants, APP_ID)?
        .split_once('.')
        .context("Invalid profile App ID")?;
    ensure!(
        list(&metadata, "ApplicationIdentifierPrefix")?
            .iter()
            .any(|v| v.as_string() == Some(prefix)),
        "Invalid profile prefix"
    );
    ensure!(
        list(&metadata, "Platform")?
            .iter()
            .any(|v| v.as_string() == Some("iOS"))
            && grants.get("get-task-allow").and_then(Value::as_boolean) == Some(true),
        "Use an iOS development profile"
    );
    let devices = list(&metadata, "ProvisionedDevices")?;
    ensure!(!devices.is_empty(), "No devices in profile");
    if let Some(id) = device {
        ensure!(
            devices
                .iter()
                .filter_map(Value::as_string)
                .any(|s| s.eq_ignore_ascii_case(id)),
            "Selected device is missing from profile"
        );
    }
    // macOS uses the SHA-1 certificate fingerprint as a Keychain lookup handle.
    ensure!(fingerprint(identity), "Invalid identity fingerprint");
    let handle = (0..40)
        .step_by(2)
        .map(|i| u8::from_str_radix(&identity[i..i + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    ensure!(
        list(&metadata, "DeveloperCertificates")?
            .iter()
            .filter_map(Value::as_data)
            .any(|der| Sha1::digest(der).as_slice() == handle),
        "Selected Keychain identity is missing from profile"
    );
    let date = metadata
        .get("ExpirationDate")
        .and_then(Value::as_date)
        .context("Missing profile expiration")?;
    let expires = i64::try_from(SystemTime::from(date).duration_since(UNIX_EPOCH)?.as_secs())?;
    ensure!(
        expires > now,
        "Development profile expired. Supply a renewed profile"
    );
    Ok(Profile {
        raw,
        prefix: prefix.into(),
        grants,
        summary: Summary { team, expires },
    })
}

fn allows(pattern: &str, requested: &str) -> bool {
    !requested.contains('*')
        && (pattern == requested
            || pattern
                .strip_suffix('*')
                .is_some_and(|p| requested.starts_with(p)))
}

fn authorized(grant: &Value, claim: &Value) -> bool {
    match (grant, claim) {
        (Value::Array(options), Value::Array(items)) => items
            .iter()
            .all(|item| options.iter().any(|v| authorized(v, item))),
        (Value::String(p), Value::String(s)) => allows(p, s),
        _ => grant == claim,
    }
}

impl Profile {
    fn matches(&self, id: &str) -> bool {
        self.grants
            .get(APP_ID)
            .and_then(Value::as_string)
            .is_some_and(|p| allows(p, &format!("{}.{id}", self.prefix)))
    }
    fn entitlements(&self, id: &str, mut requested: Dictionary) -> Result<Dictionary> {
        let target = format!("{}.{id}", self.prefix);
        let old = requested.insert(APP_ID.into(), target.clone().into());
        requested.insert(TEAM.into(), self.summary.team.clone().into());
        if let Some(Value::Array(groups)) = requested.get_mut(GROUPS) {
            for group in groups {
                ensure!(
                    old.as_ref() == Some(group) && group.as_string().is_some(),
                    "Shared Keychain groups require a separately reviewed build"
                );
                *group = target.clone().into();
            }
        }
        for (key, value) in &requested {
            ensure!(
                self.grants.get(key).is_some_and(|g| authorized(g, value)),
                "Profile does not grant {key:?}. Use a compatible profile or rebuild without this capability"
            );
        }
        Ok(requested)
    }
}

trait Tools {
    fn check_identity(&self, id: &str) -> Result<()>;
    fn decode(&self, bytes: &[u8]) -> Result<Dictionary>;
    fn claims(&self, bundle: &Path) -> Result<Dictionary>;
    fn seal(&self, paths: &[PathBuf], identity: &str, claims: Option<&Dictionary>) -> Result<()>;
}
struct Mac;
impl Tools for Mac {
    fn check_identity(&self, id: &str) -> Result<()> {
        ensure!(
            identities()?.contains(&id.to_ascii_uppercase()),
            "Unlock Keychain and select a valid Apple Development identity"
        );
        Ok(())
    }
    fn decode(&self, bytes: &[u8]) -> Result<Dictionary> {
        let file = tempfile::NamedTempFile::new()?;
        fs::write(file.path(), bytes)?;
        let out = Command::new(SECURITY)
            .args(["cms", "-D", "-i"])
            .arg(file.path())
            .output()?;
        ensure!(
            out.status.success(),
            "Cannot decode profile. Supply an original Apple development profile"
        );
        dictionary(&out.stdout)
    }
    fn claims(&self, bundle: &Path) -> Result<Dictionary> {
        let out = Command::new(CODESIGN)
            .args(["--display", "--entitlements", "-", "--xml"])
            .arg(bundle)
            .env("LC_ALL", "C")
            .output()?;
        if !out.status.success() {
            ensure!(
                String::from_utf8_lossy(&out.stderr)
                    .trim_end()
                    .ends_with("code object is not signed at all"),
                "Cannot inspect current signature"
            );
            return Ok(Dictionary::new());
        }
        if out.stdout.is_empty() {
            return Ok(Dictionary::new());
        }
        dictionary(&out.stdout)
    }
    fn seal(&self, paths: &[PathBuf], identity: &str, claims: Option<&Dictionary>) -> Result<()> {
        let mut command = Command::new(CODESIGN);
        command.args(["--force", "--sign", identity, "--timestamp=none"]);
        let ent_file;
        if let Some(claims) = claims {
            ent_file = tempfile::NamedTempFile::new()?;
            plist::to_writer_xml(ent_file.as_file(), claims)?;
            command
                .args(["--generate-entitlement-der", "--entitlements"])
                .arg(ent_file.path());
        }
        ensure!(
            command.args(paths).output()?.status.success(),
            "Signing failed. Check Keychain access, certificate trust and the bundle executable"
        );
        ensure!(
            Command::new(CODESIGN)
                .args(["--verify", "--strict", "--deep"])
                .args(paths)
                .output()?
                .status
                .success(),
            "Signature verification failed"
        );
        if let Some(expected) = claims {
            ensure!(
                paths.len() == 1 && self.claims(&paths[0])? == *expected,
                "Signed entitlements changed"
            )
        }
        Ok(())
    }
}

fn inventory(
    root: &Path,
    dir: &Path,
    code: &mut Vec<PathBuf>,
    extensions: &mut Vec<PathBuf>,
) -> Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let kind = item.file_type()?;
        ensure!(
            kind.is_file() || kind.is_dir(),
            "Unexpected link or special file"
        );
        let path = item.path();
        if kind.is_dir() {
            inventory(root, &path, code, extensions)?;
        }
        match path.extension().and_then(|v| v.to_str()) {
            Some("appex") if kind.is_dir() && dir == root.join("PlugIns") => extensions.push(path),
            Some("appex" | "app" | "xpc") => {
                bail!("Unsupported nested component {:?}", path.file_name())
            }
            Some("framework") if kind.is_dir() => code.push(path),
            Some("dylib") if kind.is_file() => code.push(path),
            _ => (),
        }
        ensure!(
            code.len() + extensions.len() <= 512,
            "Too many signing targets"
        );
    }
    Ok(())
}

fn bundle_id(path: &Path) -> Result<String> {
    let info = dictionary(&read_small(&path.join("Info.plist"))?)?;
    let id = text(&info, "CFBundleIdentifier")?;
    ensure!(
        id.split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b == b'-' || b.is_ascii_alphanumeric())),
        "Invalid bundle identifier"
    );
    let exe = text(&info, "CFBundleExecutable")?;
    ensure!(
        !exe.contains(['/', ':', '\\']) && path.join(exe).is_file(),
        "Invalid bundle executable"
    );
    Ok(id.into())
}

/// Check supplied credentials and entitlements without changing staged files.
pub fn preview(
    app: &Path,
    identity: &str,
    profiles: &[PathBuf],
    device: Option<&str>,
    separate: bool,
) -> Result<Summary> {
    run(&Mac, app, identity, profiles, device, separate, false)
}

/// Sign only a private, disposable working copy. Discard it on any failure.
pub fn sign(
    app: &Path,
    identity: &str,
    profiles: &[PathBuf],
    device: Option<&str>,
    separate: bool,
) -> Result<Summary> {
    run(&Mac, app, identity, profiles, device, separate, true)
}

fn run(
    tools: &impl Tools,
    app: &Path,
    identity: &str,
    paths: &[PathBuf],
    device: Option<&str>,
    separate: bool,
    execute: bool,
) -> Result<Summary> {
    ensure!(
        fingerprint(identity),
        "Select a full 40-digit Keychain identity fingerprint"
    );
    tools.check_identity(identity)?;
    let root = app.canonicalize()?;
    let mut code = Vec::new();
    let mut extensions = Vec::new();
    inventory(&root, &root, &mut code, &mut extensions)?;
    extensions.sort();
    let expected = if separate { 1 + extensions.len() } else { 1 };
    ensure!(
        paths.len() == expected,
        "Expected {expected} development profile(s), main first"
    );
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
    let profiles = paths
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let raw = read_small(path)?;
            let metadata = tools.decode(&raw)?;
            validate(raw, metadata, identity, device, now)
                .with_context(|| format!("Check profile {}", i + 1))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut summary = profiles[0].summary.clone();
    for p in &profiles {
        ensure!(
            p.summary.team == summary.team,
            "All profiles must use the same team"
        );
        summary.expires = summary.expires.min(p.summary.expires);
    }
    let main_id = bundle_id(&root)?;
    let mut seen = BTreeSet::new();
    let mut used = BTreeSet::new();
    let mut jobs = Vec::new();
    for path in extensions.iter().chain([&root]) {
        let id = bundle_id(path)?;
        ensure!(seen.insert(id.clone()), "Duplicate signing identifier {id}");
        if path != &root {
            ensure!(
                id.starts_with(&format!("{main_id}.")),
                "Extension {id} must be a child of {main_id}"
            );
        }
        let profile = if path == &root || !separate {
            &profiles[0]
        } else {
            let mut candidates = profiles
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(_, p)| p.matches(&id));
            let (index, p) = candidates
                .next()
                .with_context(|| format!("Missing profile for {id}"))?;
            ensure!(
                candidates.next().is_none() && used.insert(index),
                "Ambiguous extension profile for {id}"
            );
            p
        };
        ensure!(
            profile.matches(&id),
            "Profile does not cover {id}. Supply a matching profile or select separate profiles for extensions"
        );
        let claims = tools
            .claims(path)
            .with_context(|| format!("Inspect {id}"))?;
        let claims = profile
            .entitlements(&id, claims)
            .with_context(|| format!("Check {id}"))?;
        jobs.push((path, profile, claims));
    }
    if execute {
        // Libraries have identical signing flags. Preserve inside-out ordering,
        // keeping argument lists small enough for macOS even with long paths.
        for batch in code.chunks(64) {
            tools
                .seal(batch, identity, None)
                .context("Sign embedded libraries")?;
        }
        for (path, profile, claims) in jobs {
            fs::write(path.join("embedded.mobileprovision"), &profile.raw)?;
            tools
                .seal(std::slice::from_ref(path), identity, Some(&claims))
                .with_context(|| format!("Sign {:?}", path.file_name()))?;
        }
    }
    Ok(summary)
}

pub(crate) fn candidate(
    path: &Path,
    identity: &str,
    device: &str,
    team: &str,
    bundle: &str,
) -> Result<i64> {
    let raw = read_small(path)?;
    let dict = Mac.decode(&raw)?;
    let profile = validate(raw, dict, identity, Some(device), 0)?;
    ensure!(
        profile.summary.team == team && profile.matches(bundle),
        "Different app"
    );
    Ok(profile.summary.expires)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::time::Duration;
    const ID: &str = "A9993E364706816ABA3E25717850C26C9CD0D89D"; // fingerprint of fixture bytes abc
    const EXPIRY: i64 = 4_000_000_000;
    #[derive(Default)]
    struct Fake(RefCell<Vec<String>>);
    impl Tools for Fake {
        fn check_identity(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn decode(&self, bytes: &[u8]) -> Result<Dictionary> {
            let mut d = Dictionary::new();
            let team = "TEAM123456";
            let mut g = Dictionary::new();
            g.insert(TEAM.into(), team.into());
            g.insert(
                APP_ID.into(),
                format!("{team}.{}", std::str::from_utf8(bytes)?).into(),
            );
            g.insert("get-task-allow".into(), true.into());
            d.insert("Entitlements".into(), g.into());
            d.insert(
                "ExpirationDate".into(),
                Value::Date((UNIX_EPOCH + Duration::from_secs(EXPIRY as u64)).into()),
            );
            d.insert(
                "DeveloperCertificates".into(),
                Value::Array(vec![Value::Data(b"abc".to_vec())]),
            );
            for (k, v) in [
                ("TeamIdentifier", team),
                ("ApplicationIdentifierPrefix", team),
                ("Platform", "iOS"),
                ("ProvisionedDevices", "phone"),
            ] {
                d.insert(k.into(), Value::Array(vec![v.into()]));
            }
            Ok(d)
        }
        fn claims(&self, _: &Path) -> Result<Dictionary> {
            Ok(Dictionary::new())
        }
        fn seal(&self, paths: &[PathBuf], _: &str, claims: Option<&Dictionary>) -> Result<()> {
            if claims.is_some() {
                ensure!(paths.len() == 1);
                ensure!(claims.context("missing claims")?.contains_key(APP_ID));
                ensure!(paths[0].join("embedded.mobileprovision").is_file());
            }
            self.0.borrow_mut().push(
                paths
                    .iter()
                    .map(|p| p.file_name().unwrap().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(","),
            );
            Ok(())
        }
    }
    #[test]
    fn rejects_stale_credentials_and_ungranted_capabilities() -> Result<()> {
        let fake = Fake::default();
        let check = |id: &str, device: &str, now: i64| {
            validate(vec![], fake.decode(b"*")?, id, Some(device), now)
        };
        assert!(check(ID, "other", 0).is_err());
        assert!(check("0000000000000000000000000000000000000000", "phone", 0).is_err());
        assert!(check(ID, "phone", EXPIRY).is_err());
        let p = check(ID, "phone", 0)?;
        let mut claims = Dictionary::new();
        claims.insert("aps-environment".into(), "development".into());
        assert!(p.entitlements("org.example", claims).is_err());
        assert!(
            !p.entitlements("org.example", Dictionary::new())?
                .contains_key("get-task-allow")
        );
        Ok(())
    }
    #[test]
    fn preview_then_sign_inside_out() -> Result<()> {
        let fake = Fake::default();
        let temp = tempfile::tempdir()?;
        let app = temp.path().join("A.app");
        for (name, id) in [
            ("", "org.example"),
            ("PlugIns/Widget.appex", "org.example.widget"),
            ("PlugIns/Share.appex", "org.example.share"),
        ] {
            let dir = app.join(name);
            fs::create_dir_all(&dir)?;
            let mut info = Dictionary::new();
            info.insert("CFBundleIdentifier".into(), id.into());
            info.insert("CFBundleExecutable".into(), "app".into());
            fs::write(dir.join("app"), b"fake")?;
            plist::to_file_xml(dir.join("Info.plist"), &info)?;
        }
        fs::create_dir(app.join("Example.framework"))?;
        fs::write(app.join("Example.framework/test.dylib"), b"fake")?;
        let files = [
            "org.example",
            "org.example.widget",
            "org.example.share",
            "*",
        ]
        .map(|id| temp.path().join(id));
        for f in &files {
            fs::write(f, f.file_name().unwrap().as_encoded_bytes())?
        }
        let attempt = |profiles: &[PathBuf], separate: bool, execute: bool| {
            run(&fake, &app, ID, profiles, Some("phone"), separate, execute)
        };
        assert!(attempt(&files[..1], false, true).is_err());
        assert_eq!(attempt(&files[3..], false, false)?.expires, EXPIRY);
        assert!(!app.join("embedded.mobileprovision").exists());
        assert!(fake.0.borrow().is_empty());
        assert_eq!(attempt(&files[..3], true, true)?.team, "TEAM123456");
        assert_eq!(
            *fake.0.borrow(),
            [
                "test.dylib,Example.framework",
                "Share.appex",
                "Widget.appex",
                "A.app"
            ]
        );
        Ok(())
    }
}
