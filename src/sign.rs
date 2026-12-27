//! Local development signing for a disposable, validated staging tree.
//! No private key leaves the Keychain. No portal calls or registrations.
use crate::refresh::Attention;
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
const DEBUG: &str = "get-task-allow";
const PUSH: &str = "aps-environment";
const DOMAINS: &str = "com.apple.developer.associated-domains";
const MEMORY: &str = "com.apple.developer.kernel.increased-memory-limit";
const TEAM: &str = "com.apple.developer.team-identifier";
const GROUPS: &str = "keychain-access-groups";
const SECURITY: &str = "/usr/bin/security";
const CODESIGN: &str = "/usr/bin/codesign";

#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
pub struct Summary {
    pub team: String,
    /// Earliest profile expiration, in Unix seconds.
    pub expires: i64,
    // Preserve the established recipe digest format. The IPA and every
    // profile that determines these derived labels are already bound.
    #[serde(skip)]
    pub permissions: Vec<PermissionReview>,
}

#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
pub struct PermissionReview {
    component: String,
    retained: Vec<&'static str>,
    changed: Vec<&'static str>,
    unavailable: Vec<&'static str>,
}

fn permission_review(
    component: String,
    source: &Dictionary,
    claims: &Dictionary,
    omitted: bool,
) -> PermissionReview {
    let mut review = PermissionReview {
        component,
        retained: vec![],
        changed: vec![],
        unavailable: vec![],
    };
    for (key, label) in [
        (CONTAINERS, "App Groups"),
        (GROUPS, "Keychain access"),
        (PUSH, "Push notifications"),
        (DOMAINS, "Associated domains"),
        (MEMORY, "Increased memory"),
        (DEBUG, "Debugger access"),
    ] {
        match (source.get(key), claims.get(key)) {
            (None, None) => {}
            (Some(before), Some(after)) if before == after => review.retained.push(label),
            (Some(_), None) => review.unavailable.push(label),
            (None, Some(_)) if key == GROUPS => {}
            _ => review.changed.push(label),
        }
    }
    if omitted {
        review.unavailable.push("Other unsupported capabilities");
    }
    review
}

fn fingerprint(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

// Bound pre-transfer tools independently of USB installation. Anonymous
// files avoid pipe deadlock and never put Keychain output in diagnostics.
fn tool_output(command: &mut Command, limit: std::time::Duration) -> Result<std::process::Output> {
    use std::{io::Seek, process::Stdio, time::Instant};
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < limit => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Attention::Timeout.into());
            }
        }
    };
    stdout.rewind()?;
    stderr.rewind()?;
    let mut output = std::process::Output {
        status,
        stdout: vec![],
        stderr: vec![],
    };
    stdout.take((4 << 20) + 1).read_to_end(&mut output.stdout)?;
    ensure!(
        output.stdout.len() <= 4 << 20,
        "Signing tool output too large"
    );
    stderr.take(65536).read_to_end(&mut output.stderr)?;
    Ok(output)
}

const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const SIGN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

pub fn identities() -> Result<Vec<String>> {
    let output = tool_output(
        Command::new(SECURITY).args(["find-identity", "-v", "-p", "codesigning"]),
        CHECK_TIMEOUT,
    )?;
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

const CONTAINERS: &str = "com.apple.security.application-groups";

#[derive(serde::Deserialize, Serialize)]
pub(crate) struct Storage {
    #[serde(rename = "application-identifier")]
    application: String,
    #[serde(rename = "com.apple.developer.team-identifier")]
    team: String,
    #[serde(default, rename = "keychain-access-groups")]
    groups: Vec<String>,
    #[serde(default, rename = "com.apple.security.application-groups")]
    containers: Vec<String>,
}

impl Storage {
    pub(crate) fn check_owner(&self, team: &str, bundle: &str) -> Result<()> {
        ensure!(
            self.team == team
                && self
                    .application
                    .split_once('.')
                    .is_some_and(|(prefix, id)| !prefix.is_empty() && id == bundle),
            "Installed app belongs to another signing identity. Select its original team and bundle ID."
        );
        Ok(())
    }

    pub(crate) fn has_shared_storage(&self) -> bool {
        !self.containers.is_empty() || self.groups.iter().any(|g| g != &self.application)
    }

    // Only restore existing, concrete groups for the same installed host.
    // Group order matters: iOS uses the first entry as the default.
    fn retain(&self, profile: &Profile, claims: &mut Dictionary, allow_reset: bool) -> Result<()> {
        ensure!(
            text(claims, APP_ID)? == self.application && text(claims, TEAM)? == self.team,
            "The App ID prefix or team changed. Update stopped to protect login storage."
        );
        if self.groups.is_empty()
            && !allow_reset
            && let Some(first) = claims
                .get(GROUPS)
                .and_then(Value::as_array)
                .and_then(|v| v.first())
        {
            ensure!(
                first.as_string() == Some(&self.application),
                "The default login group would change. Update stopped before signing."
            );
        }
        for (key, previous) in [(GROUPS, &self.groups), (CONTAINERS, &self.containers)] {
            if previous.is_empty() {
                continue;
            }
            let grants = profile.grants.get(key).and_then(Value::as_array);
            let mut retained = Vec::new();
            for name in previous {
                let value = Value::String(name.clone());
                let own = name == &self.application;
                let compatible = !name.is_empty()
                    && !name.contains('*')
                    && grants.is_some_and(|list| {
                        list.iter().any(|v| {
                            // Never expand a wildcard into new groups. Only the exact
                            // installed host's existing, concrete groups are candidates.
                            v == &value
                                || (key == GROUPS
                                    && name
                                        .strip_prefix(&profile.prefix)
                                        .is_some_and(|tail| tail.starts_with('.'))
                                    && authorized(v, &value))
                        })
                    });
                if compatible {
                    retained.push(value);
                } else if key == GROUPS && own && previous.len() == 1 {
                    // The app always has its implicit private access group.
                    continue;
                } else {
                    ensure!(
                        allow_reset,
                        "This profile cannot preserve the installed app’s login storage. Stopped before signing. Review the shared storage option in a manual update."
                    );
                    if key == GROUPS {
                        retained.clear();
                        break;
                    }
                }
            }
            if !retained.is_empty() {
                // Keep the installed default first, then append newly approved groups.
                if let Some(extra) = claims.get(key).and_then(Value::as_array) {
                    for value in extra {
                        if !retained.contains(value) {
                            retained.push(value.clone());
                        }
                    }
                }
                claims.insert(key.into(), Value::Array(retained));
            }
        }
        Ok(())
    }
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
                .any(|s| crate::portal::same_device(s, id)),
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
        summary: Summary {
            team,
            expires,
            permissions: vec![],
        },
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

// Shared groups cannot be mapped to the default group without changing the
// app's data sharing semantics. Reject these before requesting portal resources.
fn check_keychain_groups(claims: &Dictionary) -> Result<()> {
    if let Some(value) = claims.get(GROUPS) {
        let groups = value
            .as_array()
            .context("Malformed Keychain access groups")?;
        ensure!(
            groups
                .iter()
                .all(|group| group.as_string().is_some() && Some(group) == claims.get(APP_ID)),
            "IPAly cannot sign this build with shared Keychain groups. Use a build that only needs its own Keychain group."
        );
    }
    Ok(())
}

pub(crate) fn needs_personal_copy(
    root: &Path,
    inv: &crate::Inventory,
    team: &str,
    adapt: bool,
) -> Result<bool> {
    let mut personal = false;
    for bundle in std::iter::once(&inv.app).chain(&inv.extensions) {
        let claims = Mac
            .claims(&root.join(&bundle.path))
            .with_context(|| format!("Inspect signature for {}", bundle.label()))?;
        if adapt
            && (claims
                .get(TEAM)
                .and_then(Value::as_string)
                .is_some_and(|id| id != team)
                || check_keychain_groups(&claims).is_err())
        {
            personal = true;
        } else {
            check_keychain_groups(&claims).with_context(|| format!("Check {}", bundle.label()))?;
        }
    }
    Ok(personal)
}

// A wildcard must never let a downloaded IPA nominate another app's Keychain.
// Only map a shared request to a stable group scoped to this host, or use a
// literal profile grant. File containers require the actual registered name.
fn requested_groups<'a>(source: &'a Dictionary, key: &str) -> impl Iterator<Item = &'a str> {
    source
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_string)
        .filter(|s| !s.is_empty() && !s.contains('*'))
}

