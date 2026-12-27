//! Rust core for offline inspection, development signing and device operations.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Seek},
};
use unicode_normalization::UnicodeNormalization;
use zip::ZipArchive;

// Only direct children of these top-level app directories are extensions.
const EXTENSION_DIRS: [&str; 2] = ["PlugIns", "Extensions"];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("Read error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid IPA: {0}")]
    Invalid(String),
    #[error("Invalid metadata at {0}: {1}")]
    Metadata(String, plist::Error),
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Info {
    #[serde(rename(deserialize = "CFBundleDisplayName"))]
    pub display_name: Option<String>,
    #[serde(rename(deserialize = "CFBundleName"))]
    pub name: Option<String>,
    #[serde(rename(deserialize = "CFBundleIdentifier"))]
    pub bundle_id: Option<String>,
    #[serde(rename(deserialize = "CFBundleShortVersionString"))]
    pub version: Option<String>,
    #[serde(rename(deserialize = "CFBundleVersion"))]
    pub build: Option<String>,
    #[serde(rename(deserialize = "MinimumOSVersion"))]
    pub minimum_os: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct Bundle {
    pub path: String,
    pub info: Info,
}
impl Bundle {
    pub fn label(&self) -> &str {
        self.info
            .display_name
            .as_deref()
            .or(self.info.name.as_deref())
            .unwrap_or(&self.path)
    }
}
#[derive(Debug, Serialize)]
pub struct Inventory {
    pub app: Bundle,
    pub extensions: Vec<Bundle>,
    pub nested_apps: Vec<Bundle>,
    pub frameworks: Vec<String>,
    pub libraries: Vec<String>,
    pub unknown: Vec<String>,
    pub warnings: Vec<String>,
}

const MAX_PLIST: u64 = 1024 * 1024;
// Binary plists can reference an object repeatedly. Bound expanded work
// and nesting before passing any ignored fields to recursive deserialization.
fn check_structure(data: &[u8], file: &str) -> Result<()> {
    use plist::stream::{Event, Reader};
    let mut depth = 0i32;
    let mut expanded = 0;
    for (index, event) in Reader::new(Cursor::new(data)).enumerate() {
        let event = event.map_err(|e| Error::Metadata(file.into(), e))?;
        if index == 0 && !matches!(event, Event::StartDictionary(_)) {
            return Err(Error::Invalid(format!("expected dictionary in {file}")));
        }
        match event {
            Event::StartDictionary(_) | Event::StartArray(_) => depth += 1,
            Event::EndCollection => depth -= 1,
            Event::String(s) => expanded += s.len(),
            Event::Data(d) => expanded += d.len(),
            _ => (),
        }
        if !(0..=64).contains(&depth) || index >= 100_000 || expanded > 4 * 1024 * 1024 {
            return Err(Error::Invalid(format!("plist complexity limit at {file}")));
        }
    }
    Ok(())
}

fn read_bundle<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    path: String,
    budget: &mut u64,
    warnings: &mut Vec<String>,
) -> Result<Bundle> {
    let file = format!("{path}/Info.plist");
    let mut info: Info = if let Some(index) = zip.index_for_name(&file) {
        let entry = zip.by_index(index)?;
        let size = entry.size();
        if size > MAX_PLIST || size > *budget || entry.compressed_size() > 2 * MAX_PLIST {
            return Err(Error::Invalid(format!("metadata exceeds limit at {file}")));
        }
        let mut data = Vec::new();
        entry.take(size + 1).read_to_end(&mut data)?;
        if data.len() as u64 != size {
            return Err(Error::Invalid(format!("metadata size mismatch at {file}")));
        }
        *budget -= size;
        check_structure(&data, &file)?;
        plist::from_reader(Cursor::new(data)).map_err(|e| Error::Metadata(file, e))?
    } else {
        warnings.push(format!("Missing {file}"));
        Info::default()
    };
    for field in [
        &mut info.display_name,
        &mut info.name,
        &mut info.bundle_id,
        &mut info.version,
        &mut info.build,
        &mut info.minimum_os,
    ] {
        if let Some(value) = field {
            if value.len() > 1024 || value.chars().any(char::is_control) {
                return Err(Error::Invalid(format!("invalid text in {path}")));
            }
            if value.trim().is_empty() {
                *field = None
            }
        }
    }
    if info.bundle_id.is_none() {
        warnings.push(format!("{path}: missing bundle ID"))
    }
    if info.display_name.is_none() && info.name.is_none() {
        warnings.push(format!("{path}: missing name"))
    }
    Ok(Bundle { path, info })
}

