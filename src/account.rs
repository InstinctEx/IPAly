//! Interactive authentication is isolated from unattended token-only provisioning.
use crate::{Mode, local_anisette::LocalAnisette, portal, refresh::Attention, usb, workflow};
use anyhow::{Context, Result, anyhow, ensure};
use isideload::{
    anisette::remote_v3::{ANISETTE_STATE_KEY, RemoteV3AnisetteProvider},
    auth::apple_account::{
        AppToken, AppleAccount, TwoFactorCallbackParams, TwoFactorCallbackResponse as Answer,
    },
    dev::developer_session::DeveloperSession,
    util::{
        keyring_storage::KeyringStorage,
        storage::{InMemoryStorage, SideloadingStorage},
    },
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, IsTerminal, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

const SERVICE: &str = "local.sideloader.ipa-inspect.apple";
const SESSION: &str = "developer-session-v1";
const AUTH_PROVIDER_VERSION: u8 = 3;
const LOGIN_ERROR: &str = "Apple sign-in failed. Check your account, verification code and network. The authentication service may be unavailable.";
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct LoginDiagnostic(String);

fn diagnostic(report: rootcause::Report) -> anyhow::Error {
    LoginDiagnostic(isideload::safe_auth_failure(&report)).into()
}

pub fn login_failure(error: &anyhow::Error) -> Value {
    let message = error
        .downcast_ref::<LoginDiagnostic>()
        .map(|e| e.0.as_str())
        .unwrap_or_else(|| {
            if error.to_string() == KEYCHAIN_ERROR {
                KEYCHAIN_ERROR
            } else {
                LOGIN_ERROR
            }
        });
    json!({"event": "failed", "message": message})
}

const KEYCHAIN_ERROR: &str =
    "Unlock the login Keychain and allow IPAly to access its saved session.";
fn storage() -> KeyringStorage {
    KeyringStorage::new(SERVICE.into())
}
fn local_storage() -> KeyringStorage {
    KeyringStorage::new(format!("{SERVICE}.local-anisette-v{AUTH_PROVIDER_VERSION}"))
}

/// A selected provider is bound to its own virtual ADI state and developer session.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AuthenticationSource {
    remote: Option<String>,
}

impl AuthenticationSource {
    fn parse(value: &str) -> Result<Self> {
        if value == "local" {
            return Ok(Self { remote: None });
        }
        let remote = RemoteV3AnisetteProvider::normalize_remote_url(value)
            .map_err(|_| LoginDiagnostic("Enter an HTTPS Anisette V3 server URL without embedded credentials or query parameters.".into()))?;
        Ok(Self {
            remote: Some(remote),
        })
    }

    fn label(&self) -> &str {
        self.remote.as_deref().unwrap_or("local")
    }

    fn current_mac_profile(&self) -> bool {
        matches!(
            self.remote.as_deref(),
            Some(
                "https://ani3.stikstore.app"
                    | "https://ani.stikstore.app"
                    | "https://new.ani.sidestore.io"
                    | "https://ani.sidestore.io"
                    | "https://ani.sidestore.zip"
                    | "https://ani.iloader.app"
                    | "https://ani2.iloader.app"
                    | "https://mac-ani.jkcoxson.com"
                    | "https://anisette.lillq.me"
            )
        )
    }

    fn storage(&self) -> Result<KeyringStorage> {
        match &self.remote {
            None => Ok(local_storage()),
            Some(url) => {
                let hash =
                    workflow::hash_json(&(url, self.current_mac_profile(), AUTH_PROVIDER_VERSION))?;
                Ok(KeyringStorage::new(format!(
                    "{SERVICE}.remote-anisette-{hash}"
                )))
            }
        }
    }

    fn connect(
        &self,
        storage: Box<dyn SideloadingStorage>,
    ) -> Result<(RemoteV3AnisetteProvider, Option<LocalAnisette>)> {
        if let Some(url) = &self.remote {
            return Ok((
                RemoteV3AnisetteProvider::new_remote(url, storage, self.current_mac_profile())
                    .map_err(diagnostic)?,
                None,
            ));
        }
        let backend = LocalAnisette::start()
            .map_err(|_| LoginDiagnostic("Local authentication helper could not start.".into()))?;
        let provider =
            RemoteV3AnisetteProvider::new(&backend.url, storage, "0".into()).map_err(diagnostic)?;
        Ok((provider, Some(backend)))
    }
}

