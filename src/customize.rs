//! Per-install overrides only affect the private working copy.
use crate::Inventory;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::Args)]
pub struct Customization {
    /// Append a separate namespace to the host and all its extensions.
    #[arg(long = "bundle-suffix", conflicts_with = "match_installed")]
    pub suffix: Option<String>,
    /// Override the main bundle's display name.
    #[arg(long)]
    pub display_name: Option<String>,
    /// Request debugger attachment when the development profile permits it.
    #[arg(long = "allow-debugging")]
    pub debug: bool,
}
impl Customization {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn bind(&self, digest: String) -> Result<String> {
        if self.is_default() {
            return Ok(digest);
        }
        crate::workflow::hash_json(&(digest, self))
    }
}
pub(crate) fn apply(root: &Path, inv: &mut Inventory, options: &Customization) -> Result<()> {
    if options.suffix.is_none() && options.display_name.is_none() {
        return Ok(());
    }
    let ids = crate::account::ids(inv, true)?;
    crate::portal::validate_bundle_ids(&ids)?;
    let base = &ids[0];
    let mut next = ids.clone();
    if let Some(suffix) = &options.suffix {
        ensure!(
            !suffix.is_empty()
                && suffix.len() <= 63
                && suffix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "Use 1–63 letters, digits or hyphens for the bundle suffix"
        );
        for (new, old) in next.iter_mut().zip(&ids) {
            *new = format!("{base}.{suffix}{}", &old[base.len()..]);
        }
        crate::portal::validate_bundle_ids(&next)?;
        ensure!(
            !next
                .iter()
                .any(|id| ids.iter().any(|old| old.eq_ignore_ascii_case(id))),
            "Choose a suffix distinct from existing extension IDs"
        );
    }
    if let Some(label) = &options.display_name {
        ensure!(
            !label.trim().is_empty()
                && label.chars().count() <= 64
                && !label.chars().any(|c| c.is_control()
                    || matches!(c,'/'|'\\'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
            "Use a display name of 1–64 characters without path separators or control characters"
        );
    }
    for (index, bundle) in std::iter::once(&mut inv.app)
        .chain(inv.extensions.iter_mut())
        .enumerate()
    {
        let old = bundle
            .info
            .bundle_id
            .as_ref()
            .context("Missing bundle ID")?;
        let pos = ids
            .iter()
            .position(|v| v == old)
            .context("Bundle changed")?;
        if index > 0 && next[pos] == *old {
            continue;
        }
        let path = root.join(&bundle.path).join("Info.plist");
        let mut info: plist::Dictionary = plist::from_file(&path)?;
        ensure!(
            info.get("CFBundleIdentifier")
                .and_then(plist::Value::as_string)
                == Some(old),
            "Bundle identifier changed"
        );
        info.insert("CFBundleIdentifier".into(), next[pos].clone().into());
        bundle.info.bundle_id = Some(next[pos].clone());
        if index == 0
            && let Some(label) = &options.display_name
        {
            info.insert("CFBundleDisplayName".into(), label.clone().into());
            bundle.info.display_name = Some(label.clone());
        }
        plist::to_file_binary(&path, &info)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overrides_are_scoped_and_digest_bound() -> Result<()> {
        use crate::{Bundle, Info};
        let tmp = tempfile::tempdir()?;
        let make = |path: &str, id: &str| -> Result<Bundle> {
            std::fs::create_dir_all(tmp.path().join(path))?;
            let mut d = plist::Dictionary::new();
            d.insert("CFBundleIdentifier".into(), id.into());
            plist::to_file_xml(tmp.path().join(path).join("Info.plist"), &d)?;
            Ok(Bundle {
                path: path.into(),
                info: Info {
                    bundle_id: Some(id.into()),
                    ..Default::default()
                },
            })
        };
        let mut inv = Inventory {
            app: make("A.app", "org.example")?,
            extensions: vec![make("A.app/PlugIns/Share.appex", "org.example.share")?],
            nested_apps: vec![],
            frameworks: vec![],
            libraries: vec![],
            unknown: vec![],
            warnings: vec![],
        };
        let mut c = Customization::default();
        assert_eq!(c.bind("saved".into())?, "saved");
        for bad in ["share", "", "../", "a.b"] {
            c.suffix = Some(bad.into());
            assert!(apply(tmp.path(), &mut inv, &c).is_err());
        }
        c.suffix = Some("work".into());
        c.display_name = Some("Sample Work".into());
        apply(tmp.path(), &mut inv, &c)?;
        assert_eq!(
            inv.extensions[0].info.bundle_id.as_deref(),
            Some("org.example.work.share")
        );
        let info: plist::Dictionary = plist::from_file(tmp.path().join("A.app/Info.plist"))?;
        assert_eq!(info["CFBundleDisplayName"].as_string(), Some("Sample Work"));
        let digest = c.bind("saved".into())?;
        c.debug = true;
        assert_ne!(digest, c.bind("saved".into())?);
        Ok(())
    }
}
