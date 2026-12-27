//! Developer account operations are restricted to reviewed, exact iOS IDs.
//! Never forward raw developer-service errors or plist attachments to the UI.
mod groups;
mod resources;
use anyhow::{Context, Result, anyhow, ensure};
use isideload::dev::{
    app_ids::{AppId, AppIdsApi, ListAppIdsResponse},
    developer_session::DeveloperSession,
    device_type::DeveloperDeviceType::Ios,
    devices::{DeveloperDevice, DevicesApi},
    teams::{DeveloperTeam, TeamsApi},
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

// Only normalize the optional separator of a modern 8+16 hex UDID.
// Never infer device identity from a name, suffix or portal record ID.
pub(crate) fn same_device(a: &str, b: &str) -> bool {
    fn compact(s: &str) -> Option<String> {
        let s = s.trim();
        let id = match s.split_once('-') {
            Some((head, tail)) if head.len() == 8 && tail.len() == 16 => format!("{head}{tail}"),
            None if s.len() == 24 => s.to_owned(),
            _ => return None,
        };
        id.bytes()
            .all(|c| c.is_ascii_hexdigit())
            .then(|| id.to_ascii_uppercase())
    }
    a.eq_ignore_ascii_case(b) || compact(a).zip(compact(b)).is_some_and(|(x, y)| x == y)
}

fn validate_ids(device: &str, ids: &[String]) -> Result<()> {
    let hex = |s: &str| s.bytes().all(|c| c.is_ascii_hexdigit());
    ensure!(
        device.len() == 40 && hex(device)
            || device
                .split_once('-')
                .is_some_and(|(a, b)| a.len() == 8 && b.len() == 16 && hex(a) && hex(b)),
        "Select a valid iOS device"
    );
    validate_bundle_ids(ids)
}

pub(crate) fn validate_bundle_ids(ids: &[String]) -> Result<()> {
    ensure!(
        (1..=257).contains(&ids.len()),
        "Select a main app and at most 256 extensions"
    );
    let prefix = format!("{}.", ids[0]);
    let mut seen = BTreeSet::new();
    for (i, id) in ids.iter().enumerate() {
        ensure!(
            id.len() <= 255
                && id.contains('.')
                && id.split('.').all(|label| !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')),
            "Use exact reverse-domain App IDs"
        );
        ensure!(
            i == 0 || id.starts_with(&prefix),
            "An extension ID is outside the main app namespace"
        );
        ensure!(seen.insert(id.to_ascii_lowercase()), "Duplicate App IDs");
    }
    Ok(())
}

fn existing<'a>(ids: &'a [AppId], id: &str) -> Result<Option<&'a AppId>> {
    let mut matches = ids.iter().filter(|e| e.identifier.eq_ignore_ascii_case(id));
    let entry = matches.next();
    if let Some(record) = entry {
        ensure!(
            matches.next().is_none() && record.identifier == id && !record.app_id_id.is_empty(),
            "Ambiguous App ID {id}. Review exact spelling and registrations"
        );
        ensure!(
            record
                .expiration_date
                .is_none_or(|d| SystemTime::from(d) > SystemTime::now()),
            "Registration for {id} expired. Review it in your developer account"
        );
    }
    Ok(entry)
}

use isideload::dev::certificates::CertificatesApi;
use sha1::{Digest, Sha1};

#[derive(Serialize, serde::Deserialize, Clone)]
pub struct Team {
    pub id: String,
    pub name: String,
}

#[derive(Serialize, PartialEq, Eq)]
pub struct Preview {
    pub ids: Vec<String>,
    pub new_ids: Vec<String>,
    pub app_group: Option<groups::GroupPlan>,
    pub register_device: bool,
    pub create_certificate: bool,
    pub team: String,
    pub device: String,
    pub available: Option<i64>,
    pub identities: Vec<String>,
}

impl Preview {
    pub fn can_reuse(&self) -> bool {
        !self.register_device
            && !self.create_certificate
            && self.app_group.is_none()
            && self.new_ids.is_empty()
            && !self.identities.is_empty()
    }
}

pub async fn teams(session: &mut DeveloperSession) -> Result<Vec<Team>> {
    let mut list = session
        .list_teams()
        .await
        .map_err(|_| {
            anyhow!("Cannot list development teams. Check sign-in and developer agreements")
        })?
        .into_iter()
        .map(|t| Team {
            name: t.name.unwrap_or_else(|| t.team_id.clone()),
            id: t.team_id,
        })
        .collect::<Vec<_>>();
    list.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(list)
}