#[derive(Deserialize)]
struct Login {
    email: String,
    password: String,
}
impl Drop for Login {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}
#[derive(Deserialize)]
struct Verification {
    code: Option<String>,
    method: Option<String>,
    number: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    email: String,
    teams: Vec<portal::Team>,
    adsid: String,
    token: String,
    duration: u64,
    expiry: u64,
    #[serde(default, alias = "local_provider_version")]
    provider_version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote_provider: Option<String>,
}
impl Drop for Saved {
    fn drop(&mut self) {
        self.token.zeroize();
        self.adsid.zeroize();
    }
}
impl Saved {
    fn expired(&self) -> bool {
        // Treat recognized absolute Unix timestamps as expiry. The unofficial
        // response is otherwise checked by the developer service itself.
        let seconds = if self.expiry >= 1_000_000_000_000 {
            self.expiry / 1000
        } else {
            self.expiry
        };
        seconds >= 1_000_000_000
            && std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .is_ok_and(|now| seconds <= now.as_secs())
    }
    fn display(&self) -> Value {
        json!({"event":"ready","email":self.email,"teams":self.teams,"provider":self.remote_provider.as_deref().unwrap_or("local"),"expired":self.expired() || self.provider_version != AUTH_PROVIDER_VERSION})
    }
    fn supports(&self, team: &str) -> Result<()> {
        ensure!(
            self.teams.iter().any(|t| t.id == team),
            "Choose a team belonging to the signed-in account"
        );
        Ok(())
    }
    fn authentication_source(&self) -> Result<AuthenticationSource> {
        AuthenticationSource::parse(self.remote_provider.as_deref().unwrap_or("local"))
    }
    async fn connect(&self, provider: RemoteV3AnisetteProvider) -> Result<DeveloperSession> {
        let client = builder(&self.email, provider).build().await.map_err(|_| {
            anyhow!("Cannot reach Apple's developer service. Check the connection.")
        })?;
        Ok(DeveloperSession::new(
            AppToken {
                token: self.token.clone(),
                duration: self.duration,
                expiry: self.expiry,
            },
            self.adsid.clone(),
            client.grandslam_client,
            client.anisette_generator,
        ))
    }
}
fn load() -> Result<Option<Saved>> {
    let raw = storage().retrieve(SESSION).map_err(|_| Attention::Unlock)?;
    raw.map(|s| {
        serde_json::from_str(&Zeroizing::new(s))
            .map_err(|_| anyhow!("Unreadable account session. Sign out and sign in again."))
    })
    .transpose()
}
fn check_provider(store: &dyn SideloadingStorage, mac_profile: bool) -> Result<()> {
    let state = store
        .retrieve_data(ANISETTE_STATE_KEY)
        .map_err(|_| Attention::Unlock)?
        .ok_or(Attention::Provider)?;
    let matches =
        isideload::anisette::remote_v3::saved_profile_matches(&Zeroizing::new(state), mac_profile)
            .map_err(|_| Attention::Provider)?;
    ensure!(matches, Attention::Provider);
    Ok(())
}

fn verify_setup(saved: &Saved) -> Result<()> {
    let source = saved.authentication_source()?;
    check_provider(
        &source.storage()?,
        source.remote.is_none() || source.current_mac_profile(),
    )
}

fn required() -> Result<Saved> {
    let saved = load()?.ok_or(Attention::SignIn)?;
    ensure!(
        saved.provider_version == AUTH_PROVIDER_VERSION && !saved.expired(),
        Attention::SignIn
    );
    verify_setup(&saved)?;
    Ok(saved)
}
pub fn status(quiet: bool) -> Result<Value> {
    use security_framework::os::macos::keychain::SecKeychain;
    let _guard = quiet
        .then(SecKeychain::disable_user_interaction)
        .transpose()?;
    let result = load().and_then(|saved| {
        let Some(saved) = saved else {
            return Ok(json!({"event":"signed_out"}));
        };
        let mut event = saved.display();
        if let Err(error) = verify_setup(&saved) {
            if !matches!(error.downcast_ref::<Attention>(), Some(Attention::Provider)) {
                return Err(error);
            }
            event["provider_changed"] = true.into();
            event["expired"] = true.into();
        }
        Ok(event)
    });
    match result {
        Err(error)
            if quiet && matches!(error.downcast_ref::<Attention>(), Some(Attention::Unlock)) =>
        {
            Ok(json!({"event":"locked"}))
        }
        other => other,
    }
}
fn ensure_signed_out() -> Result<()> {
    // Query only the presence of our developer-session item, never its secret.
    use security_framework::item::{ItemClass, ItemSearchOptions};
    let result = ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(SESSION)
        .load_attributes(true)
        .load_data(false)
        .search();
    match result {
        Err(error) if error.code() == -25300 => Ok(()), // errSecItemNotFound
        Err(_) => Err(anyhow!(KEYCHAIN_ERROR)),
        Ok(_) => Err(LoginDiagnostic(
            "Sign out in IPAly before preparing or resetting local authentication.".into(),
        )
        .into()),
    }
}

