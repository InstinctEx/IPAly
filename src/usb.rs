//! USB by default, optionally paired Wi-Fi for refresh. These calls block, so GUI callers should use a worker.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub version: String,
}

trait Tools {
    fn run(&self, tool: &str, args: &[&str], seconds: u64) -> Result<String>;
}

#[derive(Debug, thiserror::Error)]
#[error("Unlock your iPhone and tap Trust to continue")]
struct TrustPending;

struct Homebrew;

// Installer output can include absolute paths, app names and device identifiers.
// Only emit the known stage and an optional bounded integer to the GUI.
fn progress(line: &str) -> Option<(&'static str, Option<u8>)> {
    let line = line.trim();
    let stage = if line.starts_with("Copying ") || line.starts_with("Copying:") {
        "transfer"
    } else if line.starts_with("Install:")
        || line.starts_with("Upgrade:")
        || line.starts_with("Installing ")
        || line.starts_with("Upgrading ")
    {
        "install"
    } else {
        return None;
    };
    let percent = line
        .strip_suffix("%)")
        .and_then(|s| s.rsplit_once('('))
        .and_then(|(_, n)| n.parse::<u8>().ok())
        .filter(|n| *n <= 100);
    Some((stage, percent))
}

fn read_output(stream: impl Read, listing: bool, report: bool) -> Result<String> {
    let limit = if listing {
        32 * 1024 * 1024
    } else {
        512 * 1024
    };
    let mut bytes = Vec::new();
    let mut line_start = 0;
    let mut chunk = [0; 8192];
    let mut previous = None;
    let mut sent = 0;
    let mut stream = stream.take(limit + 1);
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        let start = bytes.len();
        bytes.extend_from_slice(&chunk[..n]);
        ensure!(bytes.len() <= limit as usize, "USB response too large");
        if report && sent < 512 {
            for i in start..bytes.len() {
                if !matches!(bytes[i], b'\r' | b'\n') {
                    continue;
                }
                let line = &bytes[line_start..i];
                line_start = i + 1;
                if line.len() <= 4096
                    && sent < 512
                    && let Ok(line) = std::str::from_utf8(line)
                    && let Some(event) = progress(line)
                    && previous != Some(event)
                {
                    let (stage, percent) = event;
                    eprintln!(
                        "IPALY_PROGRESS {}",
                        serde_json::json!({"stage":stage,"percent":percent})
                    );
                    previous = Some(event);
                    sent += 1;
                }
            }
        }
    }
    String::from_utf8(bytes).context("USB response is not UTF-8")
}

fn resolve_tool(tool: &str, bundled_dir: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = bundled_dir {
        let bundled = dir.join(tool);
        if bundled.is_file() {
            return Ok(bundled);
        }
    }
    ["/opt/homebrew/bin", "/usr/local/bin"]
        .map(|dir| Path::new(dir).join(tool))
        .into_iter()
        .find(|path| path.is_file())
        .with_context(|| {
            format!(
                "Missing bundled USB tool {tool}. Reinstall IPAly (or install libimobiledevice and ideviceinstaller for CLI builds)"
            )
        })
}

