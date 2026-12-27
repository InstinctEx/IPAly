mod state;
mod websocket;

use std::sync::Arc;
use web_time::SystemTime;

use base64::prelude::*;
use plist_macro::plist;
use reqwest::{
    ClientBuilder,
    header::{CONTENT_TYPE, HeaderMap, HeaderValue},
};
use reqwest_middleware::ClientBuilder as MwClientBuilder;
use rootcause::option_ext::OptionExt;
use rootcause::prelude::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tracing::{debug, info, warn};

use crate::anisette::remote_v3::websocket::AppWebSocket;
use crate::anisette::{AnisetteClientInfo, AnisetteData, AnisetteProvider};
use crate::anisette::{
    AnisetteDataResponse,
    remote_v3::{state::AnisetteState, websocket::WsMessage},
};
use crate::auth::grandslam::GrandSlam;
use crate::util::plist::PlistDataExtract;
use crate::util::storage::SideloadingStorage;

pub const ANISETTE_STATE_KEY: &str = "ani_state"; // TODO: Incorporate hash of client info

// Keep the virtual model stable. Resolve only software versions, never a
// hardware identifier. State remains bound to the exact client profile.
fn mac_client_info() -> Result<AnisetteClientInfo, Report> {
    fn version(tool: &str, args: &[&str]) -> Result<String, Report> {
        let result = std::process::Command::new(tool).args(args).output()?;
        let text = std::str::from_utf8(&result.stdout)?.trim();
        if !result.status.success()
            || text.is_empty()
            || text.len() > 64
            || !text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.')
        {
            bail!("Cannot determine macOS software version");
        }
        Ok(text.to_owned())
    }
    let os = version("/usr/bin/sw_vers", &["-productVersion"])?;
    let build = version("/usr/bin/sw_vers", &["-buildVersion"])?;
    let kernel = version("/usr/bin/uname", &["-r"])?;
    let network = version(
        "/usr/bin/plutil",
        &[
            "-extract",
            "CFBundleVersion",
            "raw",
            "/System/Library/Frameworks/CFNetwork.framework/Resources/Info.plist",
        ],
    )?;
    Ok(AnisetteClientInfo {
        client_info: format!(
            "<MacBookPro17,1> <Mac OS X;{os};{build}> <com.apple.AuthKit/1 (com.apple.akd/1.0)>"
        ),
        user_agent: format!("akd/1.0 CFNetwork/{network} Darwin/{kernel}"),
    })
}

fn profile_id(profile: &AnisetteClientInfo) -> String {
    let mut digest = Sha256::new();
    digest.update(profile.client_info.as_bytes());
    digest.update([0]);
    digest.update(profile.user_agent.as_bytes());
    hex::encode(digest.finalize())
}

/// Offline check for the providers that bind provisioning to this Mac's
/// software versions. Advertised profiles are still checked on connection.
pub fn saved_profile_matches(bytes: &[u8], mac_profile: bool) -> Result<bool, Report> {
    let Ok(state) = plist::from_bytes::<AnisetteState>(bytes) else {
        return Ok(false);
    };
    Ok(state.is_provisioned()
        && (!mac_profile || state.profile_id.as_deref() == Some(&profile_id(&mac_client_info()?))))
}

#[derive(Deserialize)]
struct SyncResponse {
    result: String,
    mid: String,
    srm: String,
    adi_pb: String,
}

fn validated_store(encoded: &str) -> Result<Vec<u8>, Report> {
    let store = BASE64_STANDARD.decode(encoded)?;
    if store.is_empty() || store.len() > 1024 * 1024 {
        bail!("Invalid local authentication state");
    }
    Ok(store)
}

pub struct RemoteV3AnisetteProvider {
    pub state: Option<AnisetteState>,
    url: String,
    storage: Box<dyn SideloadingStorage>,
    serial_number: String,
    client: reqwest_middleware::ClientWithMiddleware,
    websocket_proxy: Option<String>,
    client_info_override: Option<AnisetteClientInfo>,
    advertised_client_info: tokio::sync::OnceCell<AnisetteClientInfo>,
}