pub(crate) fn requested_containers(path: &Path) -> Result<Vec<String>> {
    let source = Mac.claims(path)?;
    let names = requested_groups(&source, CONTAINERS)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ensure!(names.len() <= 512, "Too many shared storage groups");
    Ok(names)
}

pub(crate) fn profile_grants_container(path: &Path, group: &str) -> Result<bool> {
    let decoded = Mac.decode(&read_small(path)?)?;
    let grants = decoded
        .get("Entitlements")
        .and_then(Value::as_dictionary)
        .context("Missing profile grants")?;
    Ok(requested_groups(grants, CONTAINERS).any(|s| s == group))
}

fn explicit(profile: &Profile, key: &str, name: &str) -> bool {
    requested_groups(&profile.grants, key).any(|s| s == name)
}

fn shared_keychain(host: &Profile, main_id: &str, name: &str) -> Result<String> {
    let digest = crate::workflow::hash_json(&(main_id, name))?;
    Ok(format!("{}.shared.{}", host.prefix, &digest[..32]))
}

struct Sharing<'a> {
    host: &'a Profile,
    main_id: &'a str,
    source_id: Option<&'a str>,
    source: &'a Dictionary,
    children: BTreeSet<&'a str>,
    previous: Option<(&'a Storage, bool)>,
}

impl Sharing<'_> {
    fn apply(
        &self,
        profile: &Profile,
        source: &Dictionary,
        claims: &mut Dictionary,
        child: bool,
    ) -> Result<()> {
        let own = text(claims, APP_ID)?.to_owned();
        let mut groups = Vec::<Value>::new();
        let mut containers = Vec::<Value>::new();
        // A matched installation or second copy can own group.<final ID>.
        // Only map the host's primary group, using both the source ID and
        // literal profile grants. Keep the prior group on an in-place update.
        let team_suffix = format!(".{}", self.host.summary.team);
        let original = self
            .source_id
            .or_else(|| self.main_id.strip_suffix(&team_suffix))
            .filter(|id| {
                self.main_id
                    .strip_prefix(id)
                    .is_some_and(|tail| tail.starts_with('.'))
            });
        let team_group = format!("group.{}", self.main_id);
        for name in requested_groups(source, CONTAINERS) {
            let host_request = requested_groups(self.source, CONTAINERS).any(|g| g == name);
            let mapped =
                host_request && original.is_some_and(|id| name.strip_prefix("group.") == Some(id));
            let installed = |id: &str| {
                self.previous
                    .is_some_and(|(old, _)| old.containers.iter().any(|g| g == id))
            };
            let target = if mapped
                && explicit(self.host, CONTAINERS, &team_group)
                && (installed(&team_group) || !installed(name))
            {
                team_group.as_str()
            } else {
                name
            };
            if child && self.previous.is_some_and(|(_, reset)| !reset) {
                for prior in [Some(name), mapped.then_some(team_group.as_str())]
                    .into_iter()
                    .flatten()
                {
                    ensure!(
                        !installed(prior) || explicit(profile, CONTAINERS, prior),
                        "The extension profile no longer permits a shared App Group. Update stopped before signing."
                    );
                }
            }
            if explicit(profile, CONTAINERS, target)
                && !containers
                    .iter()
                    .any(|v: &Value| v.as_string() == Some(target))
            {
                containers.push(target.into());
            }
        }
        let allowed = |p: &Profile, name: &str| {
            p.grants
                .get(GROUPS)
                .is_some_and(|grant| authorized(grant, &Value::Array(vec![name.into()])))
        };
        let private = Value::String(own.clone());
        // A shared-profile child has the same implicit private default as its
        // host. Preserve that default on upgrades from earlier IPAly builds.
        let keep_private = self.previous.is_some_and(|(old, _)| {
            old.application == own && old.groups.first().is_none_or(|g| g == &own)
        });
        if keep_private && allowed(profile, &own) {
            groups.push(private.clone());
        }
        for name in requested_groups(source, GROUPS) {
            let shared = self.children.contains(name)
                && requested_groups(self.source, GROUPS).any(|g| g == name);
            let target = if name == own {
                own.clone()
            } else if shared {
                // Both targets must choose the same name even if the child has
                // a narrower grant. Never substitute a second, disconnected group.
                let scoped = shared_keychain(self.host, self.main_id, name)?;
                let was_scoped = self
                    .previous
                    .is_some_and(|(old, _)| old.groups.contains(&scoped));
                let installed = self.previous.is_some_and(|(old, _)| {
                    old.groups
                        .iter()
                        .any(|g| g == name && g != &old.application)
                }) && name
                    .strip_prefix(&self.host.prefix)
                    .is_some_and(|s| s.starts_with('.'));
                let target = if !was_scoped && (explicit(self.host, GROUPS, name) || installed) {
                    name.to_owned()
                } else {
                    scoped
                };
                if profile.prefix != self.host.prefix
                    || !allowed(self.host, &target)
                    || !allowed(profile, &target)
                {
                    if child && let Some((old, false)) = self.previous {
                        ensure!(
                            !old.groups.contains(&target),
                            "The extension profile no longer permits a shared Keychain group. Update stopped before signing."
                        );
                    }
                    continue;
                }
                target
            } else if explicit(profile, GROUPS, name) {
                name.to_owned()
            } else if source.get(APP_ID).and_then(Value::as_string) == Some(name) {
                own.clone()
            } else {
                continue;
            };
            let value = Value::String(target.clone());
            if allowed(profile, &target) && !groups.contains(&value) {
                groups.push(value);
            }
        }
        if allowed(profile, &own) && !groups.contains(&private) {
            groups.push(private.clone());
        }
        if keep_private && !groups.is_empty() && groups.first() != Some(&private) {
            bail!(
                "The profile would change the default login group. Update stopped before signing."
            );
        }
        if !groups.is_empty() {
            claims.insert(GROUPS.into(), Value::Array(groups));
        }
        if !containers.is_empty() {
            claims.insert(CONTAINERS.into(), Value::Array(containers));
        }
        Ok(())
    }
}

