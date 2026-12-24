//! Restrict preparation to unencrypted thin arm64 device builds.
use anyhow::{Context, Result, ensure};
use std::{fs::File, io::Read, path::Path};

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
}
pub(crate) fn read(path: &Path, kind: u32) -> Result<Image> {
    parse(File::open(path)?, kind).with_context(|| {
        format!(
            "Unsupported executable {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    })
}
fn parse(mut file: impl Read, kind: u32) -> Result<Image> {
    let mut header = [0; 32];
    file.read_exact(&mut header)?;
    ensure!(
        word(&header, 0)? == 0xfeedfacf
            && word(&header, 4)? == 0x0100000c
            && word(&header, 8)? & 0x00ffffff == 0,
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
    let mut image = Image::default();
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
                    0xd => image.id = Some(name.to_owned()),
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

#[cfg(test)]
mod tests {
    use super::*;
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
