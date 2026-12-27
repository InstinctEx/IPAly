use clap::{Parser, Subcommand, ValueEnum};
use ipaly::{Bundle, Mode, inspect, plan_selection};
use ipaly::{account, provision, refresh, sign, usb, workflow};
use std::{fs::File, io::BufReader, path::PathBuf, process::ExitCode, time::Instant};
#[derive(Parser)]
#[command(
    version,
    about = "Inspect, sign, export and install iOS development apps"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    #[arg(long, global = true)]
    json: bool,
}
#[derive(Subcommand)]
enum Command {
    /// Manage a direct developer session. Sign in through the desktop secure fields.
    Account {
        #[command(subcommand)]
        action: Account,
    },
    /// Check selected libraries in a disposable copy without signing or account access.
    CheckLibraries {
        ipa: PathBuf,
        #[arg(long = "library", required = true)]
        libraries: Vec<PathBuf>,
    },
    /// Capture selected library names and bytes for a later review.
    LibraryDigests {
        #[arg(required = true)]
        libraries: Vec<PathBuf>,
    },
    /// Enumerate connected USB devices without pairing.
    Devices,
    /// Check USB attachments without a trust handshake.
    DeviceIds,
    InstalledApps {
        id: String,
    },
    /// Review the exact development app and verify its owner without signing.
    PhoneReview {
        device: String,
        team: String,
        bundle: String,
    },
    /// Request pairing. Approve Trust on the selected phone.
    Pair {
        id: String,
    },
    /// Show valid Apple Development Keychain fingerprints.
    Identities,
    /// Allow Xcode to create or update one App ID, profiles, device and certificate.
    Provision {
        #[arg(long)]
        team: String,
        #[arg(long)]
        device: String,
        #[arg(long)]
        bundle_id: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        approve: bool,
    },
    /// Validate inputs and return the digest to confirm.
    Preflight(Prepare),
    /// Sign a copy and write a new IPA.
    Export {
        #[command(flatten)]
        inputs: Prepare,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        confirm: String,
    },
    /// Install on this Mac (--mac) or install or upgrade over USB.
    Install {
        #[command(flatten)]
        inputs: Prepare,
        #[arg(long)]
        confirm: String,
        #[arg(long)]
        remember: bool,
        /// Only upgrade the matching bundle at this reviewed build.
        #[arg(long, requires = "device")]
        update_from: Option<String>,
        /// Allow loss of incompatible shared storage on this manual update only.
        #[arg(long, requires = "update_from")]
        allow_login_reset: bool,
        /// Replace only the matching Mac wrapper from mac-review.
        #[arg(long, requires = "mac")]
        replace_mac: Option<String>,
    },
    /// List only recognized, signed wrappers under /Applications/iOS.
    MacApps,
    MacReview {
        name: String,
    },
    RefreshList {
        /// Include reviewed revisions and the count of unreadable entries.
        #[arg(long)]
        report: bool,
    },
    /// Upgrade an existing app from protected inputs.
    Refresh {
        key: String,
        #[arg(long)]
        revision: String,
        #[arg(long = "profile")]
        profiles: Vec<PathBuf>,
    },
    /// Delete local refresh data without touching the phone.
    Forget {
        key: String,
        #[arg(long)]
        revision: String,
    },
    /// Manage hourly refresh checks.
    Schedule {
        #[arg(value_parser=["enable","disable","status","repair","retry"])]
        action: String,
    },
    CheckDue,
    /// List components without extracting the archive.
    Inspect {
        ipa: PathBuf,
    },
    /// Preview candidate IDs without contacting Apple.
    Plan {
        ipa: PathBuf,
        #[arg(long)]
        snapshot: bool,
        #[arg(long = "remove-extension")]
        removed: Vec<String>,
        #[arg(long, value_enum, default_value = "main-only")]
        mode: Policy,
    },
}
#[derive(Subcommand)]
enum Account {
    /// List iOS development certificates with revocation review digests.
    Certificates {
        #[arg(long)]
        team: String,
    },
    /// List registered iOS bundle identifiers and remaining capacity.
    AppIds {
        #[arg(long)]
        team: String,
    },
    /// Revoke only the exact certificate in a fresh certificates review.
    RevokeCertificate {
        #[arg(long)]
        team: String,
        #[arg(long)]
        serial: String,
        #[arg(long)]
        confirm: String,
    },

