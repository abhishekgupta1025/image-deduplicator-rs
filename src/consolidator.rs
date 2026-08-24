use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct StorageConsolidator {
    save_mutex: Mutex<()>,
}

impl Default for StorageConsolidator {
    fn default() -> Self {
        Self::new()
    }
}

impl StorageConsolidator {
    pub fn new() -> Self {
        Self {
            save_mutex: Mutex::new(()),
        }
    }

    /// Safely saves a unique image into `images_dir`, handling filename collisions atomically.
    pub fn save_unique(&self, src: &Path, images_dir: &Path, root: &Path) -> String {
        let _guard = self.save_mutex.lock().unwrap();

        let name = src
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let ext = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default();
        let stem = name.strip_suffix(&ext).unwrap_or(&name);

        let mut dest = images_dir.join(&name);
        let mut n = 1;
        while dest.exists() {
            dest = images_dir.join(format!("{stem}_{n}{ext}"));
            n += 1;
        }
        let _ = std::fs::copy(src, &dest);
        dest.strip_prefix(root)
            .unwrap_or(&dest)
            .to_string_lossy()
            .replace('\\', "/")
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
            let sub_dir_name = new_src.replace('/', "_");
            let sub_dir = replaced_dir.join(&sub_dir_name);
            std::fs::create_dir_all(&sub_dir)?;

            let canonical = root.join(new_src);
            if canonical.is_file() {
                let ext = canonical
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default();
                let _ = std::fs::copy(&canonical, sub_dir.join(format!("new_image{ext}")));
            }

            for orig in origs {
                let Some(name) = orig.file_name() else {
                    continue;
                };
                let name = name.to_string_lossy().to_string();
                let ext = Path::new(&name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{e}"))
                    .unwrap_or_default();
                let stem = name.strip_suffix(&ext).unwrap_or(&name);

                let mut dest = sub_dir.join(&name);
                let mut n = 1;
                while dest.exists() {
                    dest = sub_dir.join(format!("{stem}_{n}{ext}"));
                    n += 1;
                }
                if orig.is_file() {
                    let _ = std::fs::copy(orig, &dest);
                }
            }
        }
        Ok(())
    }
}