impl RemoteV3AnisetteProvider {
    /// Create a new RemoteV3AnisetteProvider with the given URL and config path
    ///
    /// # Arguments
    /// - `url`: The URL of the remote anisette service
    /// - `storage`: The storage backend for anisette data
    /// - `serial_number`: The serial number of the device
    pub fn new(
        url: &str,
        storage: Box<dyn SideloadingStorage>,
        serial_number: String,
    ) -> Result<Self, Report> {
        let endpoint = reqwest::Url::parse(url)?;
        let capability = endpoint.path().trim_start_matches('/');
        if !(endpoint.scheme() == "http"
            && endpoint.host_str() == Some("127.0.0.1")
            && endpoint.port().is_some()
            && endpoint.username().is_empty()
            && endpoint.password().is_none()
            && endpoint.query().is_none()
            && endpoint.fragment().is_none()
            && capability.len() == 64
            && capability.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            bail!("Local authentication endpoint is invalid");
        }
        Ok(Self {
            state: None,
            url: url.to_string(),
            storage,
            serial_number,
            client: Self::build_reqwest_client(None)?,
            websocket_proxy: None,
            advertised_client_info: tokio::sync::OnceCell::new(),
            client_info_override: Some(mac_client_info()?),
        })
    }

    /// Build a separately selected HTTPS V3 provider. Credentials are never
    /// passed through this client; it handles only virtual ADI provisioning.
    pub fn new_remote(
        url: &str,
        storage: Box<dyn SideloadingStorage>,
        use_current_mac_profile: bool,
    ) -> Result<Self, Report> {
        let url = Self::normalize_remote_url(url)?;
        let client_info_override = use_current_mac_profile.then(mac_client_info).transpose()?;
        Ok(Self {
            state: None,
            url,
            storage,
            serial_number: "0".into(),
            client: Self::build_reqwest_client(None)?,
            websocket_proxy: None,
            client_info_override,
            advertised_client_info: tokio::sync::OnceCell::new(),
        })
    }