/// Inspect metadata without extracting or executing payload contents.
pub fn inspect<R: Read + Seek>(mut reader: R) -> Result<Inventory> {
    // Limit central directory memory before constructing the indexed reader.
    let mut directory = zip::unstable::read::ZipIterable::try_new(&mut reader, Default::default())?;
    if directory.len() > 50_000 {
        return Err(Error::Invalid("too many entries".into()));
    }
    let mut start = None;
    for item in directory.files()? {
        let offset = item?.central_header_start();
        if offset.saturating_sub(*start.get_or_insert(offset)) > 32 * 1024 * 1024 {
            return Err(Error::Invalid("central directory exceeds limit".into()));
        }
    }
    reader.rewind()?;
    let mut zip = ZipArchive::new(reader)?;
    if zip.len() > 50000 {
        return Err(Error::Invalid("too many entries".into()));
    }
    zip.validate_header_consistency()?;
    if zip.has_overlapping_entries()? {
        return Err(Error::Invalid("overlapping entries".into()));
    }
    let mut paths = BTreeMap::new();
    let mut roots = BTreeSet::new();
    let mut remaining = 8 * 1024 * 1024usize;
    for index in 0..zip.len() {
        let entry = zip.by_index_data(index)?;
        let name = entry.name()?;
        let path = name.strip_suffix('/').unwrap_or(&name);
        remaining = remaining
            .checked_sub(name.len())
            .ok_or_else(|| Error::Invalid("path budget exceeded".into()))?;
        if path.len() > 1024
            || path.contains(['\\', ':'])
            || path.chars().any(char::is_control)
            || entry.is_symlink()
            || entry.encrypted()
            || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            || path.split('/').count() > 48
        {
            return Err(Error::Invalid(format!(
                "unsafe or unsupported entry {name:?}"
            )));
        }
        let mut prefix = String::new();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if !prefix.is_empty() {
                prefix.push('/')
            }
            prefix.push_str(part);
            let dir = parts.peek().is_some() || entry.is_dir();
            let key = prefix.nfd().collect::<String>().to_lowercase();
            if let Some((old, is_dir)) = paths.get(&key) {
                if old != &prefix || *is_dir != dir {
                    return Err(Error::Invalid(format!("conflicting path {prefix}")));
                }
            } else {
                if paths.len() >= 75000 {
                    return Err(Error::Invalid("too many paths".into()));
                }
                paths.insert(key, (prefix.clone(), dir));
            }
            if dir
                && prefix.starts_with("Payload/")
                && prefix.matches('/').count() == 1
                && part.ends_with(".app")
            {
                roots.insert(prefix.clone());
            }
        }
    }
    if roots.len() != 1 {
        return Err(Error::Invalid(format!(
            "expected one Payload/*.app, found {}",
            roots.len()
        )));
    }
    let root = roots.pop_first().unwrap();
    let mut budget = 8 * MAX_PLIST;
    let mut warnings = vec![];
    let app = read_bundle(&mut zip, root.clone(), &mut budget, &mut warnings)?;
    let mut result = Inventory {
        app,
        extensions: vec![],
        nested_apps: vec![],
        frameworks: vec![],
        libraries: vec![],
        unknown: vec![],
        warnings,
    };
    let prefix = format!("{root}/");
    for (path, dir) in paths.into_values() {
        let Some(relative) = path.strip_prefix(&prefix) else {
            continue;
        };
        let (parent, leaf) = relative.rsplit_once('/').unwrap_or(("", relative));
        if dir
            && (leaf.ends_with(".app")
                || (EXTENSION_DIRS.contains(&parent) && leaf.ends_with(".appex")))
        {
            if result.extensions.len() + result.nested_apps.len() >= 256 {
                return Err(Error::Invalid("too many app components".into()));
            }
            let nested = leaf.ends_with(".app");
            let bundle = read_bundle(&mut zip, path, &mut budget, &mut result.warnings)?;
            if nested {
                result
                    .warnings
                    .push(format!("Unsupported nested app: {}", bundle.path));
                result.nested_apps.push(bundle)
            } else {
                result.extensions.push(bundle)
            }
        } else if dir && leaf.ends_with(".framework") {
            result.frameworks.push(path)
        } else if !dir && leaf.ends_with(".dylib") {
            result.libraries.push(path)
        } else if EXTENSION_DIRS.contains(&parent)
            || matches!(parent, "Frameworks" | "Watch" | "AppClips")
            || leaf.ends_with(".appex")
            || (dir && leaf.ends_with(".xpc"))
        {
            result.unknown.push(path)
        }
    }
    Ok(result)
}

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    MainOnly,
    SeparateProfiles,
}
#[derive(Debug, Serialize)]
pub struct Plan {
    pub mode: Mode,
    pub ids_requested: Vec<String>,
    pub new_registrations_min: u32,
    pub new_registrations_max: Option<usize>,
    pub remaining_capacity: Option<u32>,
    pub retained: Vec<String>,
    pub blockers: Vec<String>,
    pub profile_warning_paths: BTreeMap<usize, String>,
    pub warnings: Vec<String>,
}
pub fn plan(inv: &Inventory, mode: Mode) -> Plan {
    plan_selection(inv, mode, &[])
}

