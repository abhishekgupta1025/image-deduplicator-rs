use std::path::PathBuf;

/// Represents an image reference extracted from source text files (HTML, JSON, CSS, JS, etc.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageReference {
    pub raw_reference: String,
    pub source_file: PathBuf,
    pub fetch_url: Option<String>,
}

/// Represents a candidate image asset to be analyzed in the deduplication pipeline
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAsset {
    pub id: usize,
    pub path: PathBuf,
    pub canonical_reference: Option<String>,
}

/// Normalized RGBA pixel buffer used for spatial comparison
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub asset_id: usize,
    pub width: u32,
    pub height: u32,
    pub rgba: image::RgbaImage,
}
