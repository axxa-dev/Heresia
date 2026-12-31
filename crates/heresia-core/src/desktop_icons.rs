//! Desktop-entry icons are read on the sampler, never through UI file loaders.
use crate::ApplicationIcon;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn read_icon(path: &Path) -> Option<ApplicationIcon> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
        return None;
    }
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(extension.as_str(), "png" | "svg" | "jpg" | "jpeg" | "ico") {
        return None;
    }
    let bytes = crate::bounded::read_bytes(path, 2 * 1024 * 1024)?;
    if extension == "svg" {
        let text = std::str::from_utf8(&bytes).ok()?;
        // Standalone icons must not cause the renderer to read linked files.
        for (offset, _) in text.match_indices("href") {
            let attribute = text[offset + 4..].trim_start();
            let Some(value) = attribute.strip_prefix('=').map(str::trim_start) else {
                continue;
            };
            let quote = value.chars().next()?;
            if !matches!(quote, '\'' | '"') {
                return None;
            }
            let value = value[1..].split(quote).next()?;
            if !value.starts_with('#') {
                return None;
            }
        }
    }
    use std::hash::{Hash, Hasher};
    let mut key = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut key);
    metadata.len().hash(&mut key);
    metadata.modified().ok().hash(&mut key);
    Some(ApplicationIcon {
        uri: format!("bytes://desktop-icon/{:x}.{extension}", key.finish()),
        bytes: Arc::from(bytes),
    })
}

pub(crate) fn load(name: &str, roots: &[PathBuf]) -> Option<ApplicationIcon> {
    let path = Path::new(name);
    if path.is_absolute() {
        return read_icon(path);
    }
    if name.contains('/') || name.contains('\\') || name.is_empty() {
        return None;
    }
    let image_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "png" | "svg" | "jpg" | "jpeg" | "ico"
            )
        });
    let names = if image_extension {
        vec![name.to_owned()]
    } else {
        ["png", "svg", "ico"]
            .map(|extension| format!("{name}.{extension}"))
            .to_vec()
    };
    for root in roots {
        for theme in ["hicolor", "Adwaita"] {
            for size in [
                "64x64", "48x48", "96x96", "128x128", "scalable", "256x256", "512x512", "32x32",
                "24x24", "22x22", "16x16", "symbolic",
            ] {
                for category in ["apps", "places", "devices"] {
                    for name in &names {
                        if let Some(icon) = read_icon(
                            &root
                                .join("icons")
                                .join(theme)
                                .join(size)
                                .join(category)
                                .join(name),
                        ) {
                            return Some(icon);
                        }
                    }
                }
            }
        }
        for name in &names {
            if let Some(icon) = read_icon(&root.join("pixmaps").join(name)) {
                return Some(icon);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_dns_names_are_not_mistaken_for_file_extensions() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("icons/hicolor/64x64/apps");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("org.example.Application.svg"),"<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect width='16' height='16'/></svg>").unwrap();
        let icon = load("org.example.Application", &[root.path().to_owned()])
            .expect("a desktop icon ID is not a filename extension");
        assert!(
            icon.uri.ends_with(".svg"),
            "the image loader needs the actual format suffix"
        );
    }
    #[test]
    fn svg_linked_files_are_not_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("icon.svg");
        std::fs::write(&path, "<svg><image href='/private/image.png'/></svg>").unwrap();
        assert!(read_icon(&path).is_none());
        std::fs::write(&path, "<svg><use href='#local'/></svg>").unwrap();
        assert!(read_icon(&path).is_some());
    }
    #[test]
    fn icon_names_cannot_escape_theme_roots() {
        assert!(load("../unrelated", &[]).is_none());
        assert!(load("name/other", &[]).is_none());
    }
}