impl Profile {
    fn matches(&self, id: &str) -> bool {
        self.grants
            .get(APP_ID)
            .and_then(Value::as_string)
            .is_some_and(|p| allows(p, &format!("{}.{id}", self.prefix)))
    }
    // Keep only capabilities requested by this executable and granted
    // literally by its own profile. Never expand wildcard domains or copy
    // a publisher's production push setting into a development signature.
    fn adapted_capabilities(&self, source: &Dictionary) -> Dictionary {
        let mut result = Dictionary::new();
        if let Some(request) = source.get(PUSH)
            && matches!(request.as_string(), Some("development" | "production"))
            && self.grants.get(PUSH) == Some(request)
        {
            result.insert(PUSH.into(), request.clone());
        }
        if source.get(MEMORY).and_then(Value::as_boolean) == Some(true)
            && self.grants.get(MEMORY).and_then(Value::as_boolean) == Some(true)
        {
            result.insert(MEMORY.into(), true.into());
        }
        let domains = requested_groups(source, DOMAINS)
            .filter(|domain| domain.contains(':') && explicit(self, DOMAINS, domain))
            .map(Value::from)
            .collect::<Vec<_>>();
        if !domains.is_empty() {
            result.insert(DOMAINS.into(), Value::Array(domains));
        }
        result
    }

    fn set_debug(&self, claims: &mut Dictionary, enabled: bool) -> Result<()> {
        // Only a deliberate host-app request enables debugger access.
        claims.remove(DEBUG);
        if enabled {
            ensure!(
                self.grants.get(DEBUG).and_then(Value::as_boolean) == Some(true),
                "The host profile does not allow debugger access"
            );
            claims.insert(DEBUG.into(), true.into());
        }
        Ok(())
    }