// Keep the session (and thus the selected store) until all provider
// deletions succeed. Repeating a deletion for an absent entry is safe.
fn cleanup(
    selected: Result<Option<Saved>>,
    mut delete: impl FnMut(KeyringStorage, &str) -> Result<()>,
) -> Result<()> {
    let Some(saved) = selected.context(
        "Could not read the account. Unlock Keychain and retry sign-out. No entries removed.",
    )?
    else {
        return Ok(());
    };
    let source = saved.authentication_source()?;
    delete(storage(), ANISETTE_STATE_KEY)?;
    if source.remote.is_none() {
        for version in [1, 2] {
            delete(
                KeyringStorage::new(format!("{SERVICE}.local-anisette-v{version}")),
                ANISETTE_STATE_KEY,
            )?;
        }
    }
    delete(source.storage()?, ANISETTE_STATE_KEY)?;
    delete(storage(), SESSION)
}

pub fn logout() -> Result<()> {
    let _guard = crate::refresh::lock()?;
    cleanup(load(), |store, key| {
        store.delete(key).map(|_| ()).map_err(|_| {
            anyhow!("Sign-out incomplete. Unlock Keychain and retry Sign out to finish cleanup.")
        })
    })
}

fn builder(
    email: &str,
    provider: RemoteV3AnisetteProvider,
) -> isideload::auth::builder::AppleAccountBuilder {
    AppleAccount::builder(email)
        .err_429_retries(None)
        .anisette_provider(provider)
}
fn parse<T: DeserializeOwned>(reader: impl BufRead) -> Result<T> {
    let mut bytes = Zeroizing::new(Vec::new());
    reader
        .take(16385)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| anyhow!("Sign-in cancelled"))?;
    ensure!(
        bytes.len() <= 16384 && bytes.last() == Some(&b'\n'),
        "Sign-in cancelled or input too large"
    );
    serde_json::from_slice(&bytes).map_err(|_| anyhow!("Invalid sign-in input"))
}
fn code(p: TwoFactorCallbackParams) -> Answer {
    // Only the masked number suffix and session-local selector reach the UI.
    let numbers = p.numbers.iter().map(|n| json!({
        "id":n.id.to_string(), "suffix":n.last_two_digits.chars().filter(char::is_ascii_digit).take(2).collect::<String>()
    })).collect::<Vec<_>>();
    let event = json!({"event":"code","sms":p.sms,"unknown":p.unknown,"numbers":numbers,"retry":p.last_error.is_some()});
    if writeln!(io::stdout(), "{event}")
        .and_then(|_| io::stdout().flush())
        .is_err()
    {
        return Answer::Abort;
    }
    let Ok(v) = parse::<Verification>(io::stdin().lock()) else {
        return Answer::Abort;
    };
    answer(v, &p)
}
fn answer(v: Verification, p: &TwoFactorCallbackParams) -> Answer {
    match (v.method.as_deref(), v.code, v.number) {
        (None, Some(code), None)
            if !p.unknown && code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Answer::SubmitCode(code)
        }
        (Some("devices"), None, None) => Answer::SendToDevices,
        (Some("sms"), None, Some(number)) => number
            .parse::<u32>()
            .ok()
            .filter(|id| p.numbers.iter().any(|n| n.id == *id))
            .map_or(Answer::Abort, Answer::SendSms),
        (Some("resend"), None, None) if !p.unknown => Answer::ResendCode,
        _ => Answer::Abort,
    }
}
async fn login_inner(source: AuthenticationSource) -> Result<Value> {
    ensure!(
        !io::stdin().is_terminal(),
        "Use the app's secure sign-in window"
    );
    let credentials: Login = parse(io::stdin().lock())?;
    let email = credentials.email.trim().to_ascii_lowercase();
    ensure!(
        email.is_ascii()
            && email.len() <= 320
            && email
                .split_once('@')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
            && !email.chars().any(|c| c.is_control() || c.is_whitespace())
            && !credentials.password.is_empty(),
        "Enter your Apple Account email and password"
    );
    let attempts = std::sync::atomic::AtomicU8::new(0);
    let callback = |p: TwoFactorCallbackParams| {
        let count = attempts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        async move {
            if count >= 4 {
                return Ok(Answer::Abort);
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || {
                let _ = tx.send(code(p));
            });
            Ok(tokio::time::timeout(Duration::from_secs(120), rx)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or(Answer::Abort))
        }
    };
    let (provider, _backend) = source.connect(Box::new(source.storage()?))?;
    let mut account = builder(&email, provider)
        .login(&credentials.password, callback)
        .await
        .map_err(diagnostic)?;
    drop(credentials);
    let token = account.get_app_token("xcode.auth").await.map_err(|_| {
        anyhow!("Apple did not authorize developer access. Check your account agreements.")
    })?;
    let adsid = account
        .spd
        .as_ref()
        .and_then(|s| s.get("adsid"))
        .and_then(plist::Value::as_string)
        .context(LOGIN_ERROR)?
        .to_owned();
    let mut session = DeveloperSession::new(
        token.clone(),
        adsid.clone(),
        account.grandslam_client,
        account.anisette_generator,
    );
    let teams = portal::teams(&mut session).await?;
    ensure!(
        !teams.is_empty(),
        "No developer teams found. Review Apple Developer account enrollment and agreements."
    );
    let saved = Saved {
        email,
        teams,
        adsid,
        token: token.token,
        duration: token.duration,
        expiry: token.expiry,
        provider_version: AUTH_PROVIDER_VERSION,
        remote_provider: source.remote,
    };
    let encoded = Zeroizing::new(serde_json::to_string(&saved)?);
    storage()
        .store(SESSION, &encoded)
        .map_err(|_| anyhow!(KEYCHAIN_ERROR))?;
    Ok(saved.display())
}