impl Tools for Homebrew {
    fn run(&self, tool: &str, args: &[&str], seconds: u64) -> Result<String> {
        let exe = std::env::current_exe().ok();
        let path = resolve_tool(tool, exe.as_deref().and_then(Path::parent))?;
        // Never log arbitrary device output. Clear overrides such as USBMUXD_SOCKET_ADDRESS.
        let pairing = tool == "idevicepair" && args.last() == Some(&"pair");
        let mut child = Command::new(path)
            .args(args)
            .env_clear()
            .stdin(Stdio::null())
            .stderr(if pairing {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .spawn()
            .with_context(|| format!("Cannot start {tool}. Check your Homebrew installation"))?;
        let stdout = child.stdout.take().context("Missing USB output pipe")?;
        let listing = tool == "ideviceinstaller" && args.contains(&"list");
        let report = tool == "ideviceinstaller"
            && !listing
            && std::env::var_os("IPALY_PROGRESS").as_deref() == Some("1".as_ref());
        let output = thread::spawn(move || read_output(stdout, listing, report));
        let errors = child.stderr.take().map(|stream| {
            thread::spawn(move || {
                let mut bytes = vec![];
                let _ = stream.take(8192).read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).contains("Please accept the trust dialog")
            })
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < Duration::from_secs(seconds) => {
                    thread::sleep(Duration::from_millis(30))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    anyhow::bail!("{tool} stopped responding. Check the phone before retrying")
                }
            }
        };
        let response = output
            .join()
            .map_err(|_| anyhow::anyhow!("Cannot read USB output"))??;
        let pending = errors.is_some_and(|reader| reader.join().unwrap_or(false));
        if pairing
            && !status.success()
            && (pending || response.contains("Please accept the trust dialog"))
        {
            return Err(TrustPending.into());
        }
        ensure!(
            status.success(),
            "{tool} failed. Unlock and reconnect the device"
        );
        Ok(response)
    }
}

struct PairedNetwork;
impl Tools for PairedNetwork {
    fn run(&self, tool: &str, args: &[&str], seconds: u64) -> Result<String> {
        let mut network = vec!["-n"];
        if tool != "idevice_id" {
            ensure!(!args.contains(&"pair"), "Pair over USB first");
            network.extend_from_slice(args);
        }
        Homebrew.run(tool, &network, seconds)
    }
}

pub(crate) fn reachable(id: &str, wifi: bool) -> Result<bool> {
    reachable_with(id, wifi, &Homebrew, &PairedNetwork)
}
fn reachable_with(id: &str, wifi: bool, usb: &dyn Tools, network: &dyn Tools) -> Result<bool> {
    Ok(ids(usb)?.iter().any(|d| d == id) || (wifi && ids(network)?.iter().any(|d| d == id)))
}
fn ids(tools: &dyn Tools) -> Result<Vec<String>> {
    let output = tools.run("idevice_id", &["-l"], 5)?;
    output
        .lines()
        .filter(|s| !s.is_empty())
        .map(|s| {
            let valid = matches!(s.len(), 25 | 40)
                && s.bytes().enumerate().all(|(i, b)| {
                    if s.len() == 25 && i == 8 {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                });
            ensure!(valid, "Unexpected device identifier from idevice_id");
            Ok(s.to_owned())
        })
        .collect()
}

fn connected(tools: &dyn Tools, id: &str) -> Result<()> {
    ensure!(
        ids(tools)?.iter().any(|d| d == id),
        "Reconnect the selected device over USB"
    );
    Ok(())
}

pub fn connected_ids() -> Result<Vec<String>> {
    ids(&Homebrew)
}

pub fn devices() -> Result<Vec<Device>> {
    discover(&Homebrew)
}

fn discover(tools: &dyn Tools) -> Result<Vec<Device>> {
    Ok(ids(tools)?
        .into_iter()
        .map(|id| {
            // Simple mode skips libimobiledevice's automatic trust handshake.
            let info = |key, fallback: &str| {
                tools
                    .run("ideviceinfo", &["-s", "-u", &id, "-k", key], 4)
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                    .unwrap_or_else(|| fallback.to_owned())
            };
            Device {
                name: info("DeviceName", "USB device"),
                version: info("ProductVersion", "unknown"),
                id,
            }
        })
        .collect())
}

/// Only invoke after a user requests pairing.
pub fn pair(id: &str) -> Result<()> {
    pair_with(&Homebrew, id)
}

fn pair_with(tools: &dyn Tools, id: &str) -> Result<()> {
    connected(tools, id)?;
    if validate_pair(tools, id).is_ok() {
        return Ok(());
    }
    let started = Instant::now();
    loop {
        connected(tools, id)?;
        match tools.run("idevicepair", &["-u", id, "pair"], 10) {
            Ok(_) => break,
            Err(error)
                if error.is::<TrustPending>() && started.elapsed() < Duration::from_secs(60) =>
            {
                thread::sleep(Duration::from_secs(1));
            }
            Err(error) => {
                return Err(error).context("Unlock your iPhone and accept Trust, then start again");
            }
        }
    }
    validate_pair(tools, id)
}

fn validate_pair(tools: &dyn Tools, id: &str) -> Result<()> {
    // A validate handshake can initiate pairing on an unknown host. First
    // require an existing pair record for this exact device.
    let host = tools
        .run("idevicepair", &["-u", id, "hostid"], 5)
        .context("Pair this device first")?;
    ensure!(
        host.trim().len() == 36
            && host
                .trim()
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'-'),
        "Pair this device first"
    );
    tools
        .run("idevicepair", &["-u", id, "validate"], 10)
        .context("Unlock the phone and verify pairing")?;
    Ok(())
}

/// A GUI that opted into the control channel must explicitly proceed. Treat
/// an interrupted GUI as cancellation before pausing any recipe or sending data.
pub(crate) fn confirm_transfer() -> Result<()> {
    if std::env::var_os("IPALY_TRANSFER_GATE").as_deref() != Some("1".as_ref()) {
        return Ok(());
    }
    eprintln!("IPALY_PROGRESS {}", serde_json::json!({"stage":"ready"}));
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(accept_transfer(std::io::stdin().lock()));
    });
    ensure!(
        rx.recv_timeout(Duration::from_secs(30)).unwrap_or(false),
        "Cancelled before transfer. No device change was attempted."
    );
    Ok(())
}