    fn entitlements(&self, id: &str, mut requested: Dictionary) -> Result<Dictionary> {
        let target = format!("{}.{id}", self.prefix);
        let original = requested.insert(APP_ID.into(), target.clone().into());
        requested.insert(TEAM.into(), self.summary.team.clone().into());
        if let Some(value) = requested.get_mut(GROUPS) {
            for group in value
                .as_array_mut()
                .context("Malformed Keychain access groups")?
            {
                let name = group
                    .as_string()
                    .context("Malformed Keychain access group")?;
                if original.as_ref() == Some(group) {
                    *group = target.clone().into();
                } else {
                    ensure!(
                        explicit(self, GROUPS, name),
                        "Shared Keychain group requires an explicit profile grant"
                    );
                }
            }
        }
        if requested.contains_key(CONTAINERS) {
            for container in list(&requested, CONTAINERS)? {
                ensure!(
                    container
                        .as_string()
                        .is_some_and(|name| explicit(self, CONTAINERS, name)),
                    "App Group requires an explicit profile grant"
                );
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
        let out = tool_output(
            Command::new(SECURITY)
                .args(["cms", "-D", "-i"])
                .arg(file.path()),
            CHECK_TIMEOUT,
        )?;
        ensure!(
            out.status.success(),
            "Cannot decode profile. Supply an original Apple development profile"
        );
        dictionary(&out.stdout)
    }
    fn claims(&self, bundle: &Path) -> Result<Dictionary> {
        let out = tool_output(
            Command::new(CODESIGN)
                .args(["--display", "--entitlements", "-", "--xml"])
                .arg(bundle)
                .env("LC_ALL", "C"),
            CHECK_TIMEOUT,
        )?;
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
            tool_output(command.args(paths), SIGN_TIMEOUT)?
                .status
                .success(),
            "Signing failed. Check Keychain access, certificate trust and the bundle executable"
        );
        ensure!(
            tool_output(
                Command::new(CODESIGN)
                    .args(["--verify", "--strict", "--deep"])
                    .args(paths),
                SIGN_TIMEOUT
            )?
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
            Some("appex")
                if kind.is_dir()
                    && crate::EXTENSION_DIRS
                        .iter()
                        .any(|name| dir == root.join(name)) =>
            {
                extensions.push(path)
            }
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

#[derive(Clone, Copy)]
pub struct Signing<'a> {
    pub separate: bool,
    pub personal_team: Option<&'a str>,
    pub source_id: Option<&'a str>,
    pub debug: bool,
    pub(crate) previous: Option<(&'a Storage, bool)>,
}

/// Check supplied credentials and entitlements without changing staged files.
pub fn preview(
    app: &Path,
    identity: &str,
    profiles: &[PathBuf],
    device: Option<&str>,
    policy: Signing<'_>,
) -> Result<Summary> {
    run(&Mac, app, identity, profiles, device, policy, false)
}

/// Sign only a private, disposable working copy. Discard it on any failure.
pub fn sign(
    app: &Path,
    identity: &str,
    profiles: &[PathBuf],
    device: Option<&str>,
    policy: Signing<'_>,
) -> Result<Summary> {
    run(&Mac, app, identity, profiles, device, policy, true)
}

fn run(
    tools: &impl Tools,
    app: &Path,
    identity: &str,
    paths: &[PathBuf],
    device: Option<&str>,
    policy: Signing<'_>,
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
    let expected = if policy.separate {
        1 + extensions.len()
    } else {
        1
    };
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
    if let Some(team) = policy.personal_team {
        ensure!(
            team == summary.team,
            "Personal copy profile belongs to another team"
        );
    }
    let main_id = bundle_id(&root)?;
    let mut seen = BTreeSet::new();
    let mut used = BTreeSet::new();
    let mut jobs = Vec::new();
    let mut omitted = Vec::new();
    let sources = extensions
        .iter()
        .chain([&root])
        .map(|path| {
            let mut source = tools
                .claims(path)
                .with_context(|| format!("Inspect {:?}", path.file_name()))?;
            let debugger = source
                .remove(DEBUG)
                .and_then(|v| v.as_boolean())
                .unwrap_or(false);
            let dropped = policy.personal_team.is_some()
                && source.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        APP_ID | TEAM | GROUPS | CONTAINERS | PUSH | DOMAINS | MEMORY
                    )
                });
            omitted.push((debugger, dropped));
            if policy.personal_team.is_some() {
                source.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        APP_ID | GROUPS | CONTAINERS | PUSH | DOMAINS | MEMORY
                    )
                });
            }
            for key in [GROUPS, CONTAINERS, DOMAINS] {
                if let Some(groups) = source.get(key).and_then(Value::as_array) {
                    ensure!(groups.len() <= 512, "Too many shared storage groups");
                }
            }
            Ok(source)
        })
        .collect::<Result<Vec<_>>>()?;
    let sharing = Sharing {
        host: &profiles[0],
        main_id: &main_id,
        source_id: policy.source_id,
        source: &sources[extensions.len()],
        children: sources[..extensions.len()]
            .iter()
            .flat_map(|claims| requested_groups(claims, GROUPS))
            .collect(),
        previous: policy.previous,
    };
    for ((path, source), (debugger, dropped)) in
        extensions.iter().chain([&root]).zip(&sources).zip(omitted)
    {
        let id = bundle_id(path)?;
        ensure!(seen.insert(id.clone()), "Duplicate signing identifier {id}");
        if path != &root {
            ensure!(
                id.starts_with(&format!("{main_id}.")),
                "Extension {id} must be a child of {main_id}"
            );
        }
        let profile = if path == &root || !policy.separate {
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
        // In single-profile personal copies, retain the unique child bundle
        // IDs but use only the application identity granted to the host.
        let signing_id = if policy.personal_team.is_some() && !policy.separate {
            &main_id
        } else {
            &id
        };
        ensure!(
            profile.matches(signing_id),
            "Profile does not cover {id}. Supply a matching profile or select separate profiles for extensions"
        );
        let mut claims = if policy.personal_team.is_some() {
            let mut adapted =
                profile.entitlements(signing_id, profile.adapted_capabilities(source))?;
            sharing
                .apply(profile, source, &mut adapted, path != &root)
                .with_context(|| format!("Check shared storage for {id}"))?;
            adapted
        } else {
            profile
                .entitlements(signing_id, source.clone())
                .with_context(|| format!("Check {id}"))?
        };
        profile.set_debug(&mut claims, path == &root && policy.debug)?;
        if path == &root
            && let Some((previous, allow_reset)) = policy.previous
        {
            previous.retain(profile, &mut claims, allow_reset)?;
        }
        let mut original = source.clone();
        if debugger {
            original.insert(DEBUG.into(), true.into());
        }
        let review = permission_review(id, &original, &claims, dropped);
        if !review.retained.is_empty()
            || !review.changed.is_empty()
            || !review.unavailable.is_empty()
        {
            summary.permissions.push(review);
        }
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
            g.insert(
                GROUPS.into(),
                Value::Array(vec![format!("{team}.*").into()]),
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
    fn permission_reports_are_component_specific_and_exclude_raw_values() -> Result<()> {
        let mut host = Dictionary::new();
        host.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.fixture".into()]),
        );
        host.insert(PUSH.into(), "development".into());
        let approved = permission_review("org.example".into(), &host, &host, false);
        assert_eq!(approved.retained, ["App Groups", "Push notifications"]);
        let lost = permission_review("org.example.share".into(), &host, &Dictionary::new(), true);
        assert_eq!(
            lost.unavailable,
            [
                "App Groups",
                "Push notifications",
                "Other unsupported capabilities"
            ]
        );
        let mut subset = host.clone();
        subset.insert(CONTAINERS.into(), Value::Array(vec!["group.other".into()]));
        let changed = permission_review("org.example.widget".into(), &host, &subset, false);
        assert_eq!(changed.changed, ["App Groups"]);
        let report = serde_json::to_string(&[approved, lost, changed])?;
        assert!(
            report.contains("org.example.share")
                && !report.contains("group.fixture")
                && !report.contains("development")
        );
        Ok(())
    }

    #[test]
    fn pretransfer_timeout_reaps_tool_and_next_check_can_run() -> Result<()> {
        let stalled = tool_output(
            Command::new("/bin/sleep").arg("3"),
            Duration::from_millis(30),
        )
        .unwrap_err();
        assert_eq!(
            stalled.downcast_ref::<Attention>(),
            Some(&Attention::Timeout)
        );
        assert_eq!(
            tool_output(Command::new("/bin/echo").arg("ready"), CHECK_TIMEOUT)?.stdout,
            b"ready\n"
        );
        Ok(())
    }

    #[test]
    fn adaptation_requires_explicit_capability_grants_and_opt_in_debug() -> Result<()> {
        let fake = Fake::default();
        let mut profile = validate(vec![], fake.decode(b"org.example")?, ID, Some("phone"), 0)?;
        let mut source = Dictionary::new();
        source.insert(PUSH.into(), "production".into());
        source.insert(MEMORY.into(), true.into());
        source.insert(DEBUG.into(), true.into());
        source.insert("com.apple.private.test".into(), true.into());
        source.insert(
            DOMAINS.into(),
            Value::Array(vec![
                "applinks:example.invalid".into(),
                "applinks:*.example.invalid".into(),
                "webcredentials:example.invalid".into(),
            ]),
        );
        profile.grants.insert(PUSH.into(), "development".into());
        profile
            .grants
            .insert("com.apple.private.test".into(), true.into());
        profile
            .grants
            .insert(DOMAINS.into(), Value::Array(vec!["*".into()]));
        assert!(profile.adapted_capabilities(&source).is_empty());

        source.insert(PUSH.into(), "development".into());
        profile.grants.insert(
            DOMAINS.into(),
            Value::Array(vec![
                "applinks:example.invalid".into(),
                "applinks:*.example.invalid".into(),
                "applinks:other.invalid".into(),
            ]),
        );
        profile.grants.insert(MEMORY.into(), true.into());
        assert!(profile.adapted_capabilities(&Dictionary::new()).is_empty());
        let mut adapted = profile.adapted_capabilities(&source);
        assert_eq!(adapted.len(), 3);
        assert_eq!(adapted[PUSH].as_string(), Some("development"));
        assert_eq!(adapted[MEMORY].as_boolean(), Some(true));
        assert_eq!(
            list(&adapted, DOMAINS)?,
            &[Value::String("applinks:example.invalid".into())]
        );
        profile.set_debug(&mut adapted, true)?;
        assert_eq!(adapted[DEBUG].as_boolean(), Some(true));
        profile.set_debug(&mut adapted, false)?;
        assert!(!adapted.contains_key(DEBUG));
        profile.grants.remove(DEBUG);
        assert!(profile.set_debug(&mut adapted, true).is_err());
        assert!(!adapted.contains_key(DEBUG));
        Ok(())
    }

    #[test]
    fn custom_suffix_maps_only_the_requested_base_container() -> Result<()> {
        let fake = Fake::default();
        let mut profile = validate(
            vec![],
            fake.decode(b"org.example.blue")?,
            ID,
            Some("phone"),
            0,
        )?;
        let mut source = Dictionary::new();
        source.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.org.example".into()]),
        );
        profile.grants.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.org.example.blue".into()]),
        );
        for (original, expect) in [
            (Some("org.example"), true),
            (Some("org"), false),
            (None, false),
        ] {
            let plan = Sharing {
                host: &profile,
                main_id: "org.example.blue",
                source_id: original,
                source: &source,
                children: BTreeSet::new(),
                previous: None,
            };
            for child in [false, true] {
                let mut out = profile.entitlements("org.example.blue", Dictionary::new())?;
                plan.apply(&profile, &source, &mut out, child)?;
                assert_eq!(out.contains_key(CONTAINERS), expect);
            }
        }
        Ok(())
    }

    #[test]
    fn shared_storage_survives_refresh_and_stays_scoped() -> Result<()> {
        let fake = Fake::default();
        let profile = |id: &[u8]| validate(vec![], fake.decode(id)?, ID, Some("phone"), 0);
        let mut host = profile(b"org.example")?;
        let mut ext = profile(b"org.example.widget")?;
        for p in [&mut host, &mut ext] {
            p.grants.insert(
                CONTAINERS.into(),
                Value::Array(vec![
                    "group.example".into(),
                    "group.unrequested".into(),
                    "*".into(),
                ]),
            );
        }
        let mut source = Dictionary::new();
        source.insert(
            GROUPS.into(),
            Value::Array(vec![
                "OLD.session".into(),
                "TEAM123456.other".into(),
                "*".into(),
            ]),
        );
        source.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.example".into(), "group.other".into()]),
        );
        let plan = Sharing {
            host: &host,
            main_id: "org.example",
            source_id: None,
            source: &source,
            children: BTreeSet::from(["OLD.session"]),
            previous: None,
        };
        let mut claims = host.entitlements("org.example", Dictionary::new())?;
        plan.apply(&host, &source, &mut claims, false)?;
        let shared = shared_keychain(&host, "org.example", "OLD.session")?;
        assert_ne!(shared, shared_keychain(&host, "org.other", "OLD.session")?);
        assert_eq!(
            list(&claims, GROUPS)?,
            &[
                Value::String(shared.clone()),
                "TEAM123456.org.example".into()
            ]
        );
        assert_eq!(
            list(&claims, CONTAINERS)?,
            &[Value::String("group.example".into())]
        );
        let mut widget = source.clone();
        widget.insert(GROUPS.into(), Value::Array(vec!["OLD.session".into()]));
        let sign_widget = |plan: &Sharing, p: &Profile| -> Result<Dictionary> {
            let mut out = p.entitlements("org.example.widget", Dictionary::new())?;
            plan.apply(p, &widget, &mut out, true)?;
            Ok(out)
        };
        let child = sign_widget(&plan, &ext)?;
        assert_eq!(list(&child, GROUPS)?[0].as_string(), Some(shared.as_str()));
        assert_eq!(child.get(CONTAINERS), claims.get(CONTAINERS));
        let old: Storage = plist::from_value(&Value::Dictionary(claims.clone()))?;
        let refresh = Sharing {
            previous: Some((&old, false)),
            ..plan
        };
        let mut updated = host.entitlements("org.example", Dictionary::new())?;
        refresh.apply(&host, &source, &mut updated, false)?;
        old.retain(&host, &mut updated, false)?;
        assert_eq!(updated, claims);
        assert_eq!(sign_widget(&refresh, &ext)?, child);
        ext.grants.remove(GROUPS);
        assert!(sign_widget(&refresh, &ext).is_err());
        ext.grants
            .insert(GROUPS.into(), host.grants[GROUPS].clone());
        ext.grants.remove(CONTAINERS);
        assert!(sign_widget(&refresh, &ext).is_err());
        Ok(())
    }

    #[test]
    fn team_container_requires_the_host_request_and_both_profile_grants() -> Result<()> {
        let fake = Fake::default();
        let id = "org.example.TEAM123456";
        let mapped = "group.org.example.TEAM123456";
        let mut host = validate(vec![], fake.decode(id.as_bytes())?, ID, Some("phone"), 0)?;
        let mut ext = validate(
            vec![],
            fake.decode(b"org.example.TEAM123456.share")?,
            ID,
            Some("phone"),
            0,
        )?;
        let mut source = Dictionary::new();
        source.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.org.example".into(), "group.other".into()]),
        );
        host.grants.insert(
            CONTAINERS.into(),
            Value::Array(vec![mapped.into(), "group.other.TEAM123456".into()]),
        );
        ext.grants
            .insert(CONTAINERS.into(), host.grants[CONTAINERS].clone());
        let plan = Sharing {
            host: &host,
            main_id: id,
            source_id: None,
            source: &source,
            children: BTreeSet::new(),
            previous: None,
        };
        let mut claims = host.entitlements(id, Dictionary::new())?;
        plan.apply(&host, &source, &mut claims, false)?;
        assert_eq!(list(&claims, CONTAINERS)?, &[Value::String(mapped.into())]);
        let old: Storage = plist::from_value(&Value::Dictionary(claims))?;
        let sign = |plan: &Sharing, p: &Profile, input: &Dictionary| -> Result<Dictionary> {
            let mut out = p.entitlements("org.example.TEAM123456.share", Dictionary::new())?;
            plan.apply(p, input, &mut out, true)?;
            Ok(out)
        };
        assert_eq!(
            list(&sign(&plan, &ext, &source)?, CONTAINERS)?,
            &[Value::String(mapped.into())]
        );
        let empty = Dictionary::new();
        assert!(!sign(&plan, &ext, &empty)?.contains_key(CONTAINERS));
        assert!(
            !sign(
                &Sharing {
                    source: &empty,
                    children: BTreeSet::new(),
                    ..plan
                },
                &ext,
                &source
            )?
            .contains_key(CONTAINERS)
        );
        assert!(
            !sign(
                &Sharing {
                    main_id: "org.example",
                    children: BTreeSet::new(),
                    ..plan
                },
                &ext,
                &source
            )?
            .contains_key(CONTAINERS)
        );
        ext.grants
            .insert(CONTAINERS.into(), Value::Array(vec!["*".into()]));
        assert!(!sign(&plan, &ext, &source)?.contains_key(CONTAINERS));
        assert!(
            sign(
                &Sharing {
                    previous: Some((&old, false)),
                    children: BTreeSet::new(),
                    ..plan
                },
                &ext,
                &source
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn private_defaults_survive_new_sharing_on_update() -> Result<()> {
        let fake = Fake::default();
        let p = validate(vec![], fake.decode(b"org.example")?, ID, Some("phone"), 0)?;
        let mut source = Dictionary::new();
        source.insert(GROUPS.into(), Value::Array(vec!["OLD.session".into()]));
        let mut old = Storage {
            application: "TEAM123456.org.example".into(),
            team: p.summary.team.clone(),
            groups: vec![],
            containers: vec![],
        };
        for explicit in [false, true] {
            if explicit {
                old.groups.push(old.application.clone());
            }
            let plan = Sharing {
                host: &p,
                main_id: "org.example",
                source_id: None,
                source: &source,
                children: BTreeSet::from(["OLD.session"]),
                previous: Some((&old, false)),
            };
            for child in [false, true] {
                let mut claims = p.entitlements("org.example", Dictionary::new())?;
                plan.apply(&p, &source, &mut claims, child)?;
                if !child {
                    old.retain(&p, &mut claims, false)?;
                }
                assert_eq!(
                    list(&claims, GROUPS)?[0].as_string(),
                    Some(old.application.as_str())
                );
                assert_eq!(list(&claims, GROUPS)?.len(), 2);
            }
        }
        Ok(())
    }

    #[test]
    fn same_app_keeps_ordered_keychain_and_container_grants() -> Result<()> {
        let fake = Fake::default();
        let mut p = validate(vec![], fake.decode(b"org.example")?, ID, Some("phone"), 0)?;
        let mut claims = p.entitlements("org.example", Dictionary::new())?;
        let installed = Storage {
            application: text(&claims, APP_ID)?.to_owned(),
            team: p.summary.team.clone(),
            groups: vec!["TEAM123456.shared".into(), "TEAM123456.org.example".into()],
            containers: vec!["group.org.example".into()],
        };
        assert!(installed.has_shared_storage());
        assert!(installed.check_owner("OTHER12345", "org.example").is_err());
        assert!(installed.check_owner("TEAM123456", "other").is_err());
        assert!(installed.retain(&p, &mut claims, false).is_err());
        p.grants.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.org.example".into()]),
        );
        installed.retain(&p, &mut claims, false)?;
        assert_eq!(
            list(&claims, GROUPS)?[0].as_string(),
            Some("TEAM123456.shared")
        );
        assert_eq!(list(&claims, GROUPS)?.len(), 2);
        assert_eq!(
            list(&claims, CONTAINERS)?[0].as_string(),
            Some("group.org.example")
        );
        claims.insert(APP_ID.into(), "OTHER12345.org.example".into());
        assert!(installed.retain(&p, &mut claims, true).is_err());
        Ok(())
    }

    #[test]
    fn implicit_private_access_survives_but_wildcard_claims_never_transfer() -> Result<()> {
        let fake = Fake::default();
        let p = validate(vec![], fake.decode(b"org.example")?, ID, Some("phone"), 0)?;
        let mut claims = p.entitlements("org.example", Dictionary::new())?;
        let mut old = Storage {
            application: text(&claims, APP_ID)?.to_owned(),
            team: p.summary.team.clone(),
            groups: vec![],
            containers: vec![],
        };
        old.retain(&p, &mut claims, false)?;
        assert!(!old.has_shared_storage());
        for name in ["TEAM123456.*", "OTHER12345.shared"] {
            old.groups = vec![name.into()];
            assert!(old.retain(&p, &mut claims, false).is_err());
            old.retain(&p, &mut claims, true)?;
            assert!(!claims.contains_key(GROUPS));
        }
        Ok(())
    }

    #[test]
    fn account_precheck_rejects_shared_groups_but_accepts_the_app_group() {
        let mut claims = Dictionary::new();
        claims.insert(APP_ID.into(), "TEAM.org.example.app".into());
        claims.insert(
            GROUPS.into(),
            Value::Array(vec!["TEAM.org.example.app".into()]),
        );
        assert!(check_keychain_groups(&claims).is_ok());
        claims.insert(
            GROUPS.into(),
            Value::Array(vec!["TEAM.org.example.shared".into()]),
        );
        assert!(check_keychain_groups(&claims).is_err());
        claims.insert(GROUPS.into(), "invalid".into());
        assert!(check_keychain_groups(&claims).is_err());
    }

    #[test]
    fn strict_signing_requires_explicit_shared_grants() -> Result<()> {
        let fake = Fake::default();
        let mut p = validate(vec![], fake.decode(b"org.example")?, ID, Some("phone"), 0)?;
        let mut request = Dictionary::new();
        request.insert(
            GROUPS.into(),
            Value::Array(vec!["TEAM123456.shared".into()]),
        );
        assert!(p.entitlements("org.example", request.clone()).is_err());
        p.grants.insert(GROUPS.into(), request[GROUPS].clone());
        request.insert(
            CONTAINERS.into(),
            Value::Array(vec!["group.example".into()]),
        );
        p.grants
            .insert(CONTAINERS.into(), Value::Array(vec!["*".into()]));
        assert!(p.entitlements("org.example", request.clone()).is_err());
        p.grants
            .insert(CONTAINERS.into(), request[CONTAINERS].clone());
        let mut claims = p.entitlements("org.example", request.clone())?;
        assert_eq!(claims[GROUPS], request[GROUPS]);
        assert_eq!(claims[CONTAINERS], request[CONTAINERS]);
        let old = Storage {
            application: "TEAM123456.org.example".into(),
            team: p.summary.team.clone(),
            groups: vec![],
            containers: vec![],
        };
        assert!(old.retain(&p, &mut claims, false).is_err());
        Ok(())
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
            ("Extensions/Share.appex", "org.example.share"),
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
            run(
                &fake,
                &app,
                ID,
                profiles,
                Some("phone"),
                Signing {
                    separate,
                    debug: false,
                    source_id: None,
                    personal_team: None,
                    previous: None,
                },
                execute,
            )
        };
        assert!(attempt(&files[..1], false, true).is_err());
        assert_eq!(attempt(&files[3..], false, false)?.expires, EXPIRY);
        assert!(!app.join("embedded.mobileprovision").exists());
        assert!(fake.0.borrow().is_empty());
        let shared = |profiles: &[PathBuf], team: &str| {
            run(
                &fake,
                &app,
                ID,
                profiles,
                Some("phone"),
                Signing {
                    separate: false,
                    debug: false,
                    source_id: None,
                    personal_team: Some(team),
                    previous: None,
                },
                true,
            )
        };
        assert!(shared(&files[..1], "OTHER12345").is_err());
        assert!(shared(&files[1..2], "TEAM123456").is_err());
        assert!(shared(&files[..3], "TEAM123456").is_err());
        shared(&files[..1], "TEAM123456")?;
        for child in ["PlugIns/Widget.appex", "Extensions/Share.appex"] {
            assert_eq!(
                fs::read(app.join(child).join("embedded.mobileprovision"))?,
                b"org.example"
            );
        }
        fake.0.borrow_mut().clear();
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
    // Opt-in macOS diagnostic. Only ad hoc sign a disposable copy. The mock
    // profile is intentionally unusable for installation. No account access.
    #[test]
    #[ignore = "requires a local unencrypted IPA and macOS codesign"]
    fn check_local_personal_copy() -> Result<()> {
        struct AdHoc;
        impl Tools for AdHoc {
            fn check_identity(&self, _: &str) -> Result<()> {
                Ok(())
            }
            fn decode(&self, bytes: &[u8]) -> Result<Dictionary> {
                let mut data = Fake::default().decode(bytes)?;
                if std::env::var_os("IPALY_TEST_SHARING").is_some() {
                    data.get_mut("Entitlements")
                        .unwrap()
                        .as_dictionary_mut()
                        .unwrap()
                        .insert(
                            CONTAINERS.into(),
                            Value::Array(vec!["group.org.example".into()]),
                        );
                }
                if std::env::var_os("IPALY_TEST_TEAM_GROUP").is_some() {
                    let group = format!("group.{}", std::str::from_utf8(bytes)?);
                    data.get_mut("Entitlements")
                        .unwrap()
                        .as_dictionary_mut()
                        .unwrap()
                        .insert(CONTAINERS.into(), Value::Array(vec![group.into()]));
                }
                Ok(data)
            }
            fn claims(&self, path: &Path) -> Result<Dictionary> {
                Mac.claims(path)
            }
            fn seal(&self, paths: &[PathBuf], _: &str, claims: Option<&Dictionary>) -> Result<()> {
                Mac.seal(paths, "-", claims)
            }
        }
        let source = PathBuf::from(
            std::env::var_os("IPALY_TEST_ARCHIVE").context("Choose a local test fixture")?,
        );
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let copy = root.join("input.ipa");
        crate::workflow::snapshot(&source, &copy, 4 << 30)?;
        let mut inv = crate::package::unpack(&copy, root, false)?;
        let mut removed = inv
            .extensions
            .iter()
            .map(|b| b.path.clone())
            .collect::<Vec<_>>();
        let keep = std::env::var_os("IPALY_TEST_KEEP").is_some();
        if keep {
            ensure!(!removed.is_empty());
            removed.clear();
        }
        crate::package::omit(root, &mut inv, false, &removed)?;
        let selected: Vec<PathBuf> = std::env::var_os("IPALY_TEST_LIBRARY")
            .map(PathBuf::from)
            .into_iter()
            .collect();
        let (libraries, _) = crate::workflow::snapshot_libraries(root, &selected)?;
        crate::package::validate(root, &inv, false, &libraries)?;
        let team = "TEAM123456";
        ensure!(
            needs_personal_copy(root, &inv, team, true)? || !libraries.is_empty(),
            "Choose a foreign-team app"
        );
        let original = crate::account::ids(&inv, true)?;
        let matching = std::env::var_os("IPALY_TEST_MATCH").is_some();
        if matching {
            crate::package::personal_copy(root, &mut inv, team)?;
        }
        assert_eq!(crate::account::ids(&inv, false)?.len(), 1);
        let app = root.join(&inv.app.path);
        let new_id = bundle_id(&app)?;
        let profile = root.join("test.mobileprovision");
        fs::write(&profile, &new_id)?;
        let policy = Signing {
            separate: false,
            debug: false,
            source_id: Some(&original[0]),
            personal_team: Some(team),
            previous: None,
        };
        run(&AdHoc, &app, ID, &[profile], Some("phone"), policy, true)?;
        let claims = Mac.claims(&app)?;
        if !matching {
            assert_eq!(new_id, original[0]);
            for (ext, id) in inv.extensions.iter().zip(&original[1..]) {
                assert_eq!(&bundle_id(&root.join(&ext.path))?, id);
            }
        }
        let installed: Storage = plist::from_value(&Value::Dictionary(claims.clone()))?;
        let refreshed = Signing {
            previous: Some((&installed, false)),
            ..policy
        };
        run(
            &AdHoc,
            &app,
            ID,
            &[root.join("test.mobileprovision")],
            Some("phone"),
            refreshed,
            true,
        )?;
        assert_eq!(claims, Mac.claims(&app)?);
        assert_eq!(text(&claims, APP_ID)?, format!("{team}.{new_id}"));
        assert!(list(&claims, GROUPS)?.contains(&Value::String(format!("{team}.{new_id}"))));
        for ext in &inv.extensions {
            let path = root.join(&ext.path);
            assert!(bundle_id(&path)?.starts_with(&format!("{new_id}.")));
            let child = Mac.claims(&path)?;
            assert_eq!(text(&child, APP_ID)?, text(&claims, APP_ID)?);
            assert_eq!(text(&child, TEAM)?, team);
            if std::env::var_os("IPALY_TEST_SHARING").is_some() {
                assert_eq!(
                    list(&child, CONTAINERS)?,
                    &[Value::String("group.org.example".into())]
                );
                assert!(
                    list(&child, GROUPS)?[0]
                        .as_string()
                        .is_some_and(|group| group.starts_with("TEAM123456.shared."))
                );
                assert_eq!(child, claims);
            }
            assert!(list(&child, GROUPS)?.contains(&Value::String(format!("{team}.{new_id}"))));
            assert_eq!(
                fs::read(path.join("embedded.mobileprovision"))?,
                new_id.as_bytes()
            );
        }
        if std::env::var_os("IPALY_TEST_TEAM_GROUP").is_some() {
            assert_eq!(
                list(&claims, CONTAINERS)?,
                &[Value::String(format!("group.{new_id}"))]
            );
            let mut found = false;
            for ext in &inv.extensions {
                let path = root.join(&ext.path);
                let info: Dictionary = plist::from_file(path.join("Info.plist"))?;
                if info
                    .get("NSExtension")
                    .and_then(Value::as_dictionary)
                    .and_then(|d| d.get("NSExtensionPointIdentifier"))
                    .and_then(Value::as_string)
                    == Some("com.apple.share-services")
                {
                    let child = Mac.claims(&path)?;
                    assert_eq!(list(&child, CONTAINERS)?, list(&claims, CONTAINERS)?);
                    found = true;
                }
            }
            ensure!(found, "Expected a Share extension");
            println!("Host and Share have the same team-scoped App Group");
        }
        for library in &libraries {
            let image = crate::macho::read(library, 6)?;
            let id = image.id.context("Missing install name")?;
            let name = crate::package::library_name(&id).context("Missing library name")?;
            let canonical = format!("@rpath/{name}");
            let out = root.join("output.ipa");
            crate::package::pack(root, &out)?;
            let unpacked = tempfile::tempdir()?;
            let packaged = crate::package::unpack(&out, unpacked.path(), false)?;
            let path = unpacked.path().join(packaged.app.path);
            let info: Dictionary = plist::from_file(path.join("Info.plist"))?;
            let executable = path.join(text(&info, "CFBundleExecutable")?);
            let linked = crate::macho::read(&executable, 2)?;
            let direct = format!("@executable_path/Frameworks/{name}");
            let local = format!("@loader_path/Frameworks/{name}");
            assert_eq!(
                linked
                    .dependencies
                    .iter()
                    .filter(|d| *d == &direct || *d == &canonical || *d == &local)
                    .count(),
                1
            );
            let embedded = path.join("Frameworks").join(name);
            assert_eq!(
                crate::macho::read(&embedded, 6)?.id.as_ref(),
                Some(&canonical)
            );
            ensure!(
                Command::new(CODESIGN)
                    .args(["--verify", "--deep", "--strict"])
                    .arg(&path)
                    .arg(embedded)
                    .output()?
                    .status
                    .success(),
                "Repacked signatures failed"
            );
            println!("Verified a single link and embedded signature after repacking");
        }
        println!(
            "Verified {} extensions with one profile",
            inv.extensions.len()
        );
        Ok(())
    }
}
