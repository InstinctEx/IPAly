use crate::{EXTENSION_DIRS, Inventory, inspect, macho};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

// Only call on the immutable private snapshot inspected here.
pub fn unpack(ipa: &Path, root: &Path, remove: bool) -> Result<Inventory> {
    let file = BufReader::new(File::open(ipa)?);
    let inv = inspect(file)?;
    ensure!(
        inv.nested_apps.is_empty() && inv.unknown.is_empty(),
        "Unsupported nested app or unrecognized component. Review the inventory."
    );
    let prefix = format!("{}/", inv.app.path);
    let mut archive = ZipArchive::new(BufReader::new(File::open(ipa)?))?;
    let mut budget = 4u64 << 30;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let name = entry.name()?;
        let Some(relative) = name.strip_prefix(&prefix) else {
            continue;
        };
        if relative.is_empty()
            || (remove
                && EXTENSION_DIRS
                    .iter()
                    .any(|dir| Path::new(relative).starts_with(dir)))
        {
            continue;
        }
        let path = root.join(name.as_ref());
        if entry.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        let size = entry.size();
        ensure!(
            size <= budget && size <= 2u64 << 30,
            "Payload exceeds preparation limits"
        );
        budget -= size;
        fs::create_dir_all(path.parent().context("Missing parent")?)?;
        let mut out = File::create_new(path)?;
        let executable = entry.unix_mode().unwrap_or_default() & 0o111 != 0;
        ensure!(
            io::copy(&mut entry.take(size + 1), &mut out)? == size,
            "Invalid payload size"
        );
        out.set_permissions(fs::Permissions::from_mode(if executable {
            0o755
        } else {
            0o644
        }))?;
    }
    Ok(inv)
}

pub fn omit(root: &Path, inv: &mut Inventory, all: bool, paths: &[String]) -> Result<Vec<String>> {
    ensure!(
        !all || paths.is_empty(),
        "Choose all or selected extensions"
    );
    if all {
        return Ok(inv
            .extensions
            .iter()
            .map(|b| b.label().to_owned())
            .collect());
    }
    let mut removed = vec![];
    for requested in paths {
        let index = inv
            .extensions
            .iter()
            .position(|b| &b.path == requested)
            .context("Extension selection changed. Inspect the IPA again")?;
        let ext = inv.extensions.remove(index);
        fs::remove_dir_all(root.join(&ext.path))?;
        for entries in [&mut inv.frameworks, &mut inv.libraries] {
            entries.retain(|p| !Path::new(p).starts_with(&ext.path));
        }
        removed.push(ext.label().to_owned());
    }
    Ok(removed)
}

pub(crate) fn team_bundle_id(source: &str, team: &str) -> String {
    if source
        .rsplit_once('.')
        .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(team))
    {
        source.to_owned()
    } else {
        format!("{source}.{team}")
    }
}

/// Rewrite only the private staging tree. Keep extension suffixes and derive
/// one stable, separate namespace per source app and development team.
pub(crate) fn personal_copy(root: &Path, inv: &mut Inventory, team: &str) -> Result<()> {
    ensure!(
        team.len() == 10 && team.bytes().all(|c| c.is_ascii_alphanumeric()),
        "Invalid development team"
    );
    let source = inv
        .app
        .info
        .bundle_id
        .clone()
        .context("Missing main bundle ID")?;
    // Check every child even when only the host is sent to Apple.
    let mut ids = crate::account::ids(inv, true)?;
    crate::portal::validate_bundle_ids(&ids)?;
    let base = team_bundle_id(&source, team);
    let prefix = format!("{source}.");
    ids.clear();
    for bundle in std::iter::once(&mut inv.app).chain(inv.extensions.iter_mut()) {
        let old = bundle
            .info
            .bundle_id
            .as_deref()
            .context("Missing bundle ID")?;
        let new = if old == source {
            base.clone()
        } else {
            let suffix = old
                .strip_prefix(&prefix)
                .context("Extension outside the app namespace")?;
            format!("{base}.{suffix}")
        };
        let path = root.join(&bundle.path).join("Info.plist");
        let mut info: plist::Dictionary = plist::from_file(&path)?;
        ensure!(
            info.get("CFBundleIdentifier")
                .and_then(plist::Value::as_string)
                == Some(old),
            "Bundle identifier changed"
        );
        info.insert("CFBundleIdentifier".into(), new.clone().into());
        plist::to_file_binary(&path, &info)?;
        ids.push(new.clone());
        bundle.info.bundle_id = Some(new);
    }
    crate::portal::validate_bundle_ids(&ids)
}

