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

struct Homebrew;

impl Tools for Homebrew {
    fn run(&self, tool: &str, args: &[&str], seconds: u64) -> Result<String> {
        let path = ["/opt/homebrew/bin", "/usr/local/bin"]
            .map(|dir| Path::new(dir).join(tool))
            .into_iter()
            .find(|path| path.is_file())
            .context("Run brew install libimobiledevice ideviceinstaller, then retry")?;
        // Never log arbitrary device output. Clear overrides such as USBMUXD_SOCKET_ADDRESS.
        let mut child = Command::new(path)
            .args(args)
            .env_clear()
            .stdin(Stdio::null())
            .stderr(Stdio::null())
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
    tools
        .run("idevicepair", &["-u", id, "pair"], 60)
        .context("Unlock the phone, tap Trust if prompted, then retry pairing")?;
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
pub(crate) fn install(id: &str, ipa: &Path, update_only: bool, wifi: bool) -> Result<()> {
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
        update_only,
        inv.app.info.build.as_deref(),
    )
}

#[derive(Deserialize)]
struct Installed {
    #[serde(rename = "CFBundleIdentifier")]
    id: String,
    #[serde(rename = "CFBundleVersion")]
    build: Option<String>,
}

fn transfer(
    tools: &dyn Tools,
    id: &str,
    path: &str,
    bundle: &str,
    update_only: bool,
    expected: Option<&str>,
) -> Result<()> {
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
                "-b",
                bundle,
                "-a",
                "CFBundleIdentifier",
                "-a",
                "CFBundleVersion",
            ],
            30,
        )
        .context(
            "Cannot check installed apps. Unlock the phone and check ideviceinstaller 1.2 or newer",
        )?;
    let apps: Vec<Installed> =
        plist::from_bytes(listing.as_bytes()).context("Cannot verify installed apps")?;
    let (verb, complete) = if let Some(installed) = apps.iter().find(|a| a.id == bundle) {
        ensure!(
            !update_only || (expected.is_some() && installed.build.as_deref() == expected),
            "Installed build changed or is unknown. Review a new install instead"
        );
        ("upgrade", "Upgrade: Complete")
    } else {
        ensure!(!update_only, "Original app is absent. Refresh stopped");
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
                        "-b",
                        BUNDLE,
                        "-a",
                        "CFBundleIdentifier",
                        "-a",
                        "CFBundleVersion",
                    ],
                ) => {
                    let app = if self.installed {
                        "<dict><key>CFBundleIdentifier</key><string>org.example.app</string><key>CFBundleVersion</key><string>1</string></dict>"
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
    }
    #[test]
    fn install_or_upgrade_without_uninstall() {
        for installed in [true, false] {
            let fake = Fake {
                installed,
                ..Fake::default()
            };
            transfer(&fake, ID, FILE, BUNDLE, false, None).unwrap();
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
