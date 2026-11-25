use anyhow::{anyhow, Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub struct StorageConsolidator;

impl Default for StorageConsolidator {
    fn default() -> Self {
        Self::new()
    }
}

impl StorageConsolidator {
    pub fn new() -> Self {
        Self
    }

    /// Safely saves a unique image into `images_dir`, reserving collision-free filenames atomically.
    pub fn save_unique(&self, src: &Path, images_dir: &Path, root: &Path) -> Result<String> {
        let name = src
            .file_name()
            .ok_or_else(|| anyhow!("missing filename for {}", src.display()))?
            .to_string_lossy();

        let dest = reserve_unique_dest(images_dir, &name)?;
        if let Err(e) = std::fs::copy(src, &dest) {
            let _ = std::fs::remove_file(&dest);
            return Err(e).with_context(|| {
                format!("failed to copy {} to {}", src.display(), dest.display())
            });
        }

        Ok(dest
            .strip_prefix(root)
            .unwrap_or(&dest)
            .to_string_lossy()
            .replace('\\', "/"))
    }

    /// Generates inspection folders in `images_replaced/` showing canonical winner vs all replaced duplicates.
    pub fn generate_inspection_dirs(
        &self,
        root: &Path,
        replaced_dir: &Path,
        all_paths: &[PathBuf],
        replacements: &HashMap<usize, String>,
    ) -> Result<()> {
        let mut groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for (i, src) in replacements {
            groups
                .entry(src.clone())
                .or_default()
                .push(all_paths[*i].clone());
        }

        for (new_src, origs) in &groups {
            if origs.len() <= 1 {
                continue;
            }

            let sub_dir_name = new_src.replace('/', "_");
            let sub_dir = replaced_dir.join(&sub_dir_name);
            std::fs::create_dir_all(&sub_dir)?;

            let canonical = root.join(new_src);
            if canonical.is_file() {
                let ext = canonical
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default();
                let target = reserve_unique_dest(&sub_dir, &format!("new_image{ext}"))?;
                std::fs::copy(&canonical, &target).with_context(|| {
                    format!(
                        "failed to copy canonical {} to {}",
                        canonical.display(),
                        target.display()
                    )
                })?;
            }

            for orig in origs {
                let Some(name) = orig.file_name() else {
                    continue;
                };
                if !orig.is_file() {
                    continue;
                }
                let name = name.to_string_lossy();
                let dest = reserve_unique_dest(&sub_dir, &name)?;
                std::fs::copy(orig, &dest).with_context(|| {
                    format!(
                        "failed to copy duplicate {} to {}",
                        orig.display(),
                        dest.display()
                    )
                })?;
            }
        }
        Ok(())
    }
}

/// Atomically creates and returns a collision-free file path inside `dir` using `O_CREAT | O_EXCL`.
fn reserve_unique_dest(dir: &Path, file_name: &str) -> Result<PathBuf> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let stem = file_name.strip_suffix(&ext).unwrap_or(file_name);

    let mut n = 0usize;
    loop {
        let candidate = if n == 0 {
            dir.join(file_name)
        } else {
            dir.join(format!("{stem}_{n}{ext}"))
        };

        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                n += 1;
            }
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("failed to reserve destination {}", candidate.display())
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_atomic_collision_handling() {
        let root = std::env::temp_dir().join(format!("img_dedup_cons_{}", std::process::id()));
        let src_dir = root.join("src");
        let images_dir = root.join("images");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&images_dir).unwrap();

        let f1 = src_dir.join("logo.png");
        let f2 = src_dir.join("nested_logo.png");
        std::fs::write(&f1, b"first-bytes").unwrap();
        std::fs::write(&f2, b"second-bytes").unwrap();

        let consolidator = StorageConsolidator::new();
        let p1 = consolidator.save_unique(&f1, &images_dir, &root).unwrap();
        let p2 = consolidator.save_unique(&f1, &images_dir, &root).unwrap();
        let p3 = consolidator.save_unique(&f2, &images_dir, &root).unwrap();

        assert_eq!(p1, "images/logo.png");
        assert_eq!(p2, "images/logo_1.png");
        assert_eq!(p3, "images/nested_logo.png");
        assert_eq!(std::fs::read(root.join(&p1)).unwrap(), b"first-bytes");
        assert_eq!(std::fs::read(root.join(&p2)).unwrap(), b"first-bytes");

        let _ = std::fs::remove_dir_all(&root);
    }
}