struct State {
    team: DeveloperTeam,
    records: Vec<AppId>,
    plan: Preview,
}

fn estimate(
    team: &str,
    device: &str,
    ids: &[String],
    devices: &[DeveloperDevice],
    response: &ListAppIdsResponse,
    identities: Vec<String>,
) -> Result<Preview> {
    let mut new_ids = Vec::new();
    for id in ids {
        if existing(&response.app_ids, id)?.is_none() {
            new_ids.push(id.clone())
        }
    }
    let registered = devices
        .iter()
        .find(|d| same_device(&d.device_number, device));
    if let Some(status) = registered.and_then(|d| d.status.as_deref()) {
        ensure!(
            !status.eq_ignore_ascii_case("disabled") && !status.eq_ignore_ascii_case("inactive"),
            "Device disabled on this team. Review it before proceeding"
        );
    }
    Ok(Preview {
        ids: ids.to_vec(),
        new_ids,
        app_group: None,
        register_device: registered.is_none(),
        create_certificate: identities.is_empty(),
        team: team.into(),
        device: device.into(),
        available: response.available_quantity.filter(|n| *n >= 0),
        identities,
    })
}

async fn confirmed_team(session: &mut DeveloperSession, team: &str) -> Result<DeveloperTeam> {
    session
        .list_teams()
        .await
        .map_err(|_| anyhow!("Cannot confirm team membership. Check sign-in"))?
        .into_iter()
        .find(|t| t.team_id == team)
        .context("Selected team is unavailable")
}

fn fingerprint(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut handle = String::with_capacity(40);
    for b in Sha1::digest(bytes) {
        let _ = write!(handle, "{b:02X}");
    }
    handle
}

pub(crate) async fn account_resources(
    session: &mut DeveloperSession,
    team: &str,
    owner: &str,
    action: crate::account::ResourceAction<'_>,
) -> Result<serde_json::Value> {
    let team = confirmed_team(session, team).await?;
    resources::execute(session, &team, owner, action).await
}

async fn inspect(
    session: &mut DeveloperSession,
    team: &str,
    device: &str,
    ids: &[String],
) -> Result<State> {
    validate_ids(device, ids)?;
    let team = confirmed_team(session, team).await?;
    let devices = session
        .list_devices(&team, Ios)
        .await
        .map_err(|_| anyhow!("Cannot check registered devices"))?;
    let response = session
        .list_app_ids(&team, Ios)
        .await
        .map_err(|_| anyhow!("Cannot check registered App IDs"))?;
    let certs = session
        .list_ios_certs(&team)
        .await
        .map_err(|_| anyhow!("Cannot check team development certificates"))?;
    let mut local = crate::sign::identities()?;
    let remote = certs
        .iter()
        .filter(|c| {
            c.expiration_date
                .is_none_or(|d| SystemTime::from(d) > SystemTime::now())
        })
        .filter_map(|c| c.cert_content.as_ref())
        .map(|data| fingerprint(data.as_ref()))
        .collect::<BTreeSet<_>>();
    local.retain(|id| remote.contains(id));
    local.sort();
    local.dedup();
    let plan = estimate(&team.team_id, device, ids, &devices, &response, local)?;
    Ok(State {
        team,
        records: response.app_ids,
        plan,
    })
}

pub async fn preview(
    session: &mut DeveloperSession,
    team: &str,
    device: &str,
    ids: &[String],
    group_targets: &[String],
) -> Result<Preview> {
    let mut state = inspect(session, team, device, ids).await?;
    groups::inspect(session, &mut state, group_targets).await?;
    Ok(state.plan)
}

fn destinations(dir: &Path, count: usize) -> Result<Vec<PathBuf>> {
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "Use a private working directory for profiles"
    );
    let paths = (0..count)
        .map(|i| dir.join(format!("{i}.mobileprovision")))
        .collect::<Vec<_>>();
    for p in &paths {
        ensure!(
            !p.try_exists()? && !p.is_symlink(),
            "Profile destination already exists"
        )
    }
    Ok(paths)
}