    pub fn normalize_remote_url(value: &str) -> Result<String, Report> {
        if value.len() > 512 || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
            bail!("Invalid remote authentication URL");
        }
        let endpoint = reqwest::Url::parse(value).context("Invalid remote authentication URL")?;
        if endpoint.scheme() != "https"
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            bail!(
                "Remote authentication requires an HTTPS URL without embedded credentials or query parameters"
            );
        }
        Ok(endpoint.as_str().trim_end_matches('/').to_owned())
    }

    async fn bounded_json<T: serde::de::DeserializeOwned>(
        mut response: reqwest::Response,
        limit: usize,
    ) -> Result<T, Report> {
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > limit.saturating_sub(bytes.len()) {
                bail!("Authentication provider response too large");
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    fn build_reqwest_client(
        _websocket_proxy: Option<String>,
    ) -> Result<reqwest_middleware::ClientWithMiddleware, Report> {
        #[cfg(not(feature = "wasm"))]
        crate::initialize_tls();
        let client = ClientBuilder::new()
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(15))
            .timeout(std::time::Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(MwClientBuilder::new(client).build())
    }

    pub fn set_storage(mut self, storage: Box<dyn SideloadingStorage>) -> RemoteV3AnisetteProvider {
        self.storage = storage;
        self
    }

    /// Set the serial number of the fake Mac. This doesn't affect much but it does show up in the user's apple id settings.
    pub fn set_serial_number(mut self, serial_number: String) -> RemoteV3AnisetteProvider {
        self.serial_number = serial_number;
        self
    }

    /// Provide a custom client info string to use for anisette requests.
    /// If you supply None, the client info from the anisette server will be used instead.
    /// The client info is hardcoded by default because the current anisette server's client info is outdated.
    pub fn set_client_info_override(
        mut self,
        client_info_override: Option<AnisetteClientInfo>,
    ) -> RemoteV3AnisetteProvider {
        self.client_info_override = client_info_override;
        self
    }
}

#[cfg_attr(feature = "wasm", async_trait::async_trait(?Send))]
#[cfg_attr(not(feature = "wasm"), async_trait::async_trait)]
impl AnisetteProvider for RemoteV3AnisetteProvider {
    async fn get_anisette_data(&self) -> Result<AnisetteDataResponse, Report> {
        self.fetch_headers(None).await
    }

    async fn resync(&mut self, sim: &str, gs: &GrandSlam) -> Result<AnisetteDataResponse, Report> {
        if !self.url.starts_with("http://127.0.0.1:") {
            return self.fetch_headers(Some(sim)).await;
        }
        let mut next = self.state.clone().ok_or_report()?;
        let response=self.client.post(format!("{}/v3/get_headers",self.url))
            .header(CONTENT_TYPE,"application/json")
            .body(serde_json::json!({"sim":sim, "identifier":BASE64_STANDARD.encode(next.keychain_identifier),
                  "adi_pb":BASE64_STANDARD.encode(next.adi_pb.as_ref().ok_or_report()?)}).to_string())
            .send().await?.error_for_status()?;
        let sync = Self::bounded_json::<SyncResponse>(response, 2 * 1024 * 1024).await?;
        if sync.result != "Synchronize"
            || [&sync.mid, &sync.srm]
                .iter()
                .any(|v| v.is_empty() || v.len() > 65536 || BASE64_STANDARD.decode(v).is_err())
        {
            bail!("Invalid local synchronization result");
        }
        next.adi_pb = Some(validated_store(&sync.adi_pb)?);
        let body = plist!(dict {"Header":{}, "Request":{"X-Apple-I-MD-M":sync.mid,"srm":sync.srm}});
        let mut headers = Self::provisioning_headers(&next).await?;
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/x-xml-plist"));
        let answer = gs
            .plist_request(&gs.get_url("midSyncMachine")?, &body, Some(headers), None)
            .await?;
        if answer
            .get("Status")
            .and_then(plist::Value::as_dictionary)
            .and_then(|s| s.get("ec"))
            .and_then(plist::Value::as_signed_integer)
            != Some(0)
        {
            bail!("Apple declined local synchronization");
        }
        let routing = answer
            .get("X-Apple-I-MD-RINFO")
            .map(|v| {
                v.as_unsigned_integer()
                    .or_else(|| v.as_string()?.parse().ok())
                    .context("Invalid synchronization route")
            })
            .transpose()?;
        let (data, updated) = self.request_headers(&next, None, routing).await?;
        if !matches!(data, AnisetteDataResponse::Data(_)) {
            bail!("Authentication refresh failed");
        }
        if routing.is_some() {
            next.adi_pb = Some(updated.ok_or_report()?);
        }
        let mut saved = Vec::new();
        plist::to_writer_xml(&mut saved, &next)?;
        self.storage.store_data(ANISETTE_STATE_KEY, &saved)?;
        self.state = Some(next);
        Ok(data)
    }

    async fn get_client_info(&self) -> Result<AnisetteClientInfo, Report> {
        if let Some(client_info_override) = self.client_info_override.as_ref() {
            return Ok(client_info_override.clone());
        }
        let info = self
            .advertised_client_info
            .get_or_try_init(|| async {
                let response = self
                    .client
                    .get(format!("{}/v3/client_info", self.url))
                    .send()
                    .await
                    .context("Failed to request /v3/client_info from anisette server")?
                    .error_for_status()
                    .context("anisette server returned an error for /v3/client_info")?;
                Self::bounded_json::<AnisetteClientInfo>(response, 16 * 1024)
                    .await
                    .context("Failed to parse /v3/client_info response")
            })
            .await?;
        Ok(info.clone())
    }

    async fn provision(&mut self, gs: &Arc<GrandSlam>, force_reset: bool) -> Result<(), Report> {
        self.get_client_info().await?;
        self.get_state(gs, force_reset).await?;
        Ok(())
    }

    fn reset_anisette_state(&self) -> Result<bool, Report> {
        self.storage.delete(ANISETTE_STATE_KEY)
    }
}

impl RemoteV3AnisetteProvider {
    async fn fetch_headers(&self, sim: Option<&str>) -> Result<AnisetteDataResponse, Report> {
        let Some(state) = self.state.as_ref() else {
            return Ok(AnisetteDataResponse::NeedsProvisioning);
        };

        Ok(self.request_headers(state, sim, None).await?.0)
    }

    async fn request_headers(
        &self,
        state: &AnisetteState,
        sim: Option<&str>,
        routing: Option<u64>,
    ) -> Result<(AnisetteDataResponse, Option<Vec<u8>>), Report> {
        let Some(adi_pb) = state.adi_pb.as_ref() else {
            return Ok((AnisetteDataResponse::NeedsProvisioning, None));
        };

        let client_info = self.get_client_info().await?;

        let mut body = serde_json::json!({
            "identifier": BASE64_STANDARD.encode(state.keychain_identifier),
            "adi_pb": BASE64_STANDARD.encode(adi_pb),
        });
        if let Some(route) = routing {
            body["routing"] = route.into();
        }
        if let Some(sim) = sim {
            body["sim"] = serde_json::Value::String(sim.to_string());
            body["device_id"] = serde_json::Value::String(state.get_device_id());
            body["md_lu"] = serde_json::Value::String(state.local_user_id());
        }

        let response = self
            .client
            .post(format!("{}/v3/get_headers", self.url))
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await?
            .error_for_status()?;
        let headers = Self::bounded_json::<AnisetteHeaders>(response, 2 * 1024 * 1024).await?;

        match headers {
            AnisetteHeaders::Headers {
                machine_id,
                one_time_password,
                routing_info,
                adi_pb: updated,
            } => {
                for value in [&machine_id, &one_time_password] {
                    if value.len() > 16 * 1024
                        || BASE64_STANDARD.decode(value).is_err()
                        || value.is_empty()
                    {
                        bail!("Invalid authentication provider data");
                    }
                }
                if routing_info.parse::<u64>().is_err() {
                    bail!("Invalid authentication provider routing information");
                }
                let saved = if routing.is_some() {
                    if routing != routing_info.parse::<u64>().ok() {
                        bail!("Synchronization route mismatch");
                    }
                    Some(validated_store(&updated.ok_or_report()?)?)
                } else {
                    None
                };
                Ok((
                    AnisetteDataResponse::Data(AnisetteData {
                        machine_id,
                        one_time_password,
                        routing_info,
                        _device_description: client_info.client_info.clone(),
                        device_unique_identifier: state.get_device_id(),
                        local_user_id: state.local_user_id(),
                        generated_at: SystemTime::now(),
                    }),
                    saved,
                ))
            }
            AnisetteHeaders::GetHeadersError { message } => {
                if message.contains("-45061") {
                    warn!("Server says anisette not provisioned");
                    return Ok((AnisetteDataResponse::IncorrectlyProvisioned, None));
                }
                Err(report!("Failed to get anisette headers").attach(message))
            }
        }
    }

    async fn get_state(
        &mut self,
        gs: &Arc<GrandSlam>,
        force_reset: bool,
    ) -> Result<&mut AnisetteState, Report> {
        if force_reset {
            bail!("Local authentication state needs reset");
        }
        let profile = self.get_client_info().await?;
        let profile_id = profile_id(&profile);
        if self.state.is_none() {
            self.state = Some(
                match self
                    .storage
                    .retrieve_data(ANISETTE_STATE_KEY)
                    .context("Failed to read local authentication state")?
                {
                    Some(bytes) => {
                        let state: AnisetteState = plist::from_bytes(&bytes)
                            .context("Invalid local authentication state")?;
                        if !state.is_provisioned()
                            || state.profile_id.as_deref() != Some(profile_id.as_str())
                        {
                            bail!("Local authentication state needs reset");
                        }
                        state
                    }
                    None => {
                        let mut state = AnisetteState::new();
                        state.profile_id = Some(profile_id);
                        state
                    }
                },
            );
        }

        let state = self.state.as_mut().ok_or_report()?;
        if !state.is_provisioned() {
            info!("Provisioning required...");
            Self::provision(state, gs, &self.url, self.websocket_proxy.as_deref())
                .await
                .context("Failed to provision")?;
            let mut writer = std::io::BufWriter::new(Vec::new());
            plist::to_writer_xml(&mut writer, &state)?;
            self.storage
                .store_data(ANISETTE_STATE_KEY, &writer.into_inner()?)
                .context("Failed to save local authentication state")?;
        }

        Ok(state)
    }

    async fn provisioning_headers(state: &AnisetteState) -> Result<HeaderMap, Report> {
        let mut headers = HeaderMap::new();
        headers.insert(
            "X-Apple-I-MD-LU",
            HeaderValue::from_str(&state.local_user_id())?,
        );
        headers.insert(
            "Content-Type",
            HeaderValue::from_static("application/x-www-form-urlencoded"),
        );
        headers.insert("Accept", HeaderValue::from_static("*/*"));
        headers.insert("X-Apple-Client-App-Name", HeaderValue::from_static("Setup"));
        headers.insert(
            "X-Apple-I-Client-Time",
            HeaderValue::from_str(
                &plist::Date::from(std::time::SystemTime::now()).to_xml_format(),
            )?,
        );
        headers.insert(
            "X-Mme-Device-Id",
            HeaderValue::from_str(&state.get_device_id())?,
        );

        Ok(headers)
    }
    async fn provision(
        state: &mut AnisetteState,
        gs: &Arc<GrandSlam>,
        url: &str,
        proxy_url: Option<&str>,
    ) -> Result<(), Report> {
        let start_provisioning = gs.get_url("midStartProvisioning")?;
        let end_provisioning = gs.get_url("midFinishProvisioning")?;

        let mut websocket_url = reqwest::Url::parse(&format!("{}/v3/provisioning_session", url))?;
        let scheme = if websocket_url.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        websocket_url
            .set_scheme(scheme)
            .map_err(|_| report!("Invalid provisioning socket URL"))?;

        debug!("Starting local provisioning");
        // let (mut ws_stream, _) = timeout(
        //     Duration::from_secs(30),
        //     tokio_tungstenite::connect_async(&websocket_url),
        // )
        // .await
        // .map_err(|_| {
        //     report!("Timed out connecting to provisioning socket. Try a different anisette server.")
        // })
        // .context("Failed to connect to provisioning socket")?
        // .context("Failed to connect to provisioning socket")?;

        let mut ws = AppWebSocket::connect(websocket_url.as_str(), proxy_url)
            .await
            .context("Failed to connect to provisioning socket")?;

        debug!("Connected to provisioning socket");

        loop {
            let Some(msg) = ws.next().await else {
                bail!("Provisioning socket closed unexpectedly")
            };
            let msg = msg?;

            let text = match msg {
                WsMessage::Close => bail!("Provisioning socket closed unexpectedly"),
                WsMessage::Text(t) => t,
            };

            debug!("Received provisioning message");
            let provision_msg: ProvisioningMessage = serde_json::from_str(&text)?;

            match provision_msg {
                ProvisioningMessage::GiveIdentifier => {
                    ws.send_text(
                        serde_json::json!({
                            "identifier": BASE64_STANDARD.encode(state.keychain_identifier),
                        })
                        .to_string(),
                    )
                    .await
                    .context("Failed to send identifier")?;
                }
                ProvisioningMessage::GiveStartProvisioningData => {
                    let body = plist!(dict {
                        "Header": {},
                        "Request": {}
                    });

                    let response = gs
                        .plist_request(
                            &start_provisioning,
                            &body,
                            Some(Self::provisioning_headers(state).await?),
                            None,
                        )
                        .await
                        .context("Failed to send start provisioning request")?;

                    let spim = response
                        .get_str("spim")
                        .context("Start provisioning response missing spim")?;

                    ws.send_text(
                        serde_json::json!({
                            "spim": spim,
                        })
                        .to_string(),
                    )
                    .await
                    .context("Failed to send start provisioning data")?;
                }
                ProvisioningMessage::GiveEndProvisioningData { cpim } => {
                    let body = plist!(dict {
                        "Header": {},
                        "Request": {
                            "cpim": cpim,
                        }
                    });

                    let response = gs
                        .plist_request(
                            &end_provisioning,
                            &body,
                            Some(Self::provisioning_headers(state).await?),
                            None,
                        )
                        .await
                        .context("Failed to send end provisioning request")?;

                    let routing = match response.get("X-Apple-I-MD-RINFO") {
                        Some(value) => value
                            .as_unsigned_integer()
                            .or_else(|| value.as_string().and_then(|s| s.parse().ok()))
                            .context("Invalid Apple authentication routing information")?,
                        None => 0,
                    };
                    let mut finish = serde_json::json!({
                        "ptm": response.get_str("ptm").context("End provisioning response missing ptm")?,
                        "tk": response.get_str("tk").context("End provisioning response missing tk")?,
                    });
                    if url.starts_with("http://127.0.0.1:") {
                        finish["routing"] = routing.into();
                    } else if routing != 0 {
                        finish["X-Apple-I-MD-RINFO"] = routing.to_string().into();
                    }
                    ws.send_text(finish.to_string())
                        .await
                        .context("Failed to send start provisioning data")?;
                }
                ProvisioningMessage::ProvisioningSuccess { adi_pb } => {
                    let blob = BASE64_STANDARD.decode(adi_pb)?;
                    if blob.is_empty() || blob.len() > 1024 * 1024 {
                        bail!("Invalid authentication provider state size");
                    }
                    state.adi_pb = Some(blob);
                    let _ = ws.close().await;
                    info!("Provisioning successful");
                    break;
                }
                ProvisioningMessage::Timeout => bail!("Anisette provisioning timed out"),
                ProvisioningMessage::InvalidIdentifier => {
                    bail!("Anisette provisioning failed: invalid identifier")
                }
                ProvisioningMessage::StartProvisioningError { message } => {
                    return Err(
                        report!("Anisette provisioning failed: start provisioning error")
                            .attach(message),
                    );
                }
                ProvisioningMessage::EndProvisioningError { message } => {
                    return Err(
                        report!("Anisette provisioning failed: end provisioning error")
                            .attach(message),
                    );
                }
            }
        }

        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "result")]
enum ProvisioningMessage {
    GiveIdentifier,
    GiveStartProvisioningData,
    GiveEndProvisioningData { cpim: String },
    ProvisioningSuccess { adi_pb: String },
    Timeout,
    InvalidIdentifier,
    StartProvisioningError { message: String },
    EndProvisioningError { message: String },
}

#[derive(Deserialize)]
#[serde(tag = "result")]
enum AnisetteHeaders {
    GetHeadersError {
        message: String,
    },
    Headers {
        #[serde(rename = "X-Apple-I-MD-M")]
        machine_id: String,
        #[serde(rename = "X-Apple-I-MD")]
        one_time_password: String,
        #[serde(rename = "X-Apple-I-MD-RINFO")]
        routing_info: String,
        #[serde(default)]
        adi_pb: Option<String>,
    },
}
