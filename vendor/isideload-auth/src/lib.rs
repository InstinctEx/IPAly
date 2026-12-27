use rootcause::{
    hooks::{Hooks, context_formatter::ContextFormatterHook},
    prelude::*,
};

pub mod anisette;
mod apple_root;
pub mod auth;
pub mod dev;
pub mod util;

// Upstream isideload GrandSlam client identity (commits 629759e, 476ca11, d5c6e65).
const CLIENT_APP_NAME: &str = "Xcode";
const CLIENT_BUNDLE_ID: &str = "com.apple.dt.Xcode";

#[derive(Debug, thiserror::Error)]
pub enum SideloadError {
    #[error("Auth error {0}: {1}")]
    AuthWithMessage(i64, String),

    #[error("Plist parse error: {0}")]
    PlistParseError(String),

    #[error("Developer error {0}: {1}")]
    DeveloperError(i64, String),

    #[error("Invalid bundle: {0}")]
    InvalidBundle(String),
}

// The default reqwest error formatter sucks and provides no info
struct ReqwestErrorFormatter;

impl ContextFormatterHook<reqwest::Error> for ReqwestErrorFormatter {
    fn display(
        &self,
        report: rootcause::ReportRef<'_, reqwest::Error, markers::Uncloneable, markers::Local>,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        writeln!(f, "{}", report.format_current_context_unhooked())?;
        let mut source = report.current_context_error_source();
        while let Some(s) = source {
            writeln!(f, "Caused by: {:?}", s)?;
            source = s.source();
        }
        Ok(())
    }

    fn debug(
        &self,
        report: rootcause::ReportRef<'_, reqwest::Error, markers::Uncloneable, markers::Local>,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        writeln!(f, "{}", report.format_current_context_unhooked())?;
        let mut source = report.current_context_error_source();
        while let Some(s) = source {
            writeln!(f, "Caused by: {:?}", s)?;
            source = s.source();
        }
        Ok(())
    }
}

pub fn init() -> Result<(), Report> {
    Hooks::new()
        .context_formatter::<reqwest::Error, _>(ReqwestErrorFormatter)
        .install()
        .context("Failed to install error reporting hooks")?;

    Ok(())
}

// The authentication-only subset no longer inherits TLS initialization from
// the upstream device transport. Reqwest's rustls-no-provider feature requires
// a process-default provider even for its private loopback HTTP client.
#[cfg(not(feature = "wasm"))]
#[allow(deprecated)] // use the ring provider already enabled by the pinned auth library
pub(crate) fn initialize_tls() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}

/// Return only fixed diagnostic categories and numeric response codes. Never
/// render a report, URL, attachment or server-supplied error message to the UI.
pub fn safe_auth_failure(report: &Report) -> String {
    let mut stage = "Apple authentication";
    let mut status = None;
    for node in report.iter_reports() {
        if let Some(error) = node.downcast_current_context::<reqwest::Error>() {
            if let Some(code) = error.status() {
                status = Some(format!("HTTP {}", code.as_u16()));
            } else if error.is_timeout() {
                status = Some("network timeout".into());
            } else if error.is_connect() {
                status = Some("network/TLS connection failed".into());
            }
        }
        if let Some(error) = node.downcast_current_context::<SideloadError>() {
            match error {
                SideloadError::AuthWithMessage(code, _) => {
                    status = Some(format!("Apple status {code}"))
                }
                SideloadError::DeveloperError(code, _) => {
                    status = Some(format!("Developer status {code}"))
                }
                _ => {}
            }
        }
        let context = node.format_current_context_unhooked().to_string();
        match context.as_str() {
            "Failed to get anisette data for login" | "Failed to provision" => {
                stage = "Authentication provider data"
            }
            "Failed to fetch URL Bag"
            | "Apple rejected URL Bag request"
            | "Failed to parse URL Bag plist" => stage = "Apple authentication endpoints",
            "Failed to connect to provisioning socket" => {
                stage = "Authentication provider connection"
            }
            "Failed to send start provisioning request"
            | "Start provisioning response missing spim" => {
                stage = "Apple device-authentication start"
            }
            "Failed to send end provisioning request"
            | "End provisioning response missing ptm"
            | "End provisioning response missing tk" => {
                stage = "Apple device-authentication finish"
            }
            "Failed to read local authentication state"
            | "Failed to save local authentication state" => {
                stage = "Local authentication Keychain access"
            }
            "Invalid local authentication state" | "Local authentication state needs reset" => {
                stage = "Local authentication state"
            }
            "Failed to request /v3/client_info from anisette server"
            | "anisette server returned an error for /v3/client_info"
            | "Failed to parse /v3/client_info response" => {
                stage = "Authentication provider metadata"
            }
            "Failed to get anisette headers" => stage = "Authentication provider headers",
            "Anisette resync failed" => stage = "Local authentication resynchronization",
            "GrandSlam error during initial login request"
            | "Failed to send init login request"
            | "Failed to send initial login request" => stage = "Apple sign-in challenge",
            "GrandSlam error during proof login request" | "Failed to send proof login request" => {
                stage = "Apple password verification"
            }
            "Failed to complete trusted device 2FA" => stage = "Apple trusted-device verification",
            "Non-Apple authentication endpoint refused" => {
                status = Some("Unexpected endpoint refused".into())
            }
            _ => {}
        }
    }
    match status {
        Some(status) if stage == "Apple sign-in challenge" && status == "Apple status -20970" => "Apple rejected the initial sign-in request (-20970) before password verification. Check your Apple Account address. If it is correct, the app may need an authentication update.".into(),
        Some(status) if stage == "Apple sign-in challenge" && status == "Apple status -29004" => "Apple rejected the selected authentication environment (-29004) before password verification. Check the selected provider in Authentication options before trying again.".into(),
        Some(status) if stage == "Apple device-authentication finish" && status == "HTTP 401" => "Apple rejected device authentication (HTTP 401), before password verification. Check again later or use an existing compatible development profile.".into(),
        Some(status) => format!("{stage} failed ({status})."),
        None => format!("{stage} failed."),
    }
}
