use std::collections::HashSet;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "svg", "tiff", "bmp",
];

/// Top-level folders to scan in the project root (empty = only root-level files
/// plus auto-discovered references, matching the JS default config).
pub const INCLUDE_FOLDERS: &[&str] = &[];

/// Specific text files (by name) to scan for image references.
pub const INCLUDE_FILES: &[&str] = &["options.json"];

/// Additional directories outside the project to scan for images.
pub const INCLUDE_EXTERNAL_PATHS: &[&str] = &[];

pub const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "images",
    "images_replaced",
    "images_downloaded",
    "image-deduplicator",
    "image-deduplicator-rs",
    "target",
];

pub fn is_image_file(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
        .unwrap_or(false)
}

pub fn is_text_file(name: &str) -> bool {
    INCLUDE_FILES.contains(&name)
}

pub fn skip_dirs() -> HashSet<&'static str> {
    SKIP_DIRS.iter().copied().collect()
}