fn run<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let output =
        runtime.block_on(async { tokio::time::timeout(Duration::from_secs(600), future).await });
    runtime.shutdown_timeout(Duration::from_secs(2));
    output.context("Apple request timed out. Check account state before retrying.")?
}
/// Exercise local ADI provisioning and the first Apple SRP challenge with
/// a reserved synthetic address. Use ephemeral state by default; only the
/// explicit local option checks or prepares the application's own ADI state.
pub fn diagnose(local: bool, reset: bool, provider_url: &str) -> Result<Value> {
    let source = AuthenticationSource::parse(provider_url)?;
    ensure!(
        !reset || local,
        "Local authentication reset requires the local option"
    );
    let _guard = if local {
        Some(crate::refresh::lock()?)
    } else {
        None
    };
    let storage: Box<dyn SideloadingStorage> = if local {
        ensure_signed_out()?;
        let state = source.storage()?;
        if reset {
            state
                .delete(ANISETTE_STATE_KEY)
                .map_err(|_| anyhow!(KEYCHAIN_ERROR))?;
        }
        Box::new(state)
    } else {
        Box::new(InMemoryStorage::new())
    };
    run(async {
        let (provider, _backend) = source.connect(storage)?;
        let mut account = builder("diagnostic@example.invalid", provider)
            .build()
            .await
            .map_err(diagnostic)?;
        let code = account
            .diagnose_login_challenge()
            .await
            .map_err(diagnostic)?;
        Ok(diagnostic_result(&source, code))
    })
}

// A synthetic rejection also occurs on some real sign-in attempts. It
// establishes connectivity only, even when provisioning completed.
fn diagnostic_result(source: &AuthenticationSource, code: i64) -> Value {
    json!({
        "event": "diagnostic",
        "status": "Apple responded to a synthetic request. Account sign-in remains unverified.",
        "provider": source.label(),
        "apple_status": code,
        "sign_in_verified": false
    })
}
pub fn login(provider_url: &str) -> Result<Value> {
    let _guard = crate::refresh::lock()?;
    run(login_inner(AuthenticationSource::parse(provider_url)?))
}

pub(crate) fn ids(inv: &crate::Inventory, separate: bool) -> Result<Vec<String>> {
    let plan = crate::plan(
        inv,
        if separate {
            Mode::SeparateProfiles
        } else {
            Mode::MainOnly
        },
    );
    ensure!(
        plan.new_registrations_max.is_some(),
        "Missing or conflicting bundle ID"
    );
    Ok(plan.ids_requested)
}
pub enum ResourceAction<'a> {
    AppIds,
    Certificates,
    Revoke { serial: &'a str, confirm: &'a str },
}

pub fn resources(team: &str, action: ResourceAction<'_>) -> Result<Value> {
    let _guard = crate::refresh::lock()?;
    let saved = required()?;
    saved.supports(team)?;
    let source = saved.authentication_source()?;
    let (provider, _backend) = source.connect(Box::new(source.storage()?))?;
    let owner = workflow::hash_json(&(&saved.adsid, &saved.remote_provider))?;
    run(async {
        let mut session = saved.connect(provider).await?;
        portal::account_resources(&mut session, team, &owner, action).await
    })
}

// Only the app's original primary group is eligible. Individual extension
// requests cannot expand the set of groups to register on a user's account.
fn group_targets(
    root: &Path,
    inv: &crate::Inventory,
    source: &str,
    ids: &[String],
) -> Result<Vec<String>> {
    let group = format!("group.{source}");
    let requested = |bundle: &crate::Bundle| -> Result<bool> {
        Ok(crate::sign::requested_containers(&root.join(&bundle.path))?.contains(&group))
    };
    if !requested(&inv.app)? {
        return Ok(Vec::new());
    }
    let mut targets = vec![ids[0].clone()];
    for ext in &inv.extensions {
        if requested(ext)? && ids.len() > 1 {
            targets.push(ext.info.bundle_id.clone().context("Missing extension ID")?);
        }
    }
    Ok(targets)
}

