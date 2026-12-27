//! USB by default, optionally paired Wi-Fi for refresh. These calls block, so GUI callers should use a worker.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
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

impl Tools for Homebrew {
    fn run(&self, tool: &str, args: &[&str], seconds: u64) -> Result<String> {
        let path = ["/opt/homebrew/bin", "/usr/local/bin"]
            .map(|dir| Path::new(dir).join(tool))
            .into_iter()
            .find(|path| path.is_file())
            .context("Run brew install libimobiledevice ideviceinstaller, then retry")?;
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
        const LIMIT: u64 = 512 * 1024;
        let output = thread::spawn(move || {
            let mut buf = String::new();
            stdout.take(LIMIT + 1).read_to_string(&mut buf)?;
            ensure!(buf.len() <= LIMIT as usize, "USB response too large");
            Ok::<_, anyhow::Error>(buf)
        });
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

pub(crate) fn installed_build(id: &str, bundle: &str) -> Result<Option<String>> {
    lookup(&Homebrew, id, bundle)
}

fn lookup(tools: &dyn Tools, id: &str, bundle: &str) -> Result<Option<String>> {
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
        app.signer.as_deref().is_some_and(
            |s| s.starts_with("Apple Development:") || s.starts_with("iPhone Developer:")
        ),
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