fn accept_transfer(mut input: impl Read) -> bool {
    let mut reply = [0];
    input.read_exact(&mut reply).is_ok() && reply == [1]
}

/// Call with a private, already signed and verified IPA from the signing stage.
pub(crate) fn install(
    id: &str,
    ipa: &Path,
    update_only: bool,
    wifi: bool,
    update_from: Option<&str>,
) -> Result<()> {
    let ipa = ipa.canonicalize()?;
    ensure!(
        ipa.is_file()
            && ipa
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("ipa")),
        "Expected a signed IPA file"
    );
    let inv = crate::inspect(BufReader::new(File::open(&ipa)?))?;
    let plan = crate::plan(&inv, crate::Mode::MainOnly);
    let bundle = plan
        .ids_requested
        .first()
        .context("A valid app bundle ID is required")?;
    let network = update_only && wifi && !ids(&Homebrew)?.iter().any(|d| d == id);
    transfer(
        if network {
            &PairedNetwork as &dyn Tools
        } else {
            &Homebrew as &dyn Tools
        },
        id,
        ipa.to_str().context("IPA path must be UTF-8")?,
        bundle,
        update_only || update_from.is_some(),
        if update_only {
            inv.app.info.build.as_deref()
        } else {
            update_from
        },
    )
}

#[derive(Deserialize)]
struct Installed {
    #[serde(rename = "CFBundleIdentifier")]
    id: String,
    #[serde(rename = "CFBundleVersion")]
    build: Option<String>,
    #[serde(rename = "SignerIdentity")]
    signer: Option<String>,
}

/// Read only signing metadata for the exact installed host. No Keychain
/// items, user defaults or app container data are read or persisted.
pub(crate) fn installed_storage(
    id: &str,
    bundle: &str,
    wifi: bool,
) -> Result<crate::sign::Storage> {
    let tools: &dyn Tools = if wifi && !ids(&Homebrew)?.iter().any(|d| d == id) {
        &PairedNetwork
    } else {
        &Homebrew
    };
    connected(tools, id)?;
    let listing = tools
        .run(
            "ideviceinstaller",
            &[
                "-u",
                id,
                "list",
                "--xml",
                "-b",
                bundle,
                "-a",
                "CFBundleIdentifier",
                "-a",
                "Entitlements",
            ],
            30,
        )
        .context("Unlock your phone to verify the app’s login storage")?;
    parse_storage(&listing, bundle)
}

