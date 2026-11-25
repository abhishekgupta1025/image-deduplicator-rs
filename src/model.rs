use std::path::PathBuf;

/// Represents an image reference extracted from source text files (HTML, JSON, CSS, JS, etc.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageReference {
    pub raw_reference: String,
    pub source_file: PathBuf,
    pub fetch_url: Option<String>,
}
