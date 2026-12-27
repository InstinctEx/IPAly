//! Provision only an explicitly requested container in the selected host's
//! namespace. The portal's list does not prove which App IDs are linked to a
//! group. Never infer assignments from the feature bit alone.
use super::{AppId, AppIdsApi, DeveloperSession, Ios, State, existing};
use anyhow::{Context, Result, anyhow, ensure};
use isideload::dev::app_groups::{AppGroup, AppGroupsApi};
use serde::Serialize;

const FEATURE: &str = "APG3427HIY";

#[derive(Serialize, PartialEq, Eq)]
pub struct GroupPlan {
    pub identifier: String,
    pub create: bool,
    pub enable: Vec<String>,
    pub assign: Vec<String>,
    // Bind identifiers from Apple's responses without publishing opaque IDs.
    state_digest: String,
}

pub(super) fn estimate(
    ids: &[String],
    targets: &[String],
    records: &[AppId],
    groups: &[AppGroup],
) -> Result<(GroupPlan, Option<AppGroup>)> {
    super::validate_bundle_ids(ids)?;
    super::validate_bundle_ids(targets)?;
    let identifier = format!("group.{}", ids[0]);
    ensure!(
        identifier.len() <= 255 && targets[0] == ids[0] && targets.iter().all(|t| ids.contains(t)),
        "App Group targets must be the host and its reviewed signing IDs"
    );
    let mut matching = groups
        .iter()
        .filter(|g| g.identifier.eq_ignore_ascii_case(&identifier));
    let found = matching.next();
    if let Some(record) = found {
        ensure!(
            matching.next().is_none()
                && record.identifier == identifier
                && !record.application_group.is_empty(),
            "Ambiguous App Group. Review the exact identifiers on this team."
        );
    }
    let mut enable = Vec::new();
    let mut bindings = Vec::new();
    for target in targets {
        let app = existing(records, target)?;
        bindings.push(app.map(|a| &a.app_id_id));
        if !app.is_some_and(|a| {
            a.features.get(FEATURE).and_then(plist::Value::as_boolean) == Some(true)
        }) {
            enable.push(target.clone());
        }
    }
    Ok((
        GroupPlan {
            identifier,
            create: found.is_none(),
            enable,
            assign: targets.to_vec(),
            state_digest: crate::workflow::hash_json(&(
                found.map(|g| &g.application_group),
                bindings,
            ))?,
        },
        found.cloned(),
    ))
}

pub(super) async fn inspect(
    session: &mut DeveloperSession,
    state: &mut State,
    targets: &[String],
) -> Result<Option<AppGroup>> {
    if targets.is_empty() {
        return Ok(None);
    }
    let groups = session
        .list_app_groups(&state.team, Ios)
        .await
        .map_err(|_| {
            anyhow!("Cannot inspect App Groups on this team. Turn off App Group setup to use existing profiles.")
        })?;
    let (plan, record) = estimate(&state.plan.ids, targets, &state.records, &groups)?;
    state.plan.app_group = Some(plan);
    Ok(record)
}

pub(super) async fn prepare(
    session: &mut DeveloperSession,
    state: &State,
    record: Option<AppGroup>,
) -> Result<()> {
    let Some(plan) = &state.plan.app_group else {
        return Ok(());
    };
    for id in &plan.enable {
        let app = existing(&state.records, id)?.context("Missing approved app")?;
        if app.features.get(FEATURE).and_then(plist::Value::as_boolean) == Some(true) {
            continue;
        }
        let mut features = plist::Dictionary::new();
        features.insert(FEATURE.into(), true.into());
        let updated = session
            .update_app_id(&state.team, app, features, Ios)
            .await
            .map_err(|_| {
                anyhow!("Apple did not confirm enabling App Groups for {id}. Review the team before retrying.")
            })?;
        ensure!(
            updated.app_id_id == app.app_id_id
                && updated.identifier == *id
                && updated
                    .features
                    .get(FEATURE)
                    .and_then(plist::Value::as_boolean)
                    == Some(true),
            "Apple did not confirm the requested App Group capability"
        );
    }
    let group = match record {
        Some(group) => group,
        None => {
            ensure!(plan.create, "App Group changed. Review the team.");
            session
                .add_app_group(&state.team, &plan.identifier, &plan.identifier, Ios)
                .await
                .map_err(|_| {
                    anyhow!(
                        "App Group creation unconfirmed. Review this team’s groups before retrying."
                    )
                })?
        }
    };
    ensure!(
        group.identifier == plan.identifier && !group.application_group.is_empty(),
        "Unexpected App Group returned. Review team registrations."
    );
    for id in &plan.assign {
        let app = existing(&state.records, id)?.context("Missing reviewed group target")?;
        session
            .assign_app_group(&state.team, &group, app, Ios)
            .await
            .map_err(|_| {
                anyhow!("App Group assignment unconfirmed for {id}. Review team registrations before retrying.")
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_group_scope_and_review_binding() -> Result<()> {
        let ids = ["org.example", "org.example.widget", "org.example.share"].map(str::to_owned);
        let targets = [ids[0].clone(), ids[2].clone()];
        let (first, _) = estimate(&ids, &targets, &[], &[])?;
        assert!(first.create && first.enable == targets && first.assign == targets);
        let group = AppGroup {
            name: None,
            identifier: "group.org.example".into(),
            application_group: "token".into(),
        };
        let mut record = AppId {
            app_id_id: "reg".into(),
            identifier: ids[0].clone(),
            name: "Example".into(),
            features: plist::Dictionary::new(),
            expiration_date: None,
        };
        record.features.insert(FEATURE.into(), true.into());
        let (reuse, _) = estimate(&ids, &targets, &[record], std::slice::from_ref(&group))?;
        assert!(!reuse.create && reuse.enable == [ids[2].clone()]);
        assert_ne!(first.state_digest, reuse.state_digest);
        assert!(estimate(&ids, &targets, &[], &[group.clone(), group]).is_err());
        for bad in ["org.example.*", "org.other", "org.example.other"] {
            assert!(estimate(&ids, &[ids[0].clone(), bad.into()], &[], &[]).is_err());
        }
        Ok(())
    }
}
