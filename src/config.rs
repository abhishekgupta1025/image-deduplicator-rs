use std::collections::HashSet;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "svg", "tiff", "bmp",
];

/// Top-level directories within the project root to scan for images.
/// When empty, only text files and explicit references are processed.
pub const INCLUDE_FOLDERS: &[&str] = &[];

/// Target files to inspect for image references and URLs.
pub const INCLUDE_FILES: &[&str] = &["options.json"];

/// Optional absolute paths to external directories containing image assets.
pub const INCLUDE_EXTERNAL_PATHS: &[&str] = &[];

pub const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "images",
    "images_replaced",
    "images_downloaded",
    "target",
    ".git",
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
