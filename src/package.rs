use crate::{Inventory, inspect, macho};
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
        if relative.is_empty() || (remove && relative.starts_with("PlugIns/")) {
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

fn executable(bundle: &Path, kind: u32) -> Result<macho::Image> {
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
    fs::set_permissions(binary, fs::Permissions::from_mode(0o755))?;
    Ok(image)
}

pub fn validate(root: &Path, inv: &Inventory, remove: bool, libraries: &[PathBuf]) -> Result<()> {
    let app = root.join(&inv.app.path);
    let main = executable(&app, 2)?;
    if !remove {
        for ext in &inv.extensions {
            executable(&root.join(&ext.path), 2)?;
        }
    }
    for path in inv.frameworks.iter().chain(&inv.libraries) {
        let file = root.join(path);
        if remove && file.starts_with(app.join("PlugIns")) {
            continue;
        }
        if file.is_dir() {
            executable(&file, 6)?;
        } else {
            macho::read(&file, 6)?;
        }
    }
    let frameworks = app.join("Frameworks");
    for lib in libraries {
        let name = lib
            .file_name()
            .and_then(|s| s.to_str())
            .context("Invalid library name")?;
        ensure!(
            name.ends_with(".dylib")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "Use a simple .dylib filename"
        );
        let install_name = format!("@rpath/{name}");
        let image = macho::read(lib, 6)?;
        ensure!(
            main.frameworks && main.dependencies.contains(&install_name),
            "Link {install_name} in your app target and add @executable_path/Frameworks to runpaths before building"
        );
        ensure!(
            image.id.as_deref() == Some(&install_name),
            "Library install name must be {install_name}"
        );
        for dep in image.dependencies {
            ensure!(
                !dep.split('/').any(|p| p == "..")
                    && (dep.starts_with("/usr/lib/")
                        || dep.starts_with("/System/Library/Frameworks/")
                        || dep
                            .strip_prefix("@rpath/")
                            .is_some_and(|p| !p.starts_with('/') && frameworks.join(p).is_file())),
                "Unresolved library dependency {dep}"
            );
        }
        fs::create_dir_all(&frameworks)?;
        let mut out = File::create_new(frameworks.join(name)).context("Library name conflict")?;
        io::copy(&mut File::open(lib)?, &mut out)?;
        out.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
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
    fn package_roundtrip_with_linked_library_and_removed_extensions() -> Result<()> {
        let src = tempfile::tempdir()?;
        let tmp = tempfile::tempdir()?;
        for part in ["", "PlugIns/Share.appex", "PlugIns/Widget.appex"] {
            let dir = src.path().join("Payload/App.app").join(part);
            fs::create_dir_all(&dir)?;
            let mut info = plist::Dictionary::new();
            info.insert("CFBundleExecutable".into(), "Example".into());
            info.insert("CFBundleIdentifier".into(), "org.example.app".into());
            plist::to_file_binary(dir.join("Info.plist"), &info)?;
            fs::write(dir.join("Example"), binary(2))?;
        }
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
            &["Payload/App.app/PlugIns/Widget.appex".into()],
        )?;
        assert_eq!(subset.extensions.len(), 1);
        assert!(
            partial
                .path()
                .join("Payload/App.app/PlugIns/Share.appex")
                .is_dir()
        );
        assert!(
            !partial
                .path()
                .join("Payload/App.app/PlugIns/Widget.appex")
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
