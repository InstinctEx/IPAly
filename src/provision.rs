//! Optional, user-approved delegation to Xcode automatic signing.
//! No input project, app code, entitlements or scripts enter this build.
use crate::{sign, workflow};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn validate(team: &str, device: &str, bundle_id: &str) -> Result<()> {
    ensure!(
        team.len() == 10
            && team
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()),
        "Enter the ten-character Apple development team ID"
    );
    let hex = |s: &str| s.bytes().all(|c| c.is_ascii_hexdigit());
    ensure!(
        device.len() == 40 && hex(device)
            || device
                .split_once('-')
                .is_some_and(|(a, b)| a.len() == 8 && b.len() == 16 && hex(a) && hex(b)),
        "Select a physical iOS device UDID"
    );
    ensure!(
        bundle_id.len() <= 255
            && bundle_id.contains('.')
            && bundle_id.split('.').all(|label| !label.is_empty()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')),
        "Enter one exact reverse-domain bundle ID"
    );
    Ok(())
}

// The entire project is static. Validated team and ID are supplied to xcodebuild
// as separate build-setting arguments, never interpolated into source or XML.
const PROJECT: &str = r#"// !$*UTF8*$!
{
 archiveVersion = 1;
 classes = {};
 objectVersion = 56;
 objects = {
  A00000000000000000000001 = {
   isa = PBXProject;
   buildConfigurationList = A00000000000000000000002;
   compatibilityVersion = "Xcode 14.0";
   developmentRegion = en;
   knownRegions = (en, Base);
   mainGroup = A00000000000000000000003;
   productRefGroup = A00000000000000000000004;
   projectDirPath = "";
   projectRoot = "";
   targets = (A00000000000000000000005,);
  };
  A00000000000000000000002 = {
   isa = XCConfigurationList; buildConfigurations = (A00000000000000000000006,);
   defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug;
  };
  A00000000000000000000003 = {
   isa = PBXGroup; children = (A00000000000000000000007, A00000000000000000000004,);
   sourceTree = "<group>";
  };
  A00000000000000000000004 = {
   isa = PBXGroup; children = (A00000000000000000000008,);
   name = Products; sourceTree = "<group>";
  };
  A00000000000000000000005 = {
   isa = PBXNativeTarget;
   buildConfigurationList = A00000000000000000000009;
   buildPhases = (A0000000000000000000000A,);
   buildRules = (); dependencies = ();
   name = Probe; productName = Probe;
   productReference = A00000000000000000000008;
   productType = "com.apple.product-type.application";
  };
  A00000000000000000000006 = {
   isa = XCBuildConfiguration; name = Debug;
   buildSettings = { SDKROOT = iphoneos; IPHONEOS_DEPLOYMENT_TARGET = 16.0; };
  };
  A00000000000000000000007 = {
   isa = PBXFileReference; lastKnownFileType = sourcecode.c.c; path = main.c; sourceTree = "<group>";
  };
  A00000000000000000000008 = {
   isa = PBXFileReference; explicitFileType = wrapper.application;
   includeInIndex = 0; path = Probe.app; sourceTree = BUILT_PRODUCTS_DIR;
  };
  A00000000000000000000009 = {
   isa = XCConfigurationList; buildConfigurations = (A0000000000000000000000C,);
   defaultConfigurationIsVisible = 0; defaultConfigurationName = Debug;
  };
  A0000000000000000000000A = {
   isa = PBXSourcesBuildPhase; buildActionMask = 2147483647;
   files = (A0000000000000000000000B,); runOnlyForDeploymentPostprocessing = 0;
  };
  A0000000000000000000000B = {
   isa = PBXBuildFile; fileRef = A00000000000000000000007;
  };
  A0000000000000000000000C = {
   isa = XCBuildConfiguration; name = Debug;
   buildSettings = {
    CODE_SIGN_STYLE = Automatic;
    CODE_SIGN_IDENTITY = "Apple Development";
    GENERATE_INFOPLIST_FILE = YES;
    CURRENT_PROJECT_VERSION = 1;
    MARKETING_VERSION = 1.0;
    PRODUCT_NAME = Probe;
    SUPPORTED_PLATFORMS = iphoneos;
    TARGETED_DEVICE_FAMILY = 1;
   };
  };
 };
 rootObject = A00000000000000000000001;
}
"#;

const SCHEME: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Scheme version="1.7">
 <BuildAction parallelizeBuildables="NO" buildImplicitDependencies="NO">
  <BuildActionEntries>
   <BuildActionEntry buildForTesting="NO" buildForRunning="YES" buildForProfiling="NO" buildForArchiving="NO" buildForAnalyzing="NO">
    <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="A00000000000000000000005" BuildableName="Probe.app" BlueprintName="Probe" ReferencedContainer="container:Probe.xcodeproj"/>
   </BuildActionEntry>
  </BuildActionEntries>
 </BuildAction>
</Scheme>
"#;

fn generate(root: &Path) -> Result<()> {
    let project = root.join("Probe.xcodeproj");
    let schemes = project.join("xcshareddata/xcschemes");
    fs::create_dir_all(&schemes)?;
    fs::write(project.join("project.pbxproj"), PROJECT)?;
    fs::write(schemes.join("Probe.xcscheme"), SCHEME)?;
    fs::write(root.join("main.c"), "int main(void) { return 0; }\n")?;
    Ok(())
}