pub struct RegistrationPolicy {
    pub inspected: Vec<String>,
    pub customization: crate::customize::Customization,
    pub provision_groups: bool,
    pub separate: bool,
    pub adapt: bool,
    pub for_install: bool,
    pub match_installed: bool,
}
pub enum Request<'a> {
    Preview,
    Resolve,
    Approve(&'a str),
}

pub fn request(
    ipa: &Path,
    team: &str,
    phone: Option<&str>,
    policy: RegistrationPolicy,
    removed: &[String],
    libraries: &[PathBuf],
    request: Request<'_>,
) -> Result<Value> {
    let separate = policy.separate;
    let _guard = crate::refresh::lock()?;
    let mac = phone.is_none();
    let id = phone
        .map(str::to_owned)
        .map_or_else(crate::mac_target::provisioning_udid, Ok)?;
    let device = id.as_str();
    let reachable = || -> Result<bool> {
        if mac {
            Ok(crate::mac_target::provisioning_udid()? == device)
        } else {
            usb::reachable(device, false)
        }
    };
    let tmp = tempfile::tempdir()?;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
    let copy = tmp.path().join("input.ipa");
    let hash = workflow::snapshot(ipa, &copy, 4 << 30)?;
    let mut inv = crate::package::unpack(&copy, tmp.path(), false)?;
    crate::package::omit(tmp.path(), &mut inv, false, removed)?;
    ensure!(
        policy.adapt || separate || inv.extensions.is_empty(),
        "The exact main profile cannot cover retained extensions. Remove them, choose separate profiles or supply a compatible wildcard profile."
    );
    let (libraries, library_hashes) = workflow::snapshot_libraries(tmp.path(), libraries)?;
    let inspected = workflow::inspected(&hash, &library_hashes)?;
    ensure!(
        policy.inspected.is_empty() || inspected == policy.inspected,
        "The IPA or selected libraries changed. Reopen the IPA and select libraries again."
    );
    let library_actions = crate::package::validate(tmp.path(), &inv, false, &libraries)?;
    let source_ids = ids(&inv, separate)?;
    ensure!(
        !policy.provision_groups || policy.adapt,
        "Enable permission adaptation before requesting App Groups"
    );
    ensure!(
        policy.customization.suffix.is_none() || (policy.adapt && !policy.match_installed),
        "Custom suffixes require adaptation and cannot target a team-suffixed update"
    );
    ensure!(
        !policy.customization.debug || policy.adapt,
        "Enable permission adaptation before requesting debugger access"
    );
    let personal = crate::sign::needs_personal_copy(tmp.path(), &inv, team, policy.adapt)?
        || (!separate && !inv.extensions.is_empty())
        || policy.match_installed
        || policy.customization.suffix.is_some()
        || policy.customization.debug
        || policy.provision_groups;
    crate::customize::apply(tmp.path(), &mut inv, &policy.customization)?;
    if policy.match_installed {
        ensure!(
            policy.adapt && policy.for_install && !mac,
            "Choose an installed phone app"
        );
        crate::package::personal_copy(tmp.path(), &mut inv, team)?;
    } else if personal {
        portal::validate_bundle_ids(&ids(&inv, true)?)?;
    }
    let ids = ids(&inv, separate)?;
    let targets = if policy.provision_groups {
        group_targets(tmp.path(), &inv, &source_ids[0], &ids)?
    } else {
        Vec::new()
    };
    if policy.provision_groups {
        ensure!(
            !targets.is_empty(),
            "This host does not request its primary App Group. Turn off App Group setup to continue without creating a group."
        );
    }
    let (installed_build, storage) = if policy.for_install {
        ensure!(!mac, "Choose an iPhone for updates");
        usb::review_target(device, team, &ids[0])?
    } else {
        (None, None)
    };
    ensure!(
        !policy.match_installed || installed_build.is_some(),
        "No matching team-suffixed app is installed. Turn off Match installed team suffix in Settings."
    );
    let alternate = crate::package::team_bundle_id(&source_ids[0], team);
    let other_copy = policy.for_install
        && !policy.match_installed
        && policy.customization.suffix.is_none()
        && installed_build.is_none()
        && alternate != ids[0]
        && usb::installed_build(device, &alternate)?.is_some();
    let input_digest = workflow::input_digest(
        &hash,
        &library_hashes,
        separate,
        removed,
        personal.then_some(team),
    )?;
    let input_digest = policy.customization.bind(input_digest)?;
    let saved = required()?;
    saved.supports(team)?;
    ensure!(reachable()?, "The reviewed destination is unavailable");
    let source = saved.authentication_source()?;
    let (provider, _backend) = source.connect(Box::new(source.storage()?))?;
    run(async {
        let mut session = saved.connect(provider).await?;
        let preview = portal::preview(&mut session, team, device, &ids, &targets).await?;
        let digest = workflow::hash_json(&(
            &preview,
            policy.for_install,
            policy.match_installed,
            other_copy,
            &storage,
            &installed_build,
            &saved.adsid,
            &saved.remote_provider,
            team,
            device,
            mac,
            &input_digest,
        ))?;
        let mut plan = serde_json::to_value(&preview)?;
        plan["selected_build"] = json!(inv.app.info.build);
        plan["inspected"] = json!(inspected);
        plan["retained"] = json!(inv.extensions.iter().map(|b| &b.path).collect::<Vec<_>>());
        plan["customization"] = json!(policy.customization);
        plan["library_actions"] = json!(library_actions);
        plan["other_copy"] = other_copy.into();
        plan["storage_warning"] = storage
            .as_ref()
            .is_some_and(|s| s.has_shared_storage())
            .into();
        plan["installed_build"] = json!(installed_build);
        plan["source_ids"] = json!(source_ids);
        plan["personal"] = personal.into();
        plan["digest"] = digest.clone().into();
        match request {
            Request::Preview => return Ok(plan),
            Request::Resolve
                if !policy.customization.is_default()
                    || other_copy
                    || installed_build.is_some()
                    || !preview.can_reuse() =>
            {
                return Ok(plan);
            }
            Request::Resolve => {}
            Request::Approve(approval) => ensure!(
                approval == digest,
                "Account state or inputs changed. Review again."
            ),
        }
        ensure!(reachable()?, "The reviewed destination is unavailable");
        if policy.for_install {
            ensure!(
                usb::installed_build(device, &ids[0])? == installed_build,
                "Installed app changed. Review again."
            );
        }
        let root = profile_root()?;
        let folder = tempfile::tempdir_in(&root)?;
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o700))?;
        let (identity, profiles) = portal::prepare(
            &mut session,
            team,
            device,
            if mac { "Apple silicon Mac" } else { "iPhone" },
            &preview,
            folder.path(),
        )
        .await?;
        let kept = folder.keep();
        // Cleanup is best effort. A failure must not discard a newly approved result.
        prune_profiles(&root, &kept, std::time::SystemTime::now());
        let credentials = json!({"identity":identity,"profiles":profiles,"input_digest":input_digest,"personal":personal,"bundle_id":ids[0]});
        if matches!(request, Request::Resolve) {
            plan["credentials"] = credentials;
            Ok(plan)
        } else {
            Ok(credentials)
        }
    })
}
fn profile_root() -> Result<PathBuf> {
    let root = PathBuf::from(std::env::var_os("HOME").context("Missing home directory")?)
        .join("Library/Application Support/IPA Inspect/Profiles");
    fs::create_dir_all(&root)?;
    ensure!(root.symlink_metadata()?.is_dir(), "Invalid profile storage");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    Ok(root)
}
// Keep the newest successful preparation and everything from the last week.
// Only unlink generated, regular profile files in private tempfile folders.
// Never follow symlinks, recurse or touch unrelated files or saved recipes.
fn prune_profiles(root: &Path, kept: &Path, now: std::time::SystemTime) {
    const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(dirs) = fs::read_dir(root) else {
        return;
    };
    for item in dirs.flatten() {
        let path = item.path();
        let name = item.file_name();
        let named = name
            .to_str()
            .and_then(|n| n.strip_prefix(".tmp"))
            .is_some_and(|id| id.len() == 6 && id.bytes().all(|c| c.is_ascii_alphanumeric()));
        if !named
            || path == kept
            || !path.symlink_metadata().is_ok_and(|m| {
                m.is_dir()
                    && m.modified()
                        .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > WEEK))
            })
        {
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        let files = entries
            .map(|entry| {
                let file = entry.ok()?;
                let name = file.file_name();
                let index = name
                    .to_str()?
                    .strip_suffix(".mobileprovision")?
                    .parse::<u16>()
                    .ok()?;
                (index <= 256 && file.file_type().ok()?.is_file()).then(|| file.path())
            })
            .collect::<Option<Vec<_>>>();
        if let Some(files) = files {
            for file in files {
                let _ = fs::remove_file(file);
            }
            let _ = fs::remove_dir(&path);
        }
    }
}

