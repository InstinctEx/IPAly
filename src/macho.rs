//! Restrict preparation to unencrypted arm64 device builds.
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

fn word(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(offset..offset + 4)
            .context("Truncated Mach-O")?
            .try_into()?,
    ))
}

struct NameField {
    offset: u64,
    length: usize,
    dependency: Option<usize>,
}

#[derive(Default)]
pub(crate) struct Image {
    pub dependencies: Vec<String>,
    pub id: Option<String>,
    pub frameworks: bool,
    names: Vec<NameField>,
    arm64_range: Option<(u64, u64)>,
    command_count: u32,
    command_bytes: usize,
    first_section: Option<usize>,
}
pub(crate) fn read(path: &Path, kind: u32) -> Result<Image> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    read_image(&mut file, len, kind).with_context(|| {
        format!(
            "Unsupported executable {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    })
}
// Read both 32- and 64-bit fat tables, using their big-endian encoding.
// Validate every slice, even those discarded from a staged executable.
fn read_image(file: &mut (impl Read + Seek), len: u64, kind: u32) -> Result<Image> {
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    let stride = match u32::from_be_bytes(header[..4].try_into()?) {
        0xcafebabe => 20,
        0xcafebabf => 32,
        _ => {
            file.rewind()?;
            return parse(file, kind, None);
        }
    };
    let count = u32::from_be_bytes(header[4..].try_into()?) as usize;
    ensure!(
        (1..=4).contains(&count),
        "Expected iOS device slices including arm64"
    );
    let mut table = vec![0; stride * count];
    file.read_exact(&mut table)?;
    let mut ranges = Vec::new();
    let mut architectures = std::collections::BTreeSet::new();
    let mut main = None;
    let mut other = None;
    for entry in table.chunks_exact(stride) {
        let field = |i| word(entry, i).map(u32::swap_bytes);
        let cpu = field(0)?;
        let subtype = field(4)?;
        let arch = (cpu, subtype & 0x00ff_ffff);
        ensure!(
            matches!(arch, (0x0100000c, 0 | 2)) || (kind == 2 && matches!(arch, (12, 9 | 11))),
            "Expected arm64, arm64e or legacy iPhone device slices"
        );
        ensure!(architectures.insert(arch), "Duplicate Mach-O architecture");
        let (offset, size, align) = if stride == 20 {
            (u64::from(field(8)?), u64::from(field(12)?), field(16)?)
        } else {
            ensure!(field(28)? == 0, "Invalid 64-bit architecture record");
            (
                u64::from_be_bytes(entry[8..16].try_into()?),
                u64::from_be_bytes(entry[16..24].try_into()?),
                field(24)?,
            )
        };
        let end = offset
            .checked_add(size)
            .context("Mach-O slice size overflow")?;
        ensure!(
            offset >= 8 + table.len() as u64
                && size >= 32
                && end <= len
                && align < 32
                && offset.is_multiple_of(1u64 << align),
            "Invalid Mach-O slice bounds"
        );
        ensure!(
            ranges
                .iter()
                .all(|&(start, stop)| offset >= stop || end <= start),
            "Overlapping Mach-O slices"
        );
        ranges.push((offset, end));
        file.seek(SeekFrom::Start(offset))?;
        let mut slice = parse(file.take(size), kind, Some((cpu, subtype)))?;
        for field in &mut slice.names {
            field.offset += offset;
        }
        match arch {
            (0x0100000c, 0) => {
                if kind == 2 {
                    slice.arm64_range = Some((offset, size));
                }
                main = Some(slice);
            }
            (0x0100000c, 2) if kind == 6 => other = Some(slice),
            _ => {}
        }
    }
    let mut main = main.context("Missing arm64 device slice")?;
    if let Some(other) = other {
        ensure!(
            main.id == other.id
                && main.dependencies == other.dependencies
                && main.frameworks == other.frameworks,
            "Library slices have different linking requirements"
        );
        main.names.extend(other.names);
    }
    Ok(main)
}

/// Only called on private unpacked app/extension executables, before collecting
/// entitlements, preparing library links and signing their new thin copies.
pub(crate) fn prepare_executable(path: &Path) -> Result<Image> {
    let image = read(path, 2)?;
    let Some((offset, size)) = image.arm64_range else {
        return Ok(image);
    };
    let mut fat = File::open(path)?;
    fat.seek(SeekFrom::Start(offset))?;
    let mut thin = tempfile::NamedTempFile::new_in(path.parent().context("Missing app")?)?;
    ensure!(
        std::io::copy(&mut fat.take(size), &mut thin)? == size,
        "Truncated arm64 slice"
    );
    let result = read(thin.path(), 2)?;
    ensure!(result.arm64_range.is_none(), "Nested universal binary");
    thin.persist(path)
        .context("Cannot stage the arm64 executable")?;
    Ok(result)
}

fn parse(mut file: impl Read, kind: u32, architecture: Option<(u32, u32)>) -> Result<Image> {
    let mut header = [0; 32];
    let legacy = matches!(architecture, Some((12, _)));
    let header_size = if legacy { 28 } else { 32 };
    file.read_exact(&mut header[..header_size])?;
    let cpu = word(&header, 4)?;
    let subtype = word(&header, 8)?;
    ensure!(
        word(&header, 0)? == if legacy { 0xfeedface } else { 0xfeedfacf }
            && architecture.map_or(cpu == 0x0100000c && subtype & 0x00ffffff == 0, |expected| (
                cpu, subtype
            )
                == expected),
        "Use an arm64 iPhone build"
    );
    ensure!(word(&header, 12)? == kind, "Unexpected Mach-O type");
    let count = word(&header, 16)?;
    let size = word(&header, 20)? as usize;
    ensure!(
        size <= 4 * 1024 * 1024 && count <= 16384,
        "Excessive load commands"
    );
    let mut commands = vec![0; size];
    file.read_exact(&mut commands)?;
    let mut rest = commands.as_slice();
    let mut ios = false;
    let mut image = Image {
        command_count: count,
        command_bytes: size,
        ..Default::default()
    };
    for _ in 0..count {
        let cmd = word(rest, 0)?;
        let len = word(rest, 4)? as usize;
        ensure!(
            len >= 8 && len.is_multiple_of(if legacy { 4 } else { 8 }) && len <= rest.len(),
            "Invalid load command"
        );
        let (data, next) = rest.split_at(len);
        rest = next;
        match cmd {
            0x19 if kind == 2 => {
                // In a 64-bit iOS executable, __TEXT starts at file offset
                // zero. Never move sections or assume a fixed page size.
                ensure!(
                    len >= 72 && (len - 72) == word(data, 64)? as usize * 80,
                    "Invalid segment table"
                );
                if &data[8..24] == b"__TEXT\0\0\0\0\0\0\0\0\0\0" && data[40..48] == [0; 8] {
                    let end = u64::from_le_bytes(data[48..56].try_into()?);
                    for section in data[72..].as_chunks::<80>().0 {
                        let offset = word(section, 48)? as usize;
                        if offset != 0 && (offset as u64) < end {
                            image.first_section =
                                Some(image.first_section.map_or(offset, |prev| prev.min(offset)));
                        }
                    }
                }
            }
            0x32 => {
                ensure!(
                    len >= 24 && word(data, 8)? == 2,
                    "Expected iOS device platform"
                );
                ios = true
            }
            0x25 => {
                ensure!(len >= 16, "Invalid iOS version");
                ios = true
            }
            0x24 | 0x2f | 0x30 => anyhow::bail!("Expected iOS device platform"),
            0x21 | 0x2c => ensure!(word(data, 16)? == 0, "Encrypted builds cannot be prepared"),
            0xd | 0xc | 0x80000018 | 0x8000001f | 0x80000023 | 0x20 | 0x8000001c => {
                let offset = word(data, 8)? as usize;
                ensure!(
                    offset >= if cmd == 0x8000001c { 12 } else { 24 },
                    "Invalid dependency offset"
                );
                let name = std::ffi::CStr::from_bytes_until_nul(
                    data.get(offset..).context("Missing dependency name")?,
                )?
                .to_str()?;
                if cmd != 0x8000001c {
                    image.names.push(NameField {
                        offset: (header_size + size - rest.len() - len + offset) as u64,
                        length: name.len(),
                        dependency: (cmd != 0xd).then_some(image.dependencies.len()),
                    });
                }
                match cmd {
                    0xd => {
                        ensure!(image.id.is_none(), "Ambiguous library install name");
                        image.id = Some(name.to_owned())
                    }
                    0x8000001c => {
                        image.frameworks |= name == "@executable_path/Frameworks"
                            || (kind == 2 && name == "@loader_path/Frameworks")
                            || (kind == 6 && name == "@loader_path")
                    }
                    _ => image.dependencies.push(name.to_owned()),
                }
            }
            _ => {}
        }
    }
    ensure!(
        ios && rest.is_empty(),
        "Missing iOS platform or invalid commands"
    );
    Ok(image)
}

/// Rewrite only validated strings in existing load commands of a staged copy.
/// A universal library has one field per slice. Neither code nor offsets move.
pub(crate) fn rewrite_names(
    path: &Path,
    kind: u32,
    image: &Image,
    id: Option<&str>,
    dependencies: &[String],
) -> Result<()> {
    ensure!(
        image.dependencies.len() == dependencies.len() && image.id.is_some() == id.is_some(),
        "Invalid library mapping"
    );
    if image.id.as_deref() == id && image.dependencies == dependencies {
        return Ok(());
    }
    let mut changes = Vec::new();
    for field in &image.names {
        let (old, new) = match field.dependency {
            Some(i) => (image.dependencies[i].as_str(), dependencies[i].as_str()),
            None => (
                image.id.as_deref().context("Missing install name")?,
                id.context("Missing install name")?,
            ),
        };
        if old == new {
            continue;
        }
        ensure!(
            !new.contains('\0') && new.len() <= field.length,
            "Insufficient space to relink this library. Rebuild with the correct install names and runpaths."
        );
        changes.push((field, new));
    }
    let mut file = File::options().write(true).open(path)?;
    for (field, new) in changes {
        let mut bytes = vec![0; field.length];
        bytes[..new.len()].copy_from_slice(new.as_bytes());
        file.seek(SeekFrom::Start(field.offset))?;
        file.write_all(&bytes)?;
    }
    drop(file);
    let result = read(path, kind)?;
    ensure!(
        result.id.as_deref() == id && result.dependencies == dependencies,
        "Library name verification failed"
    );
    Ok(())
}

/// Add direct dependencies inside the private, unencrypted app snapshot.
/// Only use zero padding before __TEXT's first section. The ordinary signing
/// stage will sign this copy and every embedded library together.
pub(crate) fn link_staged_libraries(
    path: &Path,
    image: &Image,
    additions: &[String],
) -> Result<()> {
    let mut records = Vec::new();
    for dependency in additions {
        let name = dependency
            .strip_prefix("@executable_path/Frameworks/")
            .context("Expected an embedded library")?;
        ensure!(
            name.ends_with(".dylib")
                && !name.contains(['/', '\\', ':', '\0'])
                && path
                    .parent()
                    .context("Missing app")?
                    .join("Frameworks")
                    .join(name)
                    .is_file(),
            "Missing staged library"
        );
        let length = (24 + dependency.len() + 1).next_multiple_of(8);
        let start = records.len();
        // dylib_command with LC_LOAD_DYLIB and a NUL-terminated install name.
        records.extend(
            [0xcu32, length as u32, 24, 0, 0, 0]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        records.extend_from_slice(dependency.as_bytes());
        records.resize(start + length, 0);
    }
    let count = image.command_count as usize + additions.len();
    let size = image.command_bytes + records.len();
    ensure!(
        count <= 16384
            && size <= 4 * 1024 * 1024
            && image
                .first_section
                .is_some_and(|offset| 32 + size <= offset),
        "This build lacks space for additional libraries in the executable header"
    );
    let mut file = File::options().read(true).write(true).open(path)?;
    ensure!(
        image.first_section.unwrap_or_default() as u64 <= file.metadata()?.len(),
        "Truncated executable"
    );
    let offset = (32 + image.command_bytes) as u64;
    let mut padding = vec![0; records.len()];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut padding)?;
    ensure!(
        padding.iter().all(|&b| b == 0),
        "Executable header space is occupied"
    );
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(&records)?;
    file.seek(SeekFrom::Start(16))?;
    file.write_all(&(count as u32).to_le_bytes())?;
    file.write_all(&(size as u32).to_le_bytes())?;
    drop(file);
    let linked = read(path, 2)?;
    ensure!(
        linked
            .dependencies
            .iter()
            .eq(image.dependencies.iter().chain(additions)),
        "Unexpected library links after preparation"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_links_use_only_available_header_padding() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("Example");
        std::fs::create_dir(tmp.path().join("Frameworks"))?;
        std::fs::write(tmp.path().join("Frameworks/Example.dylib"), [])?;
        let links = vec!["@executable_path/Frameworks/Example.dylib".to_string()];
        let mut data = [
            0xfeedfacfu32,
            0x0100000c,
            0,
            2,
            2,
            176,
            0,
            0,
            0x32,
            24,
            2,
            0,
            0,
            0,
            0x19,
            152,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
        data.extend_from_slice(b"__TEXT");
        data.resize(1024, 0);
        data[104..112].copy_from_slice(&1024u64.to_le_bytes());
        data[120..124].copy_from_slice(&1u32.to_le_bytes());
        data[176..180].copy_from_slice(&512u32.to_le_bytes());
        data[512..].fill(42);
        for (start, occupied) in [(224u32, false), (512, true), (512, false)] {
            data[176..180].copy_from_slice(&start.to_le_bytes());
            data[211] = u8::from(occupied);
            std::fs::write(&file, &data)?;
            let info = read(&file, 2)?;
            let result = link_staged_libraries(&file, &info, &links);
            if start == 224 || occupied {
                assert!(result.is_err());
                assert_eq!(std::fs::read(&file)?, data);
            } else {
                result?;
                assert_eq!(read(&file, 2)?.dependencies, links);
                assert_eq!(&std::fs::read(&file)?[512..], &data[512..]);
            }
        }
        Ok(())
    }

    #[test]
    fn universal_libraries_require_two_valid_unencrypted_slices() {
        let mut bytes = vec![0u8; 256];
        bytes[..8].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2]);
        for (index, subtype, offset) in [(0, 0u32, 64usize), (1, 0x80000002, 160)] {
            let start = 8 + index * 20;
            let record = [0x0100000c, subtype, offset as u32, 80, 4];
            bytes[start..start + 20].copy_from_slice(
                &record
                    .into_iter()
                    .flat_map(u32::to_be_bytes)
                    .collect::<Vec<_>>(),
            );
            let image = [
                0xfeedfacf, 0x0100000c, subtype, 6, 2, 48, 0, 0, 0x32, 24, 2, 0, 0, 0, 0x2c, 24, 0,
                0, 0, 0,
            ];
            bytes[offset..offset + 80].copy_from_slice(
                &image
                    .into_iter()
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            );
        }
        let valid = |b: &[u8]| read_image(&mut std::io::Cursor::new(b), b.len() as u64, 6).is_ok();
        assert!(valid(&bytes));
        assert!(!valid(&bytes[..239]));
        for (at, value) in [
            (232, 1),
            (200, 7),
            (168, 0),
            (39, 64),
            (43, 32),
            (47, 64),
            (35, 0),
        ] {
            let mut bad = bytes.clone();
            bad[at] = value;
            assert!(!valid(&bad), "accepted mutation at {at}");
        }
    }

    #[test]
    fn universal_app_extraction_is_atomic_and_checks_every_slice() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("Example");
        for wide in [false, true] {
            let mut fat = Vec::new();
            fat.extend((if wide { 0xcafebabfu32 } else { 0xcafebabeu32 }).to_be_bytes());
            fat.extend(2u32.to_be_bytes());
            // Test a table where arm64 isn't the first architecture.
            for (subtype, offset) in [(2u32, 128u32), (0, 256)] {
                fat.extend(0x0100000cu32.to_be_bytes());
                fat.extend(subtype.to_be_bytes());
                if wide {
                    fat.extend(u64::from(offset).to_be_bytes());
                    fat.extend(80u64.to_be_bytes());
                    fat.extend(4u32.to_be_bytes());
                    fat.extend(0u32.to_be_bytes());
                } else {
                    fat.extend(offset.to_be_bytes());
                    fat.extend(80u32.to_be_bytes());
                    fat.extend(4u32.to_be_bytes());
                }
            }
            for (subtype, offset) in [(2u32, 128usize), (0, 256)] {
                fat.resize(offset, 0);
                fat.extend(
                    [
                        0xfeedfacf, 0x0100000c, subtype, 2, 2, 48, 0, 0, 0x32, 24, 2, 0, 0, 0,
                        0x2c, 24, 0, 0, 0, 0,
                    ]
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
                );
            }
            for bad_offset in [128 + 72, 256 + 72, 128 + 40, 256 + 40, 128 + 8] {
                let mut bad = fat.clone();
                bad[bad_offset] = 1;
                std::fs::write(&path, &bad)?;
                assert!(prepare_executable(&path).is_err());
                assert_eq!(std::fs::read(&path)?, bad);
            }
            if wide {
                let mut overflow = fat.clone();
                overflow[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
                std::fs::write(&path, &overflow)?;
                assert!(prepare_executable(&path).is_err());
                assert_eq!(std::fs::read(&path)?, overflow);
            }
            std::fs::write(&path, &fat)?;
            assert!(prepare_executable(&path)?.arm64_range.is_none());
            assert_eq!(std::fs::read(&path)?, &fat[256..]);
        }
        Ok(())
    }

    #[test]
    fn requires_unencrypted_device() {
        let mut words = [
            0xfeedfacfu32,
            0x0100000c,
            0,
            2,
            2,
            48,
            0,
            0,
            0x32,
            24,
            2,
            0,
            0,
            0,
            0x2c,
            24,
            0,
            0,
            0,
            0,
        ];
        let valid = |w: &[u32]| {
            parse(
                w.iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>()
                    .as_slice(),
                2,
                None,
            )
            .is_ok()
        };
        assert!(valid(&words));
        words[18] = 1;
        assert!(!valid(&words));
        words[18] = 0;
        words[10] = 7;
        assert!(!valid(&words));
        words[10] = 2;
        words[9] = 0;
        assert!(!valid(&words));
    }
}