    Login {
        /// Use the bundled provider or an explicitly selected HTTPS V3 URL.
        #[arg(long, default_value = "local")]
        provider: String,
    },
    /// Check authentication data without accessing an Apple Account.
    Diagnose {
        #[arg(long, default_value = "local")]
        provider: String,
        /// Check or prepare the app's local virtual identity while signed out.
        #[arg(long = "remember", visible_alias = "local")]
        local: bool,
        /// Clear the failed app-local virtual identity once, then check a new one.
        #[arg(long, requires = "local")]
        reset: bool,
    },
    Status {
        /// Check for a session without opening a Keychain approval dialog.
        #[arg(long)]
        quiet: bool,
    },
    Logout,
    Preview(Registration),
    /// Fetch profiles only if all registrations and a signing identity already exist.
    Resolve(Registration),
    Prepare {
        #[command(flatten)]
        request: Registration,
        #[arg(long)]
        confirm: String,
    },
}
#[derive(clap::Args)]
struct Registration {
    /// Fingerprints from plan --snapshot followed by library-digests.
    #[arg(long)]
    inspected: Vec<String>,
    #[command(flatten)]
    customization: ipaly::customize::Customization,
    #[arg(long, requires = "adapt")]
    provision_groups: bool,
    ipa: PathBuf,
    /// Use minimal capabilities while retaining original bundle IDs.
    #[arg(long)]
    adapt: bool,
    /// Bind an install review to the matching user app on this phone.
    #[arg(long, requires = "device")]
    for_install: bool,
    /// Target an existing team-suffixed install only. Never creates a new copy.
    #[arg(long, requires_all = ["for_install", "adapt"])]
    match_installed: bool,
    #[arg(long)]
    team: String,
    #[arg(long, required_unless_present = "mac", conflicts_with = "mac")]
    device: Option<String>,
    /// Prepare profiles for this Apple silicon Mac.
    #[arg(long)]
    mac: bool,
    #[arg(long, value_enum, default_value = "main-only")]
    mode: Policy,
    #[arg(long = "remove-extension")]
    removed: Vec<String>,
    #[arg(long = "library")]
    libraries: Vec<PathBuf>,
}
impl Registration {
    fn submit(self, approval: account::Request<'_>) -> anyhow::Result<()> {
        emit(account::request(
            &self.ipa,
            &self.team,
            self.device.as_deref(),
            account::RegistrationPolicy {
                inspected: self.inspected,
                customization: self.customization,
                provision_groups: self.provision_groups,
                separate: matches!(self.mode, Policy::SeparateProfiles),
                adapt: self.adapt,
                for_install: self.for_install,
                match_installed: self.match_installed,
            },
            &self.removed,
            &self.libraries,
            approval,
        )?)
    }
}
#[derive(Clone, ValueEnum)]
enum Policy {
    MainOnly,
    SeparateProfiles,
}