pub(crate) fn renew(
    team: &str,
    device: &str,
    ids: &[String],
    identity: &str,
    dir: &Path,
) -> Result<Vec<PathBuf>> {
    let saved = required()?;
    saved.supports(team)?;
    let source = saved.authentication_source()?;
    let (provider, _backend) = source.connect(Box::new(source.storage()?))?;
    run(async {
        let mut session = saved.connect(provider).await?;
        portal::renew(&mut session, team, device, ids, identity, dir).await
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_cache_cleanup_is_scoped_and_never_touches_recipes() -> Result<()> {
        let home = tempfile::tempdir()?;
        let support = home.path().join("Library/Application Support/IPA Inspect");
        let profiles = support.join("Profiles");
        let stale = profiles.join(".tmpABC123");
        let kept = profiles.join(".tmpABC456");
        let other = profiles.join(".tmpABC789");
        let recipes = support.join("Recipes/.tmpABC123");
        for dir in [&stale, &kept, &other, &recipes] {
            fs::create_dir_all(dir)?;
            fs::write(dir.join("0.mobileprovision"), b"fixture")?;
        }
        std::os::unix::fs::symlink(&recipes, profiles.join(".tmpLINK01"))?;
        std::os::unix::fs::symlink(
            recipes.join("0.mobileprovision"),
            other.join("1.mobileprovision"),
        )?;
        let now = std::time::SystemTime::now();
        prune_profiles(&profiles, &kept, now);
        assert!(stale.exists());
        prune_profiles(&profiles, &kept, now + Duration::from_secs(8 * 86400));
        assert!(!stale.exists());
        assert!(profiles.join(".tmpLINK01").is_symlink());
        for dir in [kept, other, recipes] {
            assert!(dir.join("0.mobileprovision").is_file());
        }
        Ok(())
    }

    #[test]
    fn remote_provider_requires_https_and_isolates_state() {
        for invalid in [
            "http://example.invalid",
            "https://user:password@example.invalid",
            "https://example.invalid/?token=test",
            "https://example.invalid/#fragment",
        ] {
            assert!(AuthenticationSource::parse(invalid).is_err());
        }
        let local = AuthenticationSource::parse("local").unwrap();
        let first = AuthenticationSource::parse("https://example.invalid/").unwrap();
        let canonical = AuthenticationSource::parse("https://example.invalid").unwrap();
        let second = AuthenticationSource::parse("https://other.example.invalid").unwrap();
        assert_eq!(first, canonical);
        assert_ne!(
            local.storage().unwrap().service_name,
            first.storage().unwrap().service_name
        );
        assert_ne!(
            first.storage().unwrap().service_name,
            second.storage().unwrap().service_name
        );
        assert_eq!(
            first.storage().unwrap().service_name,
            canonical.storage().unwrap().service_name
        );
        assert!(
            AuthenticationSource::parse("https://ani.stikstore.app")
                .unwrap()
                .current_mac_profile()
        );
    }
    #[test]
    fn auth_clients_initialize_tls_without_device_transport() {
        let endpoint = format!("http://127.0.0.1:12345/{}", "a".repeat(64));
        let provider =
            RemoteV3AnisetteProvider::new(&endpoint, Box::new(InMemoryStorage::new()), "0".into());
        assert!(provider.is_ok());
        assert!(isideload::auth::grandslam::GrandSlam::build_reqwest_client(false, None).is_ok());
    }
    #[test]
    fn synthetic_rejection_cannot_confirm_sign_in() {
        let source = AuthenticationSource::parse("local").unwrap();
        let result = diagnostic_result(&source, -20970);
        assert_eq!(result["apple_status"], -20970);
        assert_eq!(result["sign_in_verified"], false);
        assert_eq!(result["event"], "diagnostic");
        assert!(!result["status"].as_str().unwrap().contains("ready"));
        let error = rootcause::report!(isideload::SideloadError::AuthWithMessage(
            -20970,
            "private response".into()
        ))
        .context("GrandSlam error during initial login request");
        let message = isideload::safe_auth_failure(&error.into());
        assert!(message.contains("-20970") && message.contains("before password verification"));
        assert!(!message.contains("private response"));
    }
    #[test]
    fn diagnostic_does_not_expose_server_message() {
        let report = rootcause::report!(isideload::SideloadError::AuthWithMessage(
            -123,
            "synthetic private response".into()
        ));
        let message = isideload::safe_auth_failure(&report.into());
        assert!(message.contains("Apple status -123"));
        assert!(!message.contains("synthetic private response"));
    }
    #[test]
    fn secrets_are_not_status_fields() {
        let s = Saved {
            email: "a@b.c".into(),
            teams: vec![],
            token: "private".into(),
            adsid: "hidden".into(),
            duration: 1,
            expiry: 2,
            provider_version: AUTH_PROVIDER_VERSION,
            remote_provider: None,
        };
        assert_eq!(
            s.display(),
            json!({"event":"ready","email":"a@b.c","teams":[],"provider":"local","expired":false})
        );
        assert!(s.supports("other").is_err());
    }
    #[test]
    fn provider_profile_change_is_redacted_and_does_not_reset_state() -> Result<()> {
        let store = InMemoryStorage::new();
        let mut state = plist::Dictionary::new();
        state.insert("profile_id".into(), "previous-software-profile".into());
        state.insert(
            "keychain_identifier".into(),
            plist::Value::Data(vec![0; 16]),
        );
        state.insert("adi_pb".into(), plist::Value::Data(vec![1]));
        let mut bytes = vec![];
        plist::to_writer_xml(&mut bytes, &state)?;
        store.store_data(ANISETTE_STATE_KEY, &bytes).unwrap();
        check_provider(&store, false)?;
        let error = check_provider(&store, true).unwrap_err();
        assert_eq!(
            error.downcast_ref::<Attention>(),
            Some(&Attention::Provider)
        );
        assert_eq!(
            store.retrieve_data(ANISETTE_STATE_KEY).unwrap(),
            Some(bytes)
        );
        Ok(())
    }

    #[test]
    fn cleanup_preserves_session_until_last_and_retries_only_selected_provider() -> Result<()> {
        assert!(
            cleanup(Err(Attention::Unlock.into()), |_, _| panic!(
                "deleted after a read failure"
            ))
            .is_err()
        );
        cleanup(Ok(None), |_, _| panic!("deleted without a session"))?;
        for remote in [None, Some("https://fixture.example.invalid")] {
            let saved = || {
                serde_json::from_value::<Saved>(json!({
                    "email":"fixture@example.invalid","teams":[],"adsid":"fixture",
                    "token":"fixture","duration":1,"expiry":2,"remote_provider":remote
                }))
                .unwrap()
            };
            let mut keys = std::collections::BTreeSet::new();
            cleanup(Ok(Some(saved())), |store, key| {
                keys.insert((store.service_name, key.to_string()));
                Ok(())
            })?;
            let session = (SERVICE.to_string(), SESSION.to_string());
            assert_eq!(keys.len(), if remote.is_some() { 3 } else { 5 });
            if remote.is_some() {
                assert!(!keys.iter().any(|(s, _)| s.contains(".local-anisette")));
            }
            for failed in &keys {
                let mut present = keys.clone();
                assert!(
                    cleanup(Ok(Some(saved())), |store, key| {
                        let entry = (store.service_name, key.to_string());
                        ensure!(entry != *failed, "simulated failure");
                        present.remove(&entry);
                        Ok(())
                    })
                    .is_err()
                );
                assert!(present.contains(&session));
                cleanup(Ok(Some(saved())), |store, key| {
                    present.remove(&(store.service_name, key.to_string()));
                    Ok(())
                })?;
                assert!(present.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn earlier_provider_session_requires_reauthentication() {
        let saved: Saved = serde_json::from_value(json!({
            "email": "fixture@example.invalid", "teams": [], "adsid": "fixture",
            "token": "fixture", "duration": 1, "expiry": 2, "local_anisette": true
        }))
        .unwrap();
        assert_eq!(saved.provider_version, 0);
        assert_eq!(saved.display()["expired"], true);
    }
    #[test]
    fn recognized_expired_session_is_visible_to_the_desktop() {
        let mut saved = Saved {
            email: "fixture@example.invalid".into(),
            teams: vec![],
            adsid: "fixture".into(),
            token: "synthetic".into(),
            duration: 1,
            expiry: 1_500_000_000_000,
            provider_version: AUTH_PROVIDER_VERSION,
            remote_provider: None,
        };
        assert!(saved.expired());
        assert_eq!(saved.display()["expired"], true);
        saved.expiry = 1_500_000_000;
        assert!(saved.expired());
        saved.expiry = 4_000_000_000_000;
        assert!(!saved.expired());
    }
    #[test]
    fn verification_methods_are_bound_to_the_current_challenge() {
        use isideload::auth::apple_account::TrustedNumber;
        let mut p = TwoFactorCallbackParams {
            last_error: None,
            unknown: false,
            sms: false,
            selected_number_id: None,
            numbers: vec![TrustedNumber {
                number_with_dial_code: "masked".into(),
                last_two_digits: "12".into(),
                push_mode: "sms".into(),
                id: 1,
            }],
        };
        let verify =
            |raw: &str, p: &TwoFactorCallbackParams| answer(serde_json::from_str(raw).unwrap(), p);
        assert!(matches!(
            verify(r#"{"code":"123456"}"#, &p),
            Answer::SubmitCode(_)
        ));
        assert!(matches!(
            verify(r#"{"method":"sms","number":"1"}"#, &p),
            Answer::SendSms(1)
        ));
        assert!(matches!(
            verify(r#"{"method":"sms","number":"2"}"#, &p),
            Answer::Abort
        ));
        p.unknown = true;
        assert!(matches!(verify(r#"{"code":"123456"}"#, &p), Answer::Abort));
        assert!(matches!(
            verify(r#"{"method":"devices"}"#, &p),
            Answer::SendToDevices
        ));
    }
    #[test]
    fn bounded_input_and_safe_errors() {
        for input in ["secret".to_string(), "secret\n".into(), "s".repeat(16400)] {
            let e = parse::<Login>(input.as_bytes()).err().unwrap();
            assert!(!e.to_string().contains("secret"));
        }
    }
}
