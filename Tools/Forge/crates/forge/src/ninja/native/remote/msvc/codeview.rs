// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;

use forge_reapi::{Blob, sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::Result;

const BUILD_INFO: u16 = 0x1603;
const STRING_ID: u16 = 0x1605;
const STAMP: &[u8] = b"CodeView.Local.v1\0";
const HASH_BYTES: usize = 64;

pub(super) async fn is_localized(path: &Path, recipe: &str, wire: &Blob) -> Result<bool> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let header = stamp(recipe, wire);
    let size = file.metadata().await?.len();
    let Some(start) = size.checked_sub((header.len() + HASH_BYTES) as u64) else {
        return Ok(false);
    };
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut footer = [0; STAMP.len() + 3 * HASH_BYTES];
    file.read_exact(&mut footer).await?;
    if !footer.starts_with(&header) {
        return Ok(false);
    }
    file.rewind().await?;
    let digest = Blob::read(file.take(size - HASH_BYTES as u64)).await?;
    Ok(digest.hash().as_bytes() == &footer[header.len()..])
}

pub(super) fn identity(values: &[String; 5]) -> String {
    sha256(values.join("\0").as_bytes())
}

pub(super) fn localize(
    path: &Path,
    values: &[String; 5],
    wire: Option<(&Blob, &str)>,
) -> Result<()> {
    let mut bytes = std::fs::read(path)?;
    restore_build_info(&mut bytes, values)?;
    if let Some((wire, recipe)) = wire {
        // Keep the checksum of the client object with its wire and compiler identities.
        bytes.extend(stamp(recipe, wire));
        let local = sha256(&bytes);
        bytes.extend_from_slice(local.as_bytes());
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn stamp(recipe: &str, wire: &Blob) -> Vec<u8> {
    [STAMP, wire.hash().as_bytes(), recipe.as_bytes()].concat()
}

fn restore_build_info(bytes: &mut Vec<u8>, values: &[String; 5]) -> Result<()> {
    let invalid = "invalid MSVC COFF object";
    let extended = bytes.starts_with(&[0, 0, 0xff, 0xff]);
    let (header, count, symbols): (usize, usize, usize) = if extended {
        const BIGOBJ_ID: [u8; 16] = [
            0xc7, 0xa1, 0xba, 0xd1, 0xee, 0xba, 0xa9, 0x4b, 0xaf, 0x20, 0xfa, 0xf6, 0x6a, 0xa4,
            0xdc, 0xb8,
        ];
        if bytes.get(12..28) != Some(&BIGOBJ_ID) || read_u16(bytes, 4)? < 2 {
            return Err(invalid.into());
        }
        (56, read_u32(bytes, 44)? as usize, 48)
    } else {
        if read_u16(bytes, 16)? != 0 {
            return Err(invalid.into());
        }
        (20, read_u16(bytes, 2)? as usize, 8)
    };
    let table = count
        .checked_mul(40)
        .and_then(|size| header.checked_add(size))
        .ok_or(invalid)?;
    if table > bytes.len() {
        return Err(invalid.into());
    }
    let sections = (header..table).step_by(40);
    let section = sections
        .clone()
        .find(|&offset| &bytes[offset..offset + 8] == b".debug$T")
        .ok_or("missing CodeView types in MSVC object")?;
    let length = read_u32(bytes, section + 16)? as usize;
    let start = read_u32(bytes, section + 20)? as usize;
    let end = start.checked_add(length).ok_or(invalid)?;
    if start < table || end > bytes.len() || bytes.get(start..start + 4) != Some(&[4, 0, 0, 0]) {
        return Err(invalid.into());
    }

    let mut index: u32 = 0x1000;
    let mut cursor = start + 4;
    let mut build_info = None;
    while cursor < end {
        let size = read_u16(bytes, cursor)? as usize;
        let next = cursor + size + 2;
        if size < 2 || next > end {
            return Err("truncated CodeView type record".into());
        }
        if read_u16(bytes, cursor + 2)? == BUILD_INFO {
            if size < 24 || read_u16(bytes, cursor + 4)? != 5 || build_info.is_some() {
                return Err("unexpected CodeView build information record".into());
            }
            build_info = Some(cursor + 6);
        }
        cursor = next;
        index += 1;
    }
    let build_info = build_info.ok_or("missing CodeView build information in MSVC object")?;
    let mut extra = Vec::new();
    for value in values {
        if value.contains('\0') {
            return Err("nul in CodeView build information".into());
        }
        let length = (value.len() + 9).next_multiple_of(4);
        let padding = length - (value.len() + 9);
        extra.extend(u16::try_from(length - 2)?.to_le_bytes());
        extra.extend(STRING_ID.to_le_bytes());
        extra.extend(0u32.to_le_bytes());
        extra.extend(value.as_bytes());
        extra.push(0);
        extra.extend((1..=padding as u8).rev().map(|count| 0xf0 + count));
    }

    let shift = u32::try_from(extra.len())?;
    for field in std::iter::once(symbols)
        .chain(sections.flat_map(|offset| [offset + 20, offset + 24, offset + 28]))
    {
        let position = read_u32(bytes, field)?;
        if position as usize >= end {
            write_u32(bytes, field, position.checked_add(shift).ok_or(invalid)?);
        } else if position as usize >= start && field != section + 20 {
            return Err("COFF file pointer overlaps CodeView types".into());
        }
    }
    write_u32(bytes, section + 16, u32::try_from(length + extra.len())?);
    for offset in 0..values.len() {
        write_u32(bytes, build_info + offset * 4, index + offset as u32);
    }
    bytes.splice(end..end, extra);
    Ok(())
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        bytes
            .get(offset..offset + 2)
            .ok_or("truncated COFF field")?
            .try_into()?,
    ))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or("truncated COFF field")?
            .try_into()?,
    ))
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn expanding_codeview_keeps_coff_data_and_checks_the_local_copy() -> Result<()> {
    let mut object = vec![0; 20 + 2 * 40];
    object[..4].copy_from_slice(&[0x64, 0x86, 2, 0]);
    object[20..28].copy_from_slice(b".debug$T");
    object[60..65].copy_from_slice(b".data");
    let types = object.len();
    object.extend_from_slice(&[4, 0, 0, 0]);
    object.extend_from_slice(&[26, 0, 3, 0x16, 5, 0]);
    object.extend_from_slice(&[0; 20]);
    object.extend_from_slice(&[0xf2, 0xf1]);
    let data = object.len();
    object.extend_from_slice(b"data");
    write_u32(&mut object, 8, (data + 4) as u32);
    write_u32(&mut object, 36, (data - types) as u32);
    write_u32(&mut object, 40, types as u32);
    write_u32(&mut object, 76, 4);
    write_u32(&mut object, 80, data as u32);

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Test.obj");
    std::fs::write(&path, &object)?;
    let wire = Blob::of(&object);
    let fields = [
        "C:\\Build",
        "C:\\Toolchain\\cl.exe",
        "C:\\src\\main.cpp",
        "",
        "/Z7",
    ]
    .map(str::to_owned);
    let recipe = identity(&fields);
    localize(&path, &fields, Some((&wire, &recipe)))?;

    let mut localized = std::fs::read(&path)?;
    let relocated = read_u32(&localized, 80)? as usize;
    assert_eq!(read_u32(&localized, 8)? as usize, relocated + 4);
    assert_eq!(&localized[relocated..relocated + 4], b"data");
    assert_eq!(read_u32(&localized, types + 10)?, 0x1001);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    assert!(runtime.block_on(is_localized(&path, &recipe, &wire))?);
    assert!(!runtime.block_on(is_localized(&path, &"0".repeat(64), &wire))?);
    localized[relocated] ^= 1;
    std::fs::write(&path, localized)?;
    assert!(!runtime.block_on(is_localized(&path, &recipe, &wire))?);
    Ok(())
}