fn parse_storage(listing: &str, bundle: &str) -> Result<crate::sign::Storage> {
    #[derive(Deserialize)]
    struct App {
        #[serde(rename = "CFBundleIdentifier")]
        id: String,
        #[serde(rename = "Entitlements")]
        storage: crate::sign::Storage,
    }
    let mut apps: Vec<App> = plist::from_bytes(listing.as_bytes()).map_err(|_| {
        anyhow::anyhow!("Cannot verify the installed app’s login storage. Update stopped.")
    })?;
    ensure!(
        apps.len() == 1 && apps[0].id == bundle,
        "Installed identity changed. Review the app again."
    );
    Ok(apps.remove(0).storage)
}

/// Read-only review shared by account and local-profile installation.
/// A matching build alone is insufficient to establish ownership.
pub(crate) fn review_target(
    device: &str,
    team: &str,
    bundle: &str,
) -> Result<(Option<String>, Option<crate::sign::Storage>)> {
    let build = installed_build(device, bundle)?;
    let storage = if build.is_some() {
        let old = installed_storage(device, bundle, false)?;
        old.check_owner(team, bundle)?;
        Some(old)
    } else {
        None
    };
    Ok((build, storage))
}

pub fn phone_review(device: &str, team: &str, bundle: &str) -> Result<serde_json::Value> {
    let (build, storage) = review_target(device, team, bundle)?;
    Ok(
        serde_json::json!({"installed_build":build,"storage_warning":storage.is_some_and(|s|s.has_shared_storage())}),
    )
}

pub(crate) fn installed_build(id: &str, bundle: &str) -> Result<Option<String>> {
    lookup(&Homebrew, id, bundle)
}

fn development(signer: &str) -> bool {
    signer.starts_with("Apple Development:") || signer.starts_with("iPhone Developer:")
}

#[derive(Serialize)]
pub struct DevelopmentApp {
    bundle_id: String,
    build: Option<String>,
    signer: String,
}

/// List only recognized development signatures on an already paired phone.
/// A signer may identify an individual. Return only the issuer class to the UI.
pub fn installed_apps(id: &str) -> Result<Vec<DevelopmentApp>> {
    development_apps(&Homebrew, id)
}

fn development_apps(tools: &dyn Tools, id: &str) -> Result<Vec<DevelopmentApp>> {
    let mut results = Vec::new();
    for app in installed(tools, id)? {
        let Some(signer) = app.signer.as_deref().filter(|s| development(s)) else {
            continue;
        };
        ensure!(
            app.id.len() <= 255 && !app.id.is_empty() && !app.id.chars().any(char::is_control),
            "Invalid installed app identifier"
        );
        results.push(DevelopmentApp {
            bundle_id: app.id,
            build: app
                .build
                .filter(|s| s.len() <= 128 && !s.chars().any(char::is_control)),
            signer: signer.split(':').next().unwrap_or_default().into(),
        });
    }
    results.sort_by(|a, b| a.bundle_id.cmp(&b.bundle_id));
    Ok(results)
}

fn installed(tools: &dyn Tools, id: &str) -> Result<Vec<Installed>> {
    connected(tools, id)?;
    validate_pair(tools, id)?;
    let listing = tools
        .run(
            "ideviceinstaller",
            &[
                "-u",
                id,
                "list",
                "--xml",
                "-a",
                "CFBundleIdentifier",
                "-a",
                "CFBundleVersion",
                "-a",
                "SignerIdentity",
            ],
            30,
        )
        .context(
            "Cannot check installed apps. Unlock the phone and check ideviceinstaller 1.2 or newer",
        )?;
    let apps: Vec<Installed> =
        plist::from_bytes(listing.as_bytes()).context("Cannot verify installed apps")?;
    Ok(apps)
}

