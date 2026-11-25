use crate::config;
use crate::model::ImageReference;
use anyhow::Result;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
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

    /// Scans text files concurrently with Tokio for image URLs and local paths.
    pub async fn scan_references(&self, root: &Path) -> (Vec<ImageReference>, Vec<PathBuf>) {
        let text_files = self.find_text_files(root);
        let sem = Arc::new(Semaphore::new(64));
        let mut join_set = JoinSet::new();

        for (idx, tf) in text_files.iter().cloned().enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let _permit = sem.acquire().await;
                let res = tokio::fs::read_to_string(&tf).await;
                (idx, tf, res)
            });
        }

        let mut per_file: Vec<Option<Vec<ImageReference>>> = vec![None; text_files.len()];
        while let Some(joined) = join_set.join_next().await {
            let (idx, tf, res) = match joined {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("Error joining file read task: {e}");
                    continue;
                }
            };

            let content = match res {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Error reading {}: {e}", tf.display());
                    continue;
                }
            };

            let mut file_refs = Vec::new();
            for cap in self.img_ref_regex.captures_iter(&content) {
                let raw = cap[1].to_string();
                let fetch_url = if raw.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("http")) {
                    Some(raw.replace('\\', ""))
                } else {
                    None
                };

                file_refs.push(ImageReference {
                    raw_reference: raw,
                    source_file: tf.clone(),
                    fetch_url,
                });
            }
            per_file[idx] = Some(file_refs);
        }

        let references = per_file.into_iter().flatten().flatten().collect();
        (references, text_files)
    }

    /// Discovers all local image files across project folders and external search paths.
    pub fn find_local_images(&self, root: &Path) -> Vec<PathBuf> {
        let mut images = self.walk_directory(root, true, |p| {
            config::is_image_file(&p.to_string_lossy())
        });
        for ext in config::INCLUDE_EXTERNAL_PATHS {
            let p = PathBuf::from(ext);
            if p.is_dir() {
                images.extend(self.walk_directory(&p, false, |p| {
                    config::is_image_file(&p.to_string_lossy())
                }));
            }
        }
        images.sort();
        images.dedup();
        images
    }

    fn find_text_files(&self, root: &Path) -> Vec<PathBuf> {
        let mut files = self.walk_directory(root, true, |p| {
            config::is_text_file(&p.file_name().unwrap_or_default().to_string_lossy())
        });
        files.sort();
        files.dedup();
        files
    }

    fn walk_directory(
        &self,
        root: &Path,
        apply_include_folders: bool,
        filter: impl Fn(&Path) -> bool + Sync,
    ) -> Vec<PathBuf> {
        WalkDir::new(root)
            .max_depth(usize::MAX)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                if e.depth() == 0 {
                    return true;
                }
                if e.file_type().is_dir() {
                    if config::SKIP_DIRS.contains(&name.as_str()) || name.starts_with('.') {
                        return false;
                    }
                    if apply_include_folders && e.depth() == 1 {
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

    #[tokio::test]
    async fn test_async_scan_and_case_insensitive_http() {
        let dir = std::env::temp_dir().join(format!("img_dedup_scan_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("options.json"),
            r#"{"hero": "HTTPS://example.com/banner.PNG", "local": "assets/local.png"}"#,
        )
        .unwrap();

        let scanner = ProjectScanner::new().unwrap();
        let (refs, files) = scanner.scan_references(&dir).await;
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(files.len(), 1);
        assert_eq!(refs.len(), 2);
        assert_eq!(
            refs[0].fetch_url.as_deref(),
            Some("HTTPS://example.com/banner.PNG")
        );
        assert_eq!(refs[1].fetch_url, None);
    }
}
