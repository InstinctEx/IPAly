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

#[derive(Default)]
pub(crate) struct Image {
    pub dependencies: Vec<String>,
    pub id: Option<String>,
    pub frameworks: bool,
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
// Accept the common universal iOS library pair without rewriting either slice.
// Custom library link checks use the same metadata on both architectures.
fn read_image(file: &mut (impl Read + Seek), len: u64, kind: u32) -> Result<Image> {
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    if kind != 6 || header[..4] != [0xca, 0xfe, 0xba, 0xbe] {
        file.rewind()?;
        return parse(file, kind, None);
    }
    ensure!(
        header[4..] == [0, 0, 0, 2],
        "Expected an arm64 and arm64e library pair"
    );
    let mut table = [0; 40];
    file.read_exact(&mut table)?;
    let mut slices = [None, None];
    let mut previous = None;
    for entry in table.as_chunks::<20>().0 {
        let field = |i| word(entry, i).map(u32::swap_bytes);
        let subtype = field(4)?;
        let slot = match subtype & 0x00ff_ffff {
            0 => 0,
            2 => 1,
            _ => anyhow::bail!("Unsupported library architecture"),
        };
        ensure!(
            field(0)? == 0x0100000c && slices[slot].is_none(),
            "Invalid library architecture pair"
        );
        let offset = u64::from(field(8)?);
        let size = u64::from(field(12)?);
        let align = field(16)?;
        ensure!(
            offset >= 48
                && size >= 32
                && offset + size <= len
                && align < 32
                && offset.is_multiple_of(1u64 << align),
            "Invalid library slice bounds"
        );
        if let Some((start, end)) = previous {
            ensure!(
                offset >= end || offset + size <= start,
                "Overlapping library slices"
            );
        }
        previous = Some((offset, offset + size));
        file.seek(SeekFrom::Start(offset))?;
        slices[slot] = Some(parse(file.take(size), kind, Some(subtype))?);
    }
    let [Some(main), Some(other)] = slices else {
        anyhow::bail!("Missing arm64 library slice")
    };
    ensure!(
        main.id == other.id
            && main.dependencies == other.dependencies
            && main.frameworks == other.frameworks,
        "Library slices have different linking requirements"
    );
    Ok(main)
}

fn parse(mut file: impl Read, kind: u32, subtype: Option<u32>) -> Result<Image> {
    let mut header = [0; 32];
    file.read_exact(&mut header)?;
    let cpu = word(&header, 8)?;
    ensure!(
        word(&header, 0)? == 0xfeedfacf
            && word(&header, 4)? == 0x0100000c
            && subtype.map_or(cpu & 0x00ffffff == 0, |expected| cpu == expected),
        "Use a thin arm64 iPhone build"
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
            len >= 8 && len.is_multiple_of(8) && len <= rest.len(),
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
                match cmd {
                    0xd => {
                        ensure!(image.id.is_none(), "Ambiguous library install name");
                        image.id = Some(name.to_owned())
                    }
                    0x8000001c => image.frameworks |= name == "@executable_path/Frameworks",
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