async fn download(
    session: &mut DeveloperSession,
    state: &State,
    paths: &[PathBuf],
    identities: &[String],
) -> Result<String> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut candidates = identities.to_vec();
    for (id, path) in state.plan.ids.iter().zip(paths) {
        let app = existing(&state.records, id)?.context("Missing approved registration")?;
        let profile = session
            .download_team_provisioning_profile(&state.team, app, Ios)
            .await
            .map_err(|_| {
                anyhow!(
                    "Apple did not return a profile for {id}. Review registrations before retrying"
                )
            })?;
        let raw: &[u8] = profile.encoded_profile.as_ref();
        ensure!(
            profile.app_id_id == app.app_id_id && (1..=4 * 1024 * 1024).contains(&raw.len()),
            "Unexpected profile for {id}"
        );
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(raw)?;
        file.sync_all()?;
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        candidates.retain(|identity| {
            crate::sign::candidate(path, identity, &state.plan.device, &state.team.team_id, id)
                .is_ok_and(|expires| expires > now)
        });
        ensure!(
            !candidates.is_empty(),
            "No compatible unexpired profile for {id} and the selected device, team and signing identity"
        );
    }
    candidates
        .into_iter()
        .next()
        .context("No common signing identity")
}

fn authorize(current: &Preview, approved: &Preview) -> Result<()> {
    ensure!(
        current == approved,
        "Account state changed. Review device, IDs and signing identity again"
    );
    if let Some(available) = current.available {
        ensure!(
            current.new_ids.len() <= usize::try_from(available)?,
            "Insufficient available App IDs. Wait for old registrations to expire or choose a different extension policy"
        );
    }
    Ok(())
}

/// Registration changes require explicit approval. Recheck even for reuse. Failed
/// mutations may already be visible on Apple servers. Never retry them here.
pub async fn prepare(
    session: &mut DeveloperSession,
    team: &str,
    device: &str,
    device_name: &str,
    preview: &Preview,
    dir: &Path,
) -> Result<(String, Vec<PathBuf>)> {
    let mut state = inspect(session, team, device, &preview.ids).await?;
    let targets = preview
        .app_group
        .as_ref()
        .map_or(&[][..], |g| g.assign.as_slice());
    let group = groups::inspect(session, &mut state, targets).await?;
    authorize(&state.plan, preview)?;
    let paths = destinations(dir, preview.ids.len())?;
    let mut identities = preview.identities.clone();
    if preview.create_certificate {
        identities.push(crate::certificate::issue(session, &state.team).await?);
    }
    if preview.register_device {
        let record = session
            .add_device(&state.team, device_name, device, Ios)
            .await
            .map_err(|_| {
                anyhow!("Device registration did not complete. Review team devices before retrying")
            })?;
        ensure!(
            same_device(&record.device_number, device),
            "Apple returned a different device"
        );
    }
    for id in &preview.new_ids {
        let name = id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(64)
            .collect::<String>();
        let app=session.add_app_id(&state.team,&name,id,Ios).await
            .map_err(|_|anyhow!("Registration of {id} did not complete. Check the ID and review team registrations before retrying"))?;
        ensure!(
            app.identifier == *id && !app.app_id_id.is_empty(),
            "Unexpected App ID returned. Review team registrations"
        );
        state.records.push(app);
    }
    groups::prepare(session, &state, group).await?;
    let identity = download(session, &state, &paths, &identities).await?;
    if let Some(group) = &state.plan.app_group {
        for (id, path) in state.plan.ids.iter().zip(&paths) {
            if group.assign.contains(id) {
                ensure!(
                    crate::sign::profile_grants_container(path, &group.identifier)?,
                    "Apple’s profile for {id} does not grant the approved App Group. Review account changes before retrying."
                );
            }
        }
    }
    Ok((identity, paths))
}

fn renewal_allowed(p: &Preview, identity: &str) -> Result<()> {
    ensure!(
        p.can_reuse()
            && p.identities
                .iter()
                .any(|id| id.eq_ignore_ascii_case(identity)),
        "Personal signing setup changed. Review the device, App IDs and Keychain identity manually"
    );
    Ok(())
}

