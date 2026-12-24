//! Single-attempt development certificate issuance after explicit user approval.
//! The private key reaches Keychain before the CSR reaches Apple, so a dropped
//! response cannot strand an issued certificate without its corresponding key.
use anyhow::{Context, Result, ensure};
use isideload::dev::{
    certificates::CertificatesApi, developer_session::DeveloperSession,
    device_type::DeveloperDeviceType, teams::DeveloperTeam,
};
use openssl::{
    asn1::Asn1Time,
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private, Public},
    rsa::Rsa,
    x509::{X509, X509NameBuilder, X509Req},
};
use security_framework::os::macos::{import_export::ImportOptions, keychain::SecKeychain};
use sha1::{Digest, Sha1};
use zeroize::Zeroizing;

const LABEL: &str = "IPAly";

fn csr(key: &PKey<Private>) -> Result<String> {
    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_nid(Nid::COMMONNAME, LABEL)?;
    let mut request = X509Req::builder()?;
    request.set_version(0)?;
    request.set_subject_name(&name.build())?;
    request.set_pubkey(key)?;
    request.sign(key, MessageDigest::sha256())?;
    Ok(String::from_utf8(request.build().to_pem()?)?)
}

fn prepare(keychain: &SecKeychain) -> Result<(String, PKey<Public>)> {
    let private = PKey::from_rsa(Rsa::generate(2048)?)?;
    let request = csr(&private)?;
    let public = PKey::public_key_from_der(&private.public_key_to_der()?)?;
    let pem = Zeroizing::new(private.rsa()?.private_key_to_pem()?);
    ImportOptions::new()
        .filename("development.key")
        .keychain(keychain)
        .import(&pem)
        .context("Could not save the private key. Unlock the default Keychain first")?;
    Ok((request, public))
}

fn verify(der: &[u8], expected: &PKey<Public>, team: &str) -> Result<String> {
    let cert = X509::from_der(der).context("Apple returned an unreadable certificate")?;
    ensure!(
        cert.to_der()? == der && cert.public_key()?.public_eq(expected),
        "Certificate does not match the requested key"
    );
    let mut units = cert
        .subject_name()
        .entries_by_nid(Nid::ORGANIZATIONALUNITNAME);
    ensure!(
        units
            .next()
            .is_some_and(|unit| unit.data().as_slice() == team.as_bytes())
            && units.next().is_none(),
        "Certificate does not match the selected team"
    );
    let now = Asn1Time::days_from_now(0)?;
    ensure!(
        cert.not_before() <= now && cert.not_after() > now,
        "Certificate is outside its validity period"
    );
    // Match the identity selector used by macOS codesign.
    use std::fmt::Write;
    let mut fingerprint = String::with_capacity(40);
    for byte in Sha1::digest(der) {
        write!(fingerprint, "{byte:02X}")?;
    }
    Ok(fingerprint)
}

/// Submit exactly one CSR. Never revoke, retry issuance, or expose upstream
/// response bodies. A failed submission may leave a private key in Keychain.
pub async fn issue(session: &mut DeveloperSession, team: &DeveloperTeam) -> Result<String> {
    let keychain = SecKeychain::default().context("Open your default Keychain and try again")?;
    let (request, public) = prepare(&keychain)?;
    let receipt = session
        .submit_development_csr(team, request, LABEL.into(), DeveloperDeviceType::Ios)
        .await
        .map_err(|_| anyhow::anyhow!(
            "Certificate request unconfirmed. Check certificate limits before retrying. No revocations were requested"
        ))?;
    let certs = session.list_ios_certs(team).await.map_err(|_| {
        anyhow::anyhow!("Check the issued certificate in your developer account. Lookup failed")
    })?;
    let der = certs
        .iter()
        .find(|c| c.certificate_id.as_ref() == Some(&receipt.cert_request_id))
        .and_then(|c| c.cert_content.as_ref())
        .context("Certificate requested but unavailable. Check your account before retrying")?
        .as_ref();
    let fingerprint = verify(der, &public, &team.team_id)?;
    ImportOptions::new()
        .filename("development.der")
        .keychain(&keychain)
        .import(der)
        .context("Import failed. Download the issued certificate and open it in Keychain Access")?;
    ensure!(
        crate::sign::identities()?.contains(&fingerprint),
        "Certificate imported but not valid for signing. Check Keychain Access and the Apple developer certificate chain"
    );
    Ok(fingerprint)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csr_and_matching_certificate_are_bound_to_the_key_and_team() -> Result<()> {
        let private = PKey::from_rsa(Rsa::generate(2048)?)?;
        let pem = csr(&private)?;
        assert!(!pem.contains("PRIVATE KEY"));
        let request = X509Req::from_pem(pem.as_bytes())?;
        let public = request.public_key()?;
        assert!(request.verify(&public)?);
        assert!(private.public_eq(&public));
        let mut name = X509NameBuilder::new()?;
        name.append_entry_by_nid(Nid::ORGANIZATIONALUNITNAME, "TEST123456")?;
        let name = name.build();
        let mut cert = X509::builder()?;
        cert.set_version(2)?;
        let serial = openssl::bn::BigNum::from_u32(1)?.to_asn1_integer()?;
        cert.set_serial_number(&serial)?;
        cert.set_subject_name(&name)?;
        cert.set_issuer_name(&name)?;
        cert.set_pubkey(&public)?;
        let start = Asn1Time::days_from_now(0)?;
        let end = Asn1Time::days_from_now(1)?;
        cert.set_not_before(&start)?;
        cert.set_not_after(&end)?;
        cert.sign(&private, MessageDigest::sha256())?;
        let der = cert.build().to_der()?;
        // Parse in memory, without supplying a destination Keychain.
        let mut items = security_framework::os::macos::import_export::SecItems::default();
        let private_pem = Zeroizing::new(private.rsa()?.private_key_to_pem()?);
        ImportOptions::new()
            .filename("development.key")
            .items(&mut items)
            .import(&private_pem)?;
        ImportOptions::new()
            .filename("development.der")
            .items(&mut items)
            .import(&der)?;
        assert_eq!(items.keys.len(), 1);
        assert_eq!(items.certificates.len(), 1);
        let fingerprint = verify(&der, &public, "TEST123456")?;
        assert_eq!(fingerprint.len(), 40);
        assert!(verify(&der, &public, "OTHER12345").is_err());
        let other = PKey::from_rsa(Rsa::generate(2048)?)?;
        let other = PKey::public_key_from_der(&other.public_key_to_der()?)?;
        assert!(verify(&der, &other, "TEST123456").is_err());
        Ok(())
    }
}
