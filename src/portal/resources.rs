//! Deliberately small responses. Do not expose DER, machine IDs, session
//! details or upstream payloads. Revocation has no implicit retry path.
use super::{AppIdsApi, CertificatesApi, DeveloperSession, DeveloperTeam, Ios};
use crate::{account::ResourceAction, workflow::hash_json};
use anyhow::{Context, Result, anyhow, ensure};
use isideload::dev::certificates::DevelopmentCertificate;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

fn expiry(date: Option<plist::Date>) -> Option<u64> {
    Some(
        SystemTime::from(date?)
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
}

fn display(value: Option<&str>) -> Option<String> {
    let name: String = value?
        .chars()
        .filter(|ch| {
            !ch.is_control() && !matches!(*ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(255)
        .collect();
    (!name.is_empty()).then_some(name)
}

#[derive(Serialize)]
struct Certificate {
    name: Option<String>,
    machine_name: Option<String>,
    serial: Option<String>,
    expires: Option<u64>,
    has_local_key: Option<bool>,
    saved_apps: Option<usize>,
    status: Option<String>,
    digest: Option<String>,
}

fn serial_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn describe(
    cert: &DevelopmentCertificate,
    team: &str,
    owner: &str,
    local: &[String],
    recipes: Option<&crate::refresh::Listing>,
) -> Result<Certificate> {
    let fingerprint = cert
        .cert_content
        .as_ref()
        .map(|der| super::fingerprint(der.as_ref()));
    let mut entry = Certificate {
        name: display(cert.name.as_deref()),
        machine_name: display(cert.machine_name.as_deref()),
        serial: cert.serial_number.clone().filter(|s| serial_ok(s)),
        expires: expiry(cert.expiration_date),
        has_local_key: fingerprint.as_ref().map(|id| local.contains(id)),
        saved_apps: fingerprint
            .as_ref()
            .and_then(|id| recipes?.using_identity(id)),
        status: display(cert.status.as_deref()),
        digest: None,
    };
    if entry.serial.is_some() {
        entry.digest = Some(hash_json(&(
            "revoke-ios-development-v1",
            team,
            owner,
            &cert.certificate_id,
            fingerprint,
            &entry,
        ))?);
    }
    Ok(entry)
}

fn authorize_revoke(certs: &[Certificate], serial: &str, confirm: &str) -> Result<()> {
    ensure!(
        serial_ok(serial),
        "Choose a certificate from the selected team"
    );
    let mut matches = certs.iter().filter(|c| {
        c.serial
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(serial))
    });
    let item = matches
        .next()
        .context("Certificate no longer listed. Refresh the account resources.")?;
    ensure!(
        matches.next().is_none()
            && item.serial.as_deref() == Some(serial)
            && item.digest.as_deref() == Some(confirm),
        "Certificate or account changed. Review the current certificate before revoking."
    );
    Ok(())
}

pub(super) async fn execute(
    session: &mut DeveloperSession,
    team: &DeveloperTeam,
    owner: &str,
    action: ResourceAction<'_>,
) -> Result<Value> {
    if matches!(action, ResourceAction::AppIds) {
        let response = session
            .list_app_ids(team, Ios)
            .await
            .map_err(|_| anyhow!("Cannot list registered App IDs"))?;
        let mut ids = response.app_ids;
        ids.sort_by(|a, b| a.identifier.cmp(&b.identifier));
        let apps = ids
            .iter()
            .map(|app| {
                json!({
                    "identifier":display(Some(&app.identifier)).unwrap_or_default(),
                    "name": display(Some(&app.name)),
                    "expires":expiry(app.expiration_date),
                })
            })
            .collect::<Vec<_>>();
        return Ok(
            json!({"team":team.team_id,"apps":apps,"available":response.available_quantity.filter(|n|*n>=0),"maximum":response.max_quantity}),
        );
    }
    let raw = session
        .list_ios_certs(team)
        .await
        .map_err(|_| anyhow!("Cannot list development certificates"))?;
    let local = crate::sign::identities()?;
    let recipes = crate::refresh::list().ok();
    let mut records = raw
        .iter()
        .map(|cert| describe(cert, &team.team_id, owner, &local, recipes.as_ref()))
        .collect::<Result<Vec<_>>>()?;
    records.sort_by(|a, b| a.serial.cmp(&b.serial));
    if let ResourceAction::Revoke { serial, confirm } = action {
        authorize_revoke(&records, serial, confirm)?;
        session
            .revoke_development_cert(team, serial, Ios)
            .await
            .map_err(|_| {
                anyhow!("Revocation unconfirmed. Refresh the certificate list before taking another action.")
            })?;
        return Ok(json!({"revoked":true}));
    }
    Ok(json!({"team": team.team_id, "certificates": records}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revocation_binds_the_account_team_serial_and_key() -> Result<()> {
        let mut raw = DevelopmentCertificate {
            name: Some("Development".into()),
            serial_number: Some("12AB".into()),
            status: Some("issued".into()),
            cert_content: Some(plist::Data::new(b"abc".to_vec())),
            certificate_id: Some("record".into()),
            machine_id: Some("hidden".into()),
            machine_name: Some("Demo".into()),
            certificate_platform: None,
            certificate_type: None,
            status_code: None,
            expiration_date: None,
        };
        let row = describe(&raw, "team", "account", &[], None)?;
        let digest = row.digest.clone().unwrap();
        let data = serde_json::to_string(&row)?;
        assert!(
            !data.contains("hidden") && !data.contains("record") && !data.contains("cert_content")
        );
        let check = |row| authorize_revoke(&[row], "12AB", &digest);
        check(row)?;
        let known = describe(
            &raw,
            "team",
            "account",
            &[],
            Some(&crate::refresh::Listing::default()),
        )?;
        assert_eq!(known.saved_apps, Some(0));
        assert!(check(known).is_err());
        assert!(check(describe(&raw, "team", "other", &[], None)?).is_err());
        assert!(check(describe(&raw, "other", "account", &[], None)?).is_err());
        assert!(
            check(describe(
                &raw,
                "team",
                "account",
                &[super::super::fingerprint(b"abc")],
                None
            )?)
            .is_err()
        );
        let pair = [
            describe(&raw, "team", "account", &[], None)?,
            describe(&raw, "team", "account", &[], None)?,
        ];
        assert!(authorize_revoke(&pair, "12AB", &digest).is_err());
        raw.serial_number = Some("00".into());
        assert!(check(describe(&raw, "team", "account", &[], None)?).is_err());
        raw.serial_number = None;
        assert!(
            describe(&raw, "team", "account", &[], None)?
                .digest
                .is_none()
        );
        Ok(())
    }
}