pub fn plan_selection(inv: &Inventory, mode: Mode, removed: &[String]) -> Plan {
    let mut warnings = inv
        .warnings
        .iter()
        .filter(|w| {
            !removed.iter().any(|p| {
                w.starts_with(&format!("{p}:")) || w.as_str() == format!("Missing {p}/Info.plist")
            })
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut profile_warning_paths = BTreeMap::new();
    let mut blockers = vec![];
    let mut ids = vec![];
    let mut complete = true;
    let mut retained = vec![];
    let mut all_ids = vec![];
    for b in std::iter::once(&inv.app).chain(&inv.extensions) {
        let extension = b.path != inv.app.path;
        if extension {
            if removed.contains(&b.path) {
                continue;
            }
            retained.push(b.path.clone());
        }
        let requested = !extension || mode == Mode::SeparateProfiles;
        all_ids.push(b.info.bundle_id.clone().unwrap_or_default());
        if let Err(reason) = portal::validate_bundle_ids(&all_ids) {
            let problem = format!("{} · {reason}", b.path);
            blockers.push(problem.clone());
            warnings.push(problem);
            if requested {
                complete = false;
            }
            // Keep checking independent children against the valid parent.
            if extension {
                all_ids.pop();
            }
        } else if requested {
            ids.push(all_ids.last().unwrap().clone());
        }
        if !requested {
            profile_warning_paths.insert(warnings.len(), b.path.clone());
            warnings.push(format!(
                "{} may have reduced functionality with the main profile",
                b.label()
            ));
        }
    }
    for path in &inv.unknown {
        warnings.push(format!("Unsupported component: {path}"));
    }
    if !inv.nested_apps.is_empty() || !inv.unknown.is_empty() {
        blockers.push("Unsupported nested app or component. Check App details.".into());
    }
    Plan {
        mode,
        blockers,
        retained,
        new_registrations_min: 0,
        new_registrations_max: complete.then_some(ids.len()),
        ids_requested: ids,
        remaining_capacity: None,
        profile_warning_paths,
        warnings,
    }
}
pub mod account;
mod certificate;
pub mod customize;
mod local_anisette;
pub mod mac_target;
mod macho;
mod package;
mod portal;
pub mod provision;
pub mod refresh;
pub mod sign;
pub mod usb;
pub mod workflow;