/// No registration, certificate issuance, fallback or identity changes.
pub async fn renew(
    session: &mut DeveloperSession,
    team: &str,
    device: &str,
    ids: &[String],
    identity: &str,
    dir: &Path,
) -> Result<Vec<PathBuf>> {
    let state = inspect(session, team, device, ids).await?;
    renewal_allowed(&state.plan, identity)?;
    let paths = destinations(dir, ids.len())?;
    download(session, &state, &paths, &[identity.to_owned()]).await?;
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    const PHONE: &str = "00008101-001234567890ABCD";
    fn response() -> ListAppIdsResponse {
        ListAppIdsResponse {
            app_ids: vec![AppId {
                app_id_id: "reg1".into(),
                identifier: "org.example.app".into(),
                name: "Example".into(),
                features: plist::Dictionary::new(),
                expiration_date: None,
            }],
            max_quantity: Some(10),
            available_quantity: Some(1),
        }
    }
    #[test]
    fn team_suffix_reuses_only_an_exact_registration() -> Result<()> {
        let team = "TEST123456";
        let target = crate::package::team_bundle_id("org.example.reader", team);
        assert_eq!(target, "org.example.reader.TEST123456");
        assert_eq!(crate::package::team_bundle_id(&target, team), target);
        let mut res = response();
        res.app_ids[0].identifier = target.clone();
        let ids = [target];
        let plan = estimate(team, PHONE, &ids, &[], &res, vec![])?;
        assert!(plan.new_ids.is_empty());
        assert!(plan.register_device);
        res.app_ids[0].identifier.push_str(".widget");
        assert_eq!(estimate(team, PHONE, &ids, &[], &res, vec![])?.new_ids, ids);
        Ok(())
    }

    #[test]
    fn device_registration_checks_the_entire_identifier() -> Result<()> {
        let mut device = DeveloperDevice {
            name: None,
            device_id: None,
            device_number: PHONE.replace('-', "").to_lowercase(),
            status: None,
        };
        let check = |d: &DeveloperDevice| {
            estimate(
                "T",
                PHONE,
                &["org.example.app".into()],
                std::slice::from_ref(d),
                &response(),
                vec![],
            )
        };
        assert!(!check(&device)?.register_device);
        device.status = Some("Disabled".into());
        assert!(check(&device).is_err());
        device.device_number.replace_range(0..1, "1");
        assert!(check(&device)?.register_device);
        assert!(!same_device(PHONE, &PHONE[9..]));
        assert!(!same_device(PHONE, &PHONE.replace('-', "--")));
        Ok(())
    }

    #[test]
    fn exact_registrations_only() -> Result<()> {
        let ids = [
            "org.example.app",
            "org.example.app.share",
            "org.example.app.widget",
        ]
        .map(String::from);
        let mut res = response();
        let main = estimate("T", PHONE, &ids[..1], &[], &res, vec![])?;
        assert!(main.new_ids.is_empty() && main.create_certificate && main.register_device);
        let separate = estimate("T", PHONE, &ids, &[], &res, vec![])?;
        assert_eq!(separate.new_ids, &ids[1..]);
        assert!(authorize(&separate, &separate).is_err());
        assert!(authorize(&main, &separate).is_err());
        res.available_quantity = Some(-1);
        assert!(
            estimate("T", PHONE, &ids, &[], &res, vec![])?
                .available
                .is_none()
        );
        assert!(existing(&res.app_ids, "org.example.App").is_err());
        for id in [
            "org.something",
            "org.example.app.*",
            "org.example.app",
            "org.example.app..Widget",
        ] {
            assert!(validate_ids(PHONE, &[ids[0].clone(), id.into()]).is_err());
        }
        Ok(())
    }
    #[test]
    fn provisioning_a_group_always_requires_review() -> Result<()> {
        let devices = [DeveloperDevice {
            name: None,
            device_number: PHONE.into(),
            device_id: None,
            status: None,
        }];
        let ids = ["org.example.app".to_owned()];
        let response = response();
        let base = || estimate("T", PHONE, &ids, &devices, &response, vec!["CERT".into()]);
        let mut plan = base()?;
        assert!(plan.can_reuse());
        let (group, _) = groups::estimate(&ids, &ids, &response.app_ids, &[])?;
        assert_eq!(group.identifier, "group.org.example.app");
        plan.app_group = Some(group);
        assert!(!plan.can_reuse());
        assert!(authorize(&plan, &base()?).is_err());
        assert!(renewal_allowed(&plan, "CERT").is_err());
        authorize(&plan, &plan)?;
        Ok(())
    }

    #[test]
    fn renewal_requires_every_resource() -> Result<()> {
        let phones = [DeveloperDevice {
            name: None,
            device_number: PHONE.into(),
            device_id: None,
            status: None,
        }];
        let mut p = estimate(
            "T",
            PHONE,
            &["org.example.app".into()],
            &phones,
            &response(),
            vec!["CERT".into()],
        )?;
        assert!(p.can_reuse());
        p.create_certificate = true;
        assert!(!p.can_reuse());
        p.create_certificate = false;
        renewal_allowed(&p, "CERT")?;
        assert!(renewal_allowed(&p, "OTHER").is_err());
        p.register_device = true;
        assert!(!p.can_reuse());
        assert!(renewal_allowed(&p, "CERT").is_err());
        p.register_device = false;
        p.new_ids.push("org.example.app".into());
        assert!(!p.can_reuse());
        assert!(renewal_allowed(&p, "CERT").is_err());
        Ok(())
    }
}