fn lookup(tools: &dyn Tools, id: &str, bundle: &str) -> Result<Option<String>> {
    let apps = installed(tools, id)?;
    let mut matching = apps
        .into_iter()
        .filter(|a| a.id.eq_ignore_ascii_case(bundle));
    let Some(app) = matching.next() else {
        return Ok(None);
    };
    ensure!(
        app.id == bundle && matching.next().is_none(),
        "Ambiguous installed app ID. No changes made."
    );
    ensure!(
        app.signer.as_deref().is_some_and(development),
        "An app with this ID is already installed without a recognized development signature. It was left unchanged."
    );
    let build = app
        .build
        .context("Installed build unavailable. Cannot verify update.")?;
    ensure!(
        !build.is_empty()
            && build.len() <= 128
            && build
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c)),
        "Invalid installed build"
    );
    Ok(Some(build))
}

fn transfer(
    tools: &dyn Tools,
    id: &str,
    path: &str,
    bundle: &str,
    update_only: bool,
    expected: Option<&str>,
) -> Result<()> {
    let actual = lookup(tools, id, bundle)?;
    let (verb, complete) = if update_only {
        ensure!(
            expected.is_some() && actual.as_deref() == expected,
            "The installed app changed or is missing. Review the update again."
        );
        ("upgrade", "Upgrade: Complete")
    } else {
        ensure!(
            actual.is_none(),
            "An app with this ID is already installed. Review the update before continuing."
        );
        ("install", "Install: Complete")
    };
    connected(tools, id)?;
    let output = tools.run("ideviceinstaller", &["-u", id, verb, path], 900)
        .context("Transfer or installation failed. Check USB, signing profile, storage and available app slots before retrying")?;
    ensure!(
        output
            .split(['\r', '\n'])
            .any(|s| s == complete || s == format!("{complete} (100%)")),
        "Installation status unknown. Check the device before retrying"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    const ID: &str = "01234567-0000000000000000";
    const BUNDLE: &str = "org.example.app";
    const FILE: &str = "/temporary folder/Example.ipa";

    #[test]
    fn disabled_or_closed_desktop_channel_never_proceeds() {
        for input in [&[][..], &[0], &[2]] {
            assert!(!accept_transfer(input));
        }
        assert!(accept_transfer(&[1][..]));
    }

    #[test]
    fn progress_only_contains_stage_and_bounded_percentage() {
        assert_eq!(
            progress("Copying 'private' to device... (43%)"),
            Some(("transfer", Some(43)))
        );
        assert_eq!(
            progress("Upgrade: Installing (78%)"),
            Some(("install", Some(78)))
        );
        assert_eq!(
            progress("Install: Complete (100%)"),
            Some(("install", Some(100)))
        );
        assert_eq!(
            progress("Install: private details (101%)"),
            Some(("install", None))
        );
        assert_eq!(progress("unrelated 5%"), None);
    }

    #[test]
    fn app_inventory_has_a_separate_output_limit() -> Result<()> {
        let bytes = vec![b'x'; 600 * 1024];
        assert_eq!(
            read_output(bytes.as_slice(), true, false)?.len(),
            bytes.len()
        );
        assert!(read_output(bytes.as_slice(), false, false).is_err());
        Ok(())
    }

    #[test]
    fn overview_requires_pairing_and_omits_personal_signer_data() -> Result<()> {
        let fake = Fake {
            installed: true,
            ..Fake::default()
        };
        let result = development_apps(&fake, ID)?;
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].bundle_id, BUNDLE);
        assert_eq!(result[0].signer, "Apple Development");
        assert!(!development("Apple iPhone OS Application Signing"));
        assert!(
            development_apps(
                &Fake {
                    no_record: true,
                    ..Fake::default()
                },
                ID
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn storage_metadata_requires_exact_app_and_signed_owner() -> Result<()> {
        let data = r#"<plist><array><dict>
        <key>CFBundleIdentifier</key><string>org.example.app</string>
        <key>Entitlements</key><dict>
        <key>application-identifier</key><string>TEST123456.org.example.app</string>
        <key>com.apple.developer.team-identifier</key><string>TEST123456</string>
        </dict></dict></array></plist>"#;
        let old = parse_storage(data, BUNDLE)?;
        old.check_owner("TEST123456", BUNDLE)?;
        assert!(!old.has_shared_storage());
        assert!(parse_storage(data, "other").is_err());
        assert!(parse_storage(&data.replace("Entitlements", "Unknown"), BUNDLE).is_err());
        Ok(())
    }

    #[test]
    fn refresh_never_reinstalls() {
        assert!(transfer(&Fake::default(), ID, FILE, BUNDLE, true, Some("1")).is_err());
    }
    #[test]
    fn refresh_checks_build() {
        let fake = Fake {
            installed: true,
            ..Fake::default()
        };
        assert!(transfer(&fake, ID, FILE, BUNDLE, true, Some("2")).is_err());
        assert!(transfer(&fake, ID, FILE, BUNDLE, true, Some("1")).is_ok());
    }
    #[derive(Default)]
    struct Fake {
        installed: bool,
        disconnected: bool,
        no_record: bool,
        incomplete: bool,
        calls: RefCell<Vec<String>>,
    }

    impl Tools for Fake {
        fn run(&self, tool: &str, args: &[&str], _: u64) -> Result<String> {
            let mut calls = self.calls.borrow_mut();
            calls.push(format!("{tool} {}", args.join(" ")));
            Ok(match (tool, args) {
                ("idevice_id", ["-l"]) if self.disconnected && calls.len() > 1 => String::new(),
                ("idevice_id", ["-l"]) => format!("{ID}\n"),
                ("ideviceinfo", ["-s", "-u", ID, "-k", "DeviceName"]) => "Example phone\n".into(),
                ("ideviceinfo", ["-s", "-u", ID, "-k", "ProductVersion"]) => "17.0\n".into(),
                ("idevicepair", ["-u", ID, "pair" | "validate"]) => String::new(),
                ("idevicepair", ["-u", ID, "hostid"]) if self.no_record => String::new(),
                ("idevicepair", ["-u", ID, "hostid"]) => {
                    "00000000-0000-0000-0000-000000000000".into()
                }
                (
                    "ideviceinstaller",
                    [
                        "-u",
                        ID,
                        "list",
                        "--xml",
                        "-a",
                        "CFBundleIdentifier",
                        "-a",
                        "CFBundleVersion",
                        "-a",
                        "SignerIdentity",
                    ],
                ) => {
                    let app = if self.installed {
                        "<dict><key>CFBundleIdentifier</key><string>org.example.app</string><key>CFBundleVersion</key><string>1</string><key>SignerIdentity</key><string>Apple Development: Test</string></dict>"
                    } else {
                        ""
                    };
                    format!("<plist><array>{app}</array></plist>")
                }
                ("ideviceinstaller", ["-u", ID, "install", FILE])
                    if !self.installed && self.incomplete =>
                {
                    "Install: Pending".into()
                }
                ("ideviceinstaller", ["-u", ID, "install", FILE]) if !self.installed => {
                    "\rInstall: Complete\n".into()
                }
                ("ideviceinstaller", ["-u", ID, "upgrade", FILE]) if self.installed => {
                    "\rUpgrade: Complete (100%)\n".into()
                }
                _ => panic!("Unexpected command {tool} {args:?}"),
            })
        }
    }

    #[test]
    fn refresh_rechecks_reconnection_and_wifi_consent() -> Result<()> {
        struct Discovery(RefCell<Vec<String>>);
        impl Tools for Discovery {
            fn run(&self, tool: &str, args: &[&str], _: u64) -> Result<String> {
                assert_eq!(tool, "idevice_id");
                assert_eq!(args, ["-l"]);
                Ok(self.0.borrow_mut().remove(0))
            }
        }
        let usb = Discovery(RefCell::new(vec![
            String::new(),
            String::new(),
            format!("{ID}\n"),
        ]));
        let network = Discovery(RefCell::new(vec![format!("{ID}\n")]));
        assert!(!reachable_with(ID, false, &usb, &network)?);
        assert_eq!(network.0.borrow().len(), 1);
        assert!(reachable_with(ID, true, &usb, &network)?);
        assert!(reachable_with(ID, false, &usb, &network)?);
        Ok(())
    }
    #[test]
    fn discovery_never_pairs() {
        let fake = Fake::default();
        let devices = discover(&fake).unwrap();
        assert_eq!(devices[0].name, "Example phone");
        assert_eq!(devices[0].version, "17.0");
        assert_eq!(fake.calls.borrow().len(), 3);
        pair_with(&fake, ID).unwrap();
        assert!(!fake.calls.borrow().iter().any(|c| c.ends_with(" pair")));
    }

    #[test]
    fn start_pairs_an_unknown_phone_then_validates() -> Result<()> {
        struct NewPhone(Fake);
        impl Tools for NewPhone {
            fn run(&self, tool: &str, args: &[&str], seconds: u64) -> Result<String> {
                if args.last() == Some(&"hostid")
                    && !self.0.calls.borrow().iter().any(|c| c.ends_with(" pair"))
                {
                    return Ok(String::new());
                }
                self.0.run(tool, args, seconds)
            }
        }
        let phone = NewPhone(Fake::default());
        pair_with(&phone, ID)?;
        let calls = phone.0.calls.borrow();
        assert_eq!(calls.iter().filter(|c| c.ends_with(" pair")).count(), 1);
        assert!(calls.last().unwrap().ends_with(" validate"));
        Ok(())
    }
    #[test]
    fn update_is_scoped_to_the_reviewed_app_and_build() {
        let fake = Fake {
            installed: true,
            ..Fake::default()
        };
        for (bundle, build) in [
            ("org.example.other", "1"),
            ("org.example.APP", "1"),
            (BUNDLE, "2"),
        ] {
            assert!(transfer(&fake, ID, FILE, bundle, true, Some(build)).is_err());
        }
        assert!(fake.calls.borrow().iter().all(|call| !call.ends_with(FILE)));
        transfer(&fake, ID, FILE, BUNDLE, true, Some("1")).unwrap();
        assert_eq!(
            fake.calls
                .borrow()
                .iter()
                .filter(|call| call.ends_with(FILE))
                .count(),
            1
        );
    }
    #[test]
    fn install_or_upgrade_without_uninstall() {
        for installed in [true, false] {
            let fake = Fake {
                installed,
                ..Fake::default()
            };
            if installed {
                assert!(transfer(&fake, ID, FILE, BUNDLE, false, None).is_err());
                assert!(fake.calls.borrow().iter().all(|s| !s.ends_with(FILE)));
            }
            transfer(&fake, ID, FILE, BUNDLE, installed, installed.then_some("1")).unwrap();
            assert!(fake.calls.borrow().last().unwrap().ends_with(FILE));
        }
    }
    #[test]
    fn never_install_after_disconnect_or_missing_pairing() {
        for disconnected in [true, false] {
            let fake = Fake {
                disconnected,
                no_record: !disconnected,
                ..Fake::default()
            };
            assert!(transfer(&fake, ID, FILE, BUNDLE, false, None).is_err());
            assert!(fake.calls.borrow().iter().all(|s| !s.ends_with(FILE)));
        }
    }
    #[test]
    fn bundled_usb_tool_takes_precedence_over_system_paths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let fake_tool = dir.path().join("idevice_id");
        std::fs::write(&fake_tool, b"")?;
        assert_eq!(resolve_tool("idevice_id", Some(dir.path()))?, fake_tool);
        assert!(resolve_tool("nonexistent-usb-tool", Some(dir.path())).is_err());
        Ok(())
    }

    #[test]
    fn incomplete_installation_is_never_retried() {
        let fake = Fake {
            incomplete: true,
            ..Fake::default()
        };
        assert!(transfer(&fake, ID, FILE, BUNDLE, false, None).is_err());
        assert_eq!(
            fake.calls
                .borrow()
                .iter()
                .filter(|s| s.ends_with(FILE))
                .count(),
            1
        );
    }
}