fn executable(bundle: &Path, kind: u32) -> Result<(PathBuf, macho::Image)> {
    let file = bundle.join("Info.plist");
    ensure!(
        file.metadata()?.len() <= 1024 * 1024,
        "Oversized bundle metadata"
    );
    let bytes = fs::read(file)?;
    crate::check_structure(&bytes, "Info.plist")?;
    let dict: plist::Dictionary = plist::from_bytes(&bytes)?;
    let name = dict
        .get("CFBundleExecutable")
        .and_then(plist::Value::as_string)
        .context("Missing CFBundleExecutable")?;
    ensure!(
        !name.contains(['/', ':', '\\']) && !matches!(name, "" | "." | ".."),
        "Invalid executable name"
    );
    let binary = bundle.join(name);
    let image = macho::read(&binary, kind)?;
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))?;
    Ok((binary, image))
}

pub fn validate(
    root: &Path,
    inv: &Inventory,
    remove: bool,
    libraries: &[PathBuf],
) -> Result<Vec<String>> {
    let app = root.join(&inv.app.path);
    let (binary, main) = executable(&app, 2)?;
    let mut additions = Vec::new();
    if !remove {
        for ext in &inv.extensions {
            executable(&root.join(&ext.path), 2)?;
        }
    }
    for path in inv.frameworks.iter().chain(&inv.libraries) {
        let file = root.join(path);
        if remove
            && EXTENSION_DIRS
                .iter()
                .any(|dir| file.starts_with(app.join(dir)))
        {
            continue;
        }
        if file.is_dir() {
            executable(&file, 6)?;
        } else {
            macho::read(&file, 6)?;
        }
    }
    let frameworks = app.join("Frameworks");
    let mut actions = Vec::new();
    let mut targets = std::collections::BTreeSet::new();
    let mut selected = Vec::new();
    for lib in libraries {
        let file_name = lib
            .file_name()
            .and_then(|s| s.to_str())
            .context("Invalid library name")?;
        let image = macho::read(lib, 6)?;
        let install = image.id.as_deref().context("Library has no install name")?;
        let name = install
            .strip_prefix("@rpath/")
            .context("Expected an @rpath library install name")?;
        for component in [file_name, name] {
            ensure!(
                component.len() <= 255
                    && component.len() > 6
                    && component.ends_with(".dylib")
                    && component
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                "Use a simple .dylib filename and install name"
            );
        }
        ensure!(
            targets.insert(name.to_ascii_lowercase()),
            "Multiple selected libraries target {name}. Choose only one."
        );
        let direct = format!("@executable_path/Frameworks/{name}");
        let local = format!("@loader_path/Frameworks/{name}");
        let linked = main
            .dependencies
            .iter()
            .any(|d| d == &direct || d == &local || (d == install && main.frameworks));
        if !linked {
            ensure!(
                !main.dependencies.iter().any(|d| d == install),
                "Existing {install} reference has no Frameworks runpath"
            );
            additions.push(direct);
        }
        let dest = frameworks.join(name);
        let exists = dest.try_exists()?;
        if exists {
            let relative = format!("{}/Frameworks/{name}", inv.app.path);
            ensure!(
                inv.libraries.contains(&relative)
                    && dest.symlink_metadata()?.is_file()
                    && macho::read(&dest, 6)?.id == image.id,
                "Conflicting library {name}. The embedded file was left unchanged."
            );
        }
        let action = if exists {
            "Replace in copy"
        } else if linked {
            "Add linked library"
        } else {
            "Link at launch"
        };
        actions.push(if file_name == name {
            format!("{action} · {name}")
        } else {
            format!("{action} · {file_name} → {name}")
        });
        selected.push((lib, dest, image.dependencies, exists));
    }
    // Resolve against the whole selection so file-picker order doesn't matter.
    for (_, _, deps, _) in &selected {
        for dep in deps {
            ensure!(
                !dep.split('/').any(|p| p == "..")
                    && (dep.starts_with("/usr/lib/")
                        || dep.starts_with("/System/Library/Frameworks/")
                        || dep
                            .strip_prefix("@rpath/")
                            .is_some_and(|p| !p.starts_with('/')
                                && (frameworks.join(p).is_file()
                                    || selected
                                        .iter()
                                        .any(|(_, path, _, _)| *path == frameworks.join(p))))),
                "Unresolved library dependency {dep}"
            );
        }
    }
    for (lib, dest, _, exists) in selected {
        fs::create_dir_all(&frameworks)?;
        let mut out = tempfile::NamedTempFile::new_in(&frameworks)?;
        io::copy(&mut File::open(lib)?, &mut out)?;
        out.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
        if exists {
            out.persist(dest)
                .context("Cannot replace the staged library")?;
        } else {
            out.persist_noclobber(dest)
                .context("Library name conflict")?;
        }
    }
    if !additions.is_empty() {
        macho::link_staged_libraries(&binary, &main, &additions)?;
    }
    Ok(actions)
}