fn build_command(root: &Path, team: &str, device: &str, bundle_id: &str) -> Command {
    let mut cmd = Command::new("/usr/bin/xcodebuild");
    cmd.current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    for key in [
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "LANG",
        "__CF_USER_TEXT_ENCODING",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.args([
        "-project",
        "Probe.xcodeproj",
        "-scheme",
        "Probe",
        "-configuration",
        "Debug",
        "-sdk",
        "iphoneos",
        "-derivedDataPath",
        "Derived",
        "-destination",
    ])
    .arg(format!("platform=iOS,id={device}"))
    .args([
        "-destination-timeout",
        "30",
        "-allowProvisioningUpdates",
        "-allowProvisioningDeviceRegistration",
    ])
    .arg(format!("DEVELOPMENT_TEAM={team}"))
    .arg(format!("PRODUCT_BUNDLE_IDENTIFIER={bundle_id}"))
    .args(["-quiet", "build"]);
    cmd
}

fn verify(app: &Path, team: &str, device: &str, bundle_id: &str) -> Result<PathBuf> {
    let info: plist::Dictionary = plist::from_file(app.join("Info.plist"))?;
    ensure!(
        info.get("CFBundleIdentifier")
            .and_then(plist::Value::as_string)
            == Some(bundle_id),
        "Xcode built a different bundle identifier"
    );
    let profile = app.join("embedded.mobileprovision");
    ensure!(
        profile.is_file(),
        "Xcode did not embed a provisioning profile"
    );
    let valid = sign::identities()?.into_iter().any(|id| {
        sign::preview(
            app,
            &id,
            std::slice::from_ref(&profile),
            Some(device),
            sign::Signing {
                source_id: None,
                debug: false,
                separate: false,
                personal_team: None,
                previous: None,
            },
        )
        .is_ok_and(|s| s.team == team)
    });
    ensure!(
        valid,
        "No matching development identity, team and device found in the generated profile. Check signing in Xcode"
    );
    Ok(profile)
}

/// Call only after explicit approval of the team, device, bundle ID and
/// possible account changes. A failed build may already have registered IDs.
pub fn provision(team: &str, device: &str, bundle_id: &str, output: &Path) -> Result<()> {
    validate(team, device, bundle_id)?;
    ensure!(
        output.extension().is_some_and(|e| e == "mobileprovision"),
        "Select a new .mobileprovision file"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(
        parent.is_dir() && !output.try_exists()? && !output.is_symlink(),
        "Choose a new profile in an existing folder"
    );
    tempfile::NamedTempFile::new_in(parent).context("Cannot write to the profile destination")?;
    let selected = Command::new("/usr/bin/xcode-select").arg("-p").output()?;
    ensure!(
        selected.status.success()
            && Path::new(String::from_utf8(selected.stdout)?.trim())
                .join("Platforms/iPhoneOS.platform")
                .is_dir(),
        "Install full Xcode, select its command line tools in Xcode Settings → Locations and sign in under Accounts"
    );
    let temp = tempfile::tempdir()?;
    generate(temp.path())?;
    let result = build_command(temp.path(), team, device, bundle_id)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    ensure!(
        result.success(),
        "Xcode provisioning failed. Check sign-in, team, bundle ID availability, device trust and quotas in Xcode. Account changes may already have occurred. Review before retrying"
    );
    let app = temp
        .path()
        .join("Derived/Build/Products/Debug-iphoneos/Probe.app");
    let profile = verify(&app, team, device, bundle_id)?;
    workflow::publish(&profile, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    const TEAM: &str = "ABCD123456";
    const PHONE: &str = "00008101-001234567890ABCD";
    #[test]
    fn restrict_inputs() {
        assert!(validate(TEAM, PHONE, "org.example.App-1").is_ok());
        assert!(validate(TEAM, "generic/platform=iOS", "org.example").is_err());
        assert!(validate("$(BADTEAM)", PHONE, "org.example").is_err());
        for id in [
            "*",
            "org.*",
            "abc..def",
            "org.$(TARGET_NAME)",
            "org.example\nOTHER=1",
            "org.example;run",
        ] {
            assert!(validate(TEAM, PHONE, id).is_err())
        }
    }
    #[test]
    fn fixed_project_and_build_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        generate(dir.path())?;
        let project = dir.path().join("Probe.xcodeproj/project.pbxproj");
        assert!(
            Command::new("/usr/bin/plutil")
                .arg("-lint")
                .arg(&project)
                .status()?
                .success()
        );
        assert!(
            Command::new("/usr/bin/xmllint")
                .arg("--noout")
                .arg(
                    dir.path()
                        .join("Probe.xcodeproj/xcshareddata/xcschemes/Probe.xcscheme")
                )
                .status()?
                .success()
        );
        let build = build_command(dir.path(), TEAM, PHONE, "org.example.App");
        let args = build
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(args.last(), Some(&"build"));
        assert_eq!(
            args.iter()
                .filter(|a| a.starts_with("PRODUCT_BUNDLE_IDENTIFIER="))
                .collect::<Vec<_>>(),
            [&"PRODUCT_BUNDLE_IDENTIFIER=org.example.App"]
        );
        assert!(args.contains(&"platform=iOS,id=00008101-001234567890ABCD"));
        Ok(())
    }
}
