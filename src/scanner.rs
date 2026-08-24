use crate::config;
use crate::model::ImageReference;
use anyhow::Result;
use regex::Regex;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct ProjectScanner {
    img_ref_regex: Regex,
}

impl ProjectScanner {
    pub fn new() -> Result<Self> {
        let img_ref_regex = Regex::new(
            r#"(?i)(?:['"(])((?:https?:[\\/]+|\.{0,2}[\\/]*)[a-zA-Z0-9_\-/ .:%\\]+\.(?:png|jpg|jpeg|webp|gif|svg|tiff|bmp)(?:\\*[\?&][a-zA-Z0-9_\-=&.%]*)?)(?:\\*['")])"#,
        )?;
        Ok(Self { img_ref_regex })
    }

    /// Scans text files in the project for image URLs and local paths.
    pub fn scan_references(&self, root: &Path) -> (Vec<ImageReference>, Vec<PathBuf>) {
        let text_files = self.find_text_files(root);
        let mut references = Vec::new();

        for tf in &text_files {
            let content = match std::fs::read_to_string(tf) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Error reading {}: {e}", tf.display());
                    continue;
                }
            };

            for cap in self.img_ref_regex.captures_iter(&content) {
                let raw = cap[1].to_string();
                let fetch_url = if raw.starts_with("http") {
                    Some(raw.replace('\\', ""))
                } else {
                    None
                };

                references.push(ImageReference {
                    raw_reference: raw,
                    source_file: tf.clone(),
                    fetch_url,
                });
            }
        }

        (references, text_files)
    }

    /// Discovers all local image files across project folders and external search paths.
    pub fn find_local_images(&self, root: &Path) -> Vec<PathBuf> {
        let mut images = self.walk_directory(root, |p| config::is_image_file(&p.to_string_lossy()));
        for ext in config::INCLUDE_EXTERNAL_PATHS {
            let p = PathBuf::from(ext);
            if p.is_dir() {
                images.extend(self.walk_directory(&p, |p| config::is_image_file(&p.to_string_lossy())));
            }
        }
        images.sort();
        images.dedup();
        images
    }

    fn find_text_files(&self, root: &Path) -> Vec<PathBuf> {
        let mut files = self.walk_directory(root, |p| {
            config::is_text_file(&p.file_name().unwrap_or_default().to_string_lossy())
        });
        files.sort();
        files.dedup();
        files
    }

    fn walk_directory(&self, root: &Path, filter: impl Fn(&Path) -> bool + Sync) -> Vec<PathBuf> {
        WalkDir::new(root)
            .max_depth(usize::MAX)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if e.depth() == 0 {
                    return true;
                }
                if e.file_type().is_dir() {
                    if config::skip_dirs().contains(name.as_str()) || name.starts_with('.') {
                        return false;
                    }
                    if e.depth() == 1 {
                        if config::INCLUDE_FOLDERS.is_empty() {
                            return false;
                        }
                        return config::INCLUDE_FOLDERS.contains(&name.as_str());
                    }
                }
                true
            })
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file() && filter(e.path()))
            .map(|e| e.path().to_path_buf())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scanner_regex_extraction() {
        let scanner = ProjectScanner::new().unwrap();
        let text = r#"
            <img src="https:\/\/example.com\/uploads\/test1.PNG">
            <img src="https:\/\/example.com\/uploads\/test2.jpg?v=2">
            <img src="../assets/logo.webp">
        "#;

        let matches: Vec<String> = scanner
            .img_ref_regex
            .captures_iter(text)
            .map(|c| c[1].to_string())
            .collect();

        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0], r#"https:\/\/example.com\/uploads\/test1.PNG"#);
        assert_eq!(matches[1], r#"https:\/\/example.com\/uploads\/test2.jpg?v=2"#);
        assert_eq!(matches[2], r#"../assets/logo.webp"#);
    }
}
