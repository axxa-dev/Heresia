//! The Flatpak deploy record is a GVariant (ssasta{sv}): origin, commit,
//! subpaths, installed bytes (big-endian), metadata. Framing offsets are
//! little-endian and use the smallest width that can address their container.
use crate::bounded;
use std::path::Path;

#[derive(Default)]
pub(super) struct Info {
    pub name: Option<String>,
    pub version: Option<String>,
    pub remote: Option<String>,
    pub size: Option<u64>,
}

fn text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn string(bytes: &[u8]) -> Option<String> {
    text(std::str::from_utf8(bytes.strip_suffix(&[0])?).ok()?)
}

fn width(len: usize) -> usize {
    match len {
        0..=255 => 1,
        256..=65535 => 2,
        _ => 4,
    }
}

fn offset(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .rev()
        .fold(0, |sum, &byte| (sum << 8) | byte as usize)
}

fn attributes(dict: &[u8], info: &mut Info) -> Option<()> {
    let w = width(dict.len());
    let end = offset(dict.get(dict.len().checked_sub(w)?..)?);
    let (body, offsets) = dict.split_at_checked(end)?;
    let mut start = 0;
    for index in offsets.chunks_exact(w) {
        let stop = offset(index);
        let item = body.get(start..stop)?;
        start = stop.next_multiple_of(8);
        let (pair, key_offset) =
            item.split_at_checked(item.len().checked_sub(width(item.len()))?)?;
        let key_end = offset(key_offset);
        let dest = match pair.get(..key_end)? {
            b"appdata-name\0" => &mut info.name,
            b"appdata-version\0" => &mut info.version,
            _ => continue,
        };
        if let Some(value) = pair
            .get(key_end.next_multiple_of(8)..)?
            .strip_suffix(b"\0s")
        {
            *dest = string(value);
        }
    }
    Some(())
}

fn parse(bytes: &[u8]) -> Option<Info> {
    let w = width(bytes.len());
    // Tuple offsets are stored in reverse field order. The last field ends
    // where the offset table starts and therefore needs no offset of its own.
    let (body, table) = bytes.split_at_checked(bytes.len().checked_sub(3 * w)?)?;
    let origin = offset(&table[2 * w..]);
    let commit = offset(&table[w..2 * w]);
    let paths = offset(&table[..w]);
    if !(origin < commit && commit <= paths && paths <= body.len()) {
        return None;
    }
    let (size, dict) = body.get(paths.next_multiple_of(8)..)?.split_at_checked(8)?;
    let mut info = Info {
        remote: string(&body[..origin]),
        size: Some(u64::from_be_bytes(size.try_into().ok()?)),
        ..Info::default()
    };
    attributes(dict, &mut info);
    Some(info)
}

pub(super) fn read(active: &Path, id: &str) -> Info {
    // A release in an AppStream history need not be the one installed.
    // Prefer the deployment record, even when it leaves the version blank.
    let path = active.join("deploy");
    if path.is_file()
        && let Some(info) = bounded::read_bytes(path, 1_048_576).and_then(|bytes| parse(&bytes))
    {
        return info;
    }
    let mut info = Info::default();
    for (folder, suffix) in [("metainfo", "metainfo"), ("appdata", "appdata")] {
        let path = active.join(format!("files/share/{folder}/{id}.{suffix}.xml"));
        let Some(xml) = bounded::read_text(path, 262_144) else {
            continue;
        };
        let Ok(doc) = roxmltree::Document::parse(&xml) else {
            continue;
        };
        let root = doc.root_element();
        if info.name.is_none() {
            info.name = root
                .children()
                .find(|n| n.has_tag_name("name"))
                .and_then(|n| n.text())
                .and_then(text);
        }
        if info.version.is_none() {
            info.version = root
                .descendants()
                .find(|n| n.has_tag_name("release"))
                .and_then(|n| n.attribute("version"))
                .and_then(text);
        }
    }
    info
}