pub fn pack(root: &Path, ipa: &Path) -> Result<()> {
    let mut zip = ZipWriter::new(File::create_new(ipa)?);
    for item in walkdir::WalkDir::new(root.join("Payload")).sort_by_file_name() {
        let item = item?;
        ensure!(
            !item.file_type().is_symlink(),
            "Unexpected symlink in prepared bundle"
        );
        let path = item.path();
        let name = path
            .strip_prefix(root)?
            .to_str()
            .context("Invalid filename")?;
        if item.file_type().is_dir() {
            zip.add_directory(
                format!("{name}/"),
                SimpleFileOptions::default().unix_permissions(0o755),
            )?;
        } else {
            let mode = path.metadata()?.permissions().mode() & 0o777;
            zip.start_file(name, SimpleFileOptions::default().unix_permissions(mode))?;
            io::copy(&mut File::open(path)?, &mut zip)?;
        }
    }
    zip.finish()?.sync_all()?;
    inspect(BufReader::new(File::open(ipa)?))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn binary(kind: u32) -> Vec<u8> {
        let mut body = vec![0x32u32, 24, 2, 0, 0, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let mut count = 1;
        let mut add = |cmd: u32, name: &str| {
            let offset = if cmd == 0x8000001c { 12 } else { 24 };
            let len = (offset + name.len() + 1).next_multiple_of(8);
            let start = body.len();
            body.extend(
                [cmd, len as u32, offset as u32]
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            );
            body.resize(start + offset, 0);
            body.extend(name.as_bytes());
            body.resize(start + len, 0);
            count += 1;
        };
        if kind == 2 {
            add(0x8000001c, "@executable_path/Frameworks");
            add(0x80000018, "@rpath/Example.dylib")
        } else {
            add(0xd, "@rpath/Example.dylib");
            add(0xc, "/usr/lib/libSystem.B.dylib")
        }
        [
            0xfeedfacfu32,
            0x0100000c,
            0,
            kind,
            count,
            body.len() as u32,
            0,
            0,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .chain(body)
        .collect()
    }
    #[test]
    fn library_install_name_replaces_only_a_matching_embedded_library() -> Result<()> {
        let src = tempfile::tempdir()?;
        let tmp = tempfile::tempdir()?;
        let app = src.path().join("Payload/App.app");
        let slot = app.join("Frameworks/Example.dylib");
        fs::create_dir_all(slot.parent().unwrap())?;
        let mut info = plist::Dictionary::new();
        info.insert("CFBundleExecutable".into(), "Example".into());
        info.insert("CFBundleIdentifier".into(), "org.example.app".into());
        plist::to_file_binary(app.join("Info.plist"), &info)?;
        fs::write(app.join("Example"), binary(2))?;
        fs::write(&slot, binary(6))?;
        let ipa = src.path().join("original.ipa");
        pack(src.path(), &ipa)?;
        let inv = unpack(&ipa, tmp.path(), false)?;
        let selected = src.path().join("Renamed.dylib");
        let mut newer = binary(6);
        newer.extend_from_slice(b"version two");
        fs::write(&selected, &newer)?;
        assert!(
            validate(
                tmp.path(),
                &inv,
                false,
                &[selected.clone(), selected.clone()]
            )
            .is_err()
        );
        let actions = validate(tmp.path(), &inv, false, &[selected])?;
        assert!(actions[0].starts_with("Replace in copy"));
        let dest = tmp.path().join(&inv.app.path);
        assert_eq!(fs::read(dest.join("Frameworks/Example.dylib"))?, newer);
        assert_eq!(fs::read(dest.join("Example"))?, binary(2));
        assert_eq!(fs::read(slot)?, binary(6));
        Ok(())
    }

    #[test]
    fn package_roundtrip_with_linked_library_and_removed_extensions() -> Result<()> {
        let src = tempfile::tempdir()?;
        let tmp = tempfile::tempdir()?;
        for part in ["", "PlugIns/Share.appex", "Extensions/Widget.appex"] {
            let dir = src.path().join("Payload/App.app").join(part);
            fs::create_dir_all(&dir)?;
            let mut info = plist::Dictionary::new();
            info.insert("CFBundleExecutable".into(), "Example".into());
            info.insert("CFBundleIdentifier".into(), "org.example.app".into());
            plist::to_file_binary(dir.join("Info.plist"), &info)?;
            fs::write(dir.join("Example"), binary(2))?;
        }
        let embedded = src
            .path()
            .join("Payload/App.app/Extensions/Widget.appex/Frameworks");
        fs::create_dir_all(&embedded)?;
        fs::write(embedded.join("Widget.dylib"), binary(6))?;
        let ipa = src.path().join("original.ipa");
        pack(src.path(), &ipa)?;
        let before = fs::read(&ipa)?;
        let partial = tempfile::tempdir()?;
        let mut subset = unpack(&ipa, partial.path(), false)?;
        assert!(omit(partial.path(), &mut subset, false, &["../outside".into()]).is_err());
        omit(
            partial.path(),
            &mut subset,
            false,
            &["Payload/App.app/Extensions/Widget.appex".into()],
        )?;
        assert_eq!(subset.extensions.len(), 1);
        assert!(subset.libraries.is_empty());
        validate(partial.path(), &subset, false, &[])?;
        assert!(
            partial
                .path()
                .join("Payload/App.app/PlugIns/Share.appex")
                .is_dir()
        );
        assert!(
            !partial
                .path()
                .join("Payload/App.app/Extensions/Widget.appex")
                .exists()
        );
        let inv = unpack(&ipa, tmp.path(), true)?;
        assert_eq!(inv.extensions.len(), 2);
        let library = src.path().join("Example.dylib");
        fs::write(&library, binary(6))?;
        validate(tmp.path(), &inv, true, std::slice::from_ref(&library))?;
        assert!(validate(tmp.path(), &inv, true, &[library]).is_err());
        let out = tmp.path().join("prepared.ipa");
        pack(tmp.path(), &out)?;
        let result = inspect(File::open(&out)?)?;
        assert!(result.extensions.is_empty());
        assert_eq!(
            result.libraries,
            ["Payload/App.app/Frameworks/Example.dylib"]
        );
        assert_eq!(fs::read(&ipa)?, before);
        Ok(())
    }
}