#[derive(clap::Args)]
struct Prepare {
    #[command(flatten)]
    customization: ipaly::customize::Customization,
    ipa: PathBuf,
    /// Use minimal capabilities with the reviewed development team.
    #[arg(long)]
    personal_team: Option<String>,
    /// Retain the identity of an existing team-suffixed app during an update.
    #[arg(long, requires_all = ["personal_team", "device"])]
    match_installed: bool,
    #[arg(long)]
    identity: String,
    #[arg(long, conflicts_with = "mac")]
    device: Option<String>,
    /// Validate the profile against this Apple silicon Mac for installation or export.
    #[arg(long, conflicts_with_all = ["device", "wifi_refresh", "auto_renew"])]
    mac: bool,
    #[arg(long = "profile", required = true)]
    profiles: Vec<PathBuf>,
    #[arg(long = "library")]
    libraries: Vec<PathBuf>,
    #[arg(long, value_enum, default_value = "main-only")]
    mode: Policy,
    #[arg(long)]
    remove_extensions: bool,
    /// Omit a specific .appex in PlugIns or Extensions using its exact path from inspect --json.
    #[arg(long = "remove-extension", conflicts_with = "remove_extensions")]
    remove_paths: Vec<String>,
    /// Allow saved refreshes to use this already-paired phone over Wi-Fi.
    #[arg(long)]
    wifi_refresh: bool,
    /// Use a saved developer session to renew profiles for existing registrations.
    #[arg(long, requires = "device")]
    auto_renew: bool,
}
impl Prepare {
    fn inputs(self) -> anyhow::Result<workflow::Inputs> {
        let p = self;
        Ok(workflow::Inputs {
            ipa: p.ipa,
            profiles: p.profiles,
            libraries: p.libraries,
            options: workflow::Options {
                customization: p.customization,
                identity: p.identity,
                original_id: p.personal_team.is_some() && !p.match_installed,
                personal_team: p.personal_team,
                device: if p.mac {
                    Some(ipaly::mac_target::provisioning_udid()?)
                } else {
                    p.device
                },
                wifi_refresh: p.wifi_refresh,
                auto_renew: p.auto_renew,
                separate: matches!(p.mode, Policy::SeparateProfiles),
                remove_extensions: p.remove_extensions,
                remove_paths: p.remove_paths,
            },
        })
    }
}
fn emit(data: impl serde::Serialize) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string(&data)?);
    Ok(())
}
fn show(kind: &str, b: &Bundle) {
    println!(
        "{kind:<21}{} ({})",
        b.label(),
        b.info.bundle_id.as_deref().unwrap_or("unknown")
    );
}
fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let (path, mode, snapshot, removed) = match cli.command {
        Command::LibraryDigests { libraries } => {
            return emit(workflow::library_digests(&libraries)?);
        }
        Command::CheckLibraries { ipa, libraries } => {
            return emit(workflow::check_libraries(&ipa, &libraries)?);
        }
        Command::Account { action } => {
            return match action {
                Account::Certificates { team } => emit(account::resources(
                    &team,
                    account::ResourceAction::Certificates,
                )?),
                Account::AppIds { team } => {
                    emit(account::resources(&team, account::ResourceAction::AppIds)?)
                }
                Account::RevokeCertificate {
                    team,
                    serial,
                    confirm,
                } => emit(account::resources(
                    &team,
                    account::ResourceAction::Revoke {
                        serial: &serial,
                        confirm: &confirm,
                    },
                )?),

                Account::Login { provider } => match account::login(&provider) {
                    Ok(value) => emit(value),
                    Err(error) => {
                        emit(account::login_failure(&error))?;
                        anyhow::bail!("Sign-in failed")
                    }
                },
                Account::Diagnose {
                    local,
                    reset,
                    provider,
                } => match account::diagnose(local, reset, &provider) {
                    Ok(value) => emit(value),
                    Err(error) => {
                        emit(account::login_failure(&error))?;
                        anyhow::bail!("Authentication diagnostic failed")
                    }
                },
                Account::Status { quiet } => emit(account::status(quiet)?),
                Account::Logout => account::logout(),
                Account::Preview(request) => request.submit(account::Request::Preview),
                Account::Resolve(request) => request.submit(account::Request::Resolve),
                Account::Prepare { request, confirm } => {
                    request.submit(account::Request::Approve(&confirm))
                }
            };
        }
        Command::PhoneReview {
            device,
            team,
            bundle,
        } => return emit(usb::phone_review(&device, &team, &bundle)?),
        Command::InstalledApps { id } => return emit(ipaly::usb::installed_apps(&id)?),
        Command::DeviceIds => return emit(usb::connected_ids()?),
        Command::Devices => return emit(usb::devices()?),
        Command::Identities => return emit(sign::identities()?),
        Command::Pair { id } => return usb::pair(&id),
        Command::Provision {
            team,
            device,
            bundle_id,
            output,
            approve,
        } => {
            anyhow::ensure!(
                approve,
                "Review team, device and App ID before approving Xcode account changes"
            );
            anyhow::ensure!(
                usb::devices()?.iter().any(|d| d.id == device),
                "Reconnect the selected phone"
            );
            return provision::provision(&team, &device, &bundle_id, &output);
        }
        Command::Preflight(p) => return emit(workflow::preflight(p.inputs()?)?),
        Command::Export {
            inputs,
            output,
            confirm,
        } => {
            anyhow::ensure!(
                !inputs.match_installed,
                "Export keeps the original bundle ID"
            );
            return emit(workflow::execute(
                inputs.inputs()?,
                &confirm,
                workflow::Destination::Export(&output),
                false,
            )?);
        }
        Command::Install {
            inputs,
            confirm,
            remember,
            update_from,
            allow_login_reset,
            replace_mac,
        } => {
            anyhow::ensure!(
                !inputs.match_installed || update_from.is_some(),
                "Matching an installed ID requires a reviewed update"
            );
            let destination = if inputs.mac {
                workflow::Destination::Mac(replace_mac.as_deref())
            } else {
                workflow::Destination::Phone(update_from.as_deref(), allow_login_reset)
            };
            return emit(workflow::execute(
                inputs.inputs()?,
                &confirm,
                destination,
                remember,
            )?);
        }
        Command::MacApps => return emit(ipaly::mac_target::wrappers()?),
        Command::MacReview { name } => return emit(ipaly::mac_target::review(&name)?),
        Command::RefreshList { report } => {
            let listing = refresh::list()?;
            if report {
                return emit(listing);
            }
            if listing.unreadable > 0 {
                eprintln!("{} unreadable saved app(s) skipped", listing.unreadable);
            }
            return emit(listing.items);
        }
        Command::Refresh {
            key,
            revision,
            profiles,
        } => return emit(refresh::refresh(&key, &revision, profiles)?),
        Command::Forget { key, revision } => return refresh::forget(&key, &revision),
        Command::Schedule { action } => {
            return emit(refresh::schedule(&action)?);
        }
        Command::CheckDue => return refresh::check_due(),
        Command::Inspect { ipa } => (ipa, None, false, vec![]),
        Command::Plan {
            ipa,
            mode,
            snapshot,
            removed,
        } => (
            ipa,
            Some(match mode {
                Policy::MainOnly => Mode::MainOnly,
                Policy::SeparateProfiles => Mode::SeparateProfiles,
            }),
            snapshot,
            removed,
        ),
    };
    let start = Instant::now();
    let (inv, ipa_digest) = if snapshot {
        let (inv, digest) = workflow::inspect_snapshot(&path)?;
        (inv, Some(digest))
    } else {
        (inspect(BufReader::new(File::open(path)?))?, None)
    };
    let elapsed = start.elapsed();
    anyhow::ensure!(
        removed
            .iter()
            .all(|p| inv.extensions.iter().any(|e| &e.path == p)),
        "Unknown extension selection"
    );
    let preview = mode.map(|m| plan_selection(&inv, m, &removed));
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"ipa_digest":ipa_digest,"inventory":inv,"plan":preview,"inspection_ms":elapsed.as_secs_f64()*1000.})
            )?
        );
        return Ok(());
    }
    show("App", &inv.app);
    let info = &inv.app.info;
    println!(
        "Version              {}\nBuild                {}\nMinimum OS           {}",
        info.version.as_deref().unwrap_or("unknown"),
        info.build.as_deref().unwrap_or("unknown"),
        info.minimum_os.as_deref().unwrap_or("unknown")
    );
    println!("Extensions           {}", inv.extensions.len());
    for b in &inv.extensions {
        show("  Extension", b)
    }
    for b in &inv.nested_apps {
        show("Nested app", b)
    }
    for (label, list) in [
        ("Frameworks", &inv.frameworks),
        ("Libraries", &inv.libraries),
        ("Unrecognized", &inv.unknown),
    ] {
        println!("{label:<21}{}", list.len());
        for item in list {
            println!("  {item}")
        }
    }
    let warnings = if let Some(p) = preview {
        println!(
            "Signing mode         {}",
            match p.mode {
                Mode::MainOnly => "Main bundle only",
                Mode::SeparateProfiles => "Separate profiles",
            }
        );
        println!(
            "IDs requested        {}",
            if p.ids_requested.is_empty() {
                "unknown".into()
            } else {
                p.ids_requested.join(", ")
            }
        );
        println!(
            "New registrations    {}, pending account lookup\nRemaining capacity   unknown",
            p.new_registrations_max
                .map_or("unknown".into(), |n| format!("0–{n}"))
        );
        p.warnings
    } else {
        inv.warnings
    };
    for w in warnings {
        println!("Warning              {w}")
    }
    println!("Inspection           {elapsed:.2?}");
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {}", format!("{e:#}").escape_debug());
            ExitCode::FAILURE
        }
    }
}
