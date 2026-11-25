use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Clone, Debug, PartialEq)]
pub struct Summary {
    #[serde(rename = "totalReferencesFound")]
    pub total_references_found: usize,
    #[serde(rename = "totalUrlsFound")]
    pub total_urls_found: usize,
    #[serde(rename = "uniqueUrlsDownloaded")]
    pub unique_urls_downloaded: usize,
    #[serde(rename = "failedDownloads")]
    pub failed_downloads: usize,
    #[serde(rename = "totalImagesScanned")]
    pub total_images_scanned: usize,
    #[serde(rename = "byteIdenticalDuplicates")]
    pub byte_identical_duplicates: usize,
    #[serde(rename = "pixelComparisonsPerformed")]
    pub pixel_comparisons_performed: usize,
    #[serde(rename = "uniqueImages")]
    pub unique_images: usize,
    #[serde(rename = "totalDuplicatesFound")]
    pub total_duplicates_found: usize,
    #[serde(rename = "failedFiles")]
    pub failed_files: usize,
    #[serde(rename = "timeElapsedSeconds")]
    pub time_elapsed_seconds: f64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CodeUpdate {
    #[serde(rename = "replaceWith")]
    pub replace_with: String,
    #[serde(rename = "originalReferences")]
    pub original_references: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Report {
    pub summary: Summary,
    #[serde(rename = "failedDownloadUrls")]
    pub failed_download_urls: Vec<FailedUrl>,
    #[serde(rename = "codeUpdates")]
    pub code_updates: BTreeMap<String, Vec<CodeUpdate>>,
    #[serde(rename = "generalReplacements")]
    pub general_replacements: BTreeMap<String, String>,
    #[serde(rename = "filesToDelete")]
    pub files_to_delete: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct FailedUrl {
    pub url: String,
    pub error: String,
}

#[allow(clippy::too_many_arguments)]
pub fn build(
    root: &Path,
    mut summary: Summary,
    failures: &[(String, String)],
    file_references: &HashMap<PathBuf, Vec<(String, PathBuf)>>,
    canonical_refs: &HashMap<PathBuf, String>,
    replacements: &HashMap<usize, String>,
    duplicate_of: &HashMap<usize, usize>,
    all_paths: &[PathBuf],
) -> Report {
    let unique_count = replacements
        .values()
        .collect::<std::collections::HashSet<_>>()
        .len();
    summary.unique_images = unique_count;
    summary.total_duplicates_found = duplicate_of.len();

    let path_to_idx: HashMap<&Path, usize> = all_paths
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_path(), i))
        .collect();

    let mut code_updates: BTreeMap<String, Vec<CodeUpdate>> = BTreeMap::new();
    for (file, refs) in file_references {
        let rel_file = rel(root, file);
        let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

        for (orig_ref, abs_path) in refs {
            let Some(&idx) = path_to_idx.get(abs_path.as_path()) else {
                continue;
            };
            let mut winner = idx;
            while let Some(&next) = duplicate_of.get(&winner) {
                if next == winner {
                    break;
                }
                winner = next;
            }

            let canonical = canonical_refs
                .get(&all_paths[winner])
                .cloned()
                .unwrap_or_else(|| orig_ref.clone());

            if &canonical != orig_ref {
                grouped.entry(canonical).or_default().insert(orig_ref.clone());
            }
        }

        if !grouped.is_empty() {
            let updates = grouped
                .into_iter()
                .map(|(replace_with, original_references)| CodeUpdate {
                    replace_with,
                    original_references: original_references.into_iter().collect(),
                })
                .collect();
            code_updates.insert(rel_file, updates);
        }
    }

    let mut general_replacements: BTreeMap<String, String> = BTreeMap::new();
    for (i, p) in all_paths.iter().enumerate() {
        if let Some(src) = replacements.get(&i) {
            general_replacements.insert(rel(root, p), src.clone());
        }
    }

    let mut files_to_delete: Vec<String> = all_paths
        .iter()
        .enumerate()
        .filter_map(|(i, p)| replacements.get(&i).map(|_| rel(root, p)))
        .collect();
    files_to_delete.sort();
    files_to_delete.dedup();

    Report {
        summary,
        failed_download_urls: failures
            .iter()
            .map(|(u, e)| FailedUrl {
                url: u.clone(),
                error: e.clone(),
            })
            .collect(),
        code_updates,
        general_replacements,
        files_to_delete,
    }
}

impl Report {
    pub fn write(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

pub fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn print_summary(summary: &Summary, elapsed: f64) {
    println!("\n========== Summary ==========");
    println!(
        "Total images scanned:        {}",
        summary.total_images_scanned
    );
    println!(
        "Byte-identical duplicates:   {}",
        summary.byte_identical_duplicates
    );
    println!(
        "Pixel comparisons performed: {}",
        summary.pixel_comparisons_performed
    );
    println!("Unique images:               {}", summary.unique_images);
    println!(
        "Total duplicates found:      {}",
        summary.total_duplicates_found
    );
    if summary.failed_files > 0 {
        println!("Failed to process:           {}", summary.failed_files);
    }
    if summary.failed_downloads > 0 {
        println!("Failed downloads:            {}", summary.failed_downloads);
    }
    println!("Time elapsed:                {elapsed:.2}s");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_report_building_and_grouping() {
        let root = PathBuf::from("/test/project");
        let path1 = root.join("assets/img1.png");
        let path2 = root.join("assets/img2.png");
        let path3 = root.join("assets/img3.png");
        let all_paths = vec![path1.clone(), path2.clone(), path3.clone()];

        let mut file_references = HashMap::new();
        file_references.insert(
            root.join("index.html"),
            vec![
                ("assets/img1.png".to_string(), path1.clone()),
                ("assets/img2.png".to_string(), path2.clone()),
                ("assets/img3.png".to_string(), path3.clone()),
            ],
        );

        let mut canonical_refs = HashMap::new();
        canonical_refs.insert(path1.clone(), "assets/img1.png".to_string());
        canonical_refs.insert(path2.clone(), "assets/img2.png".to_string());
        canonical_refs.insert(path3.clone(), "assets/img3.png".to_string());

        let mut duplicate_of = HashMap::new();
        duplicate_of.insert(1, 0); // img2 is dup of img1
        duplicate_of.insert(2, 0); // img3 is dup of img1

        let mut replacements = HashMap::new();
        replacements.insert(0, "images/img1.png".to_string());
        replacements.insert(1, "images/img1.png".to_string());
        replacements.insert(2, "images/img1.png".to_string());

        let summary = Summary {
            total_images_scanned: 3,
            ..Default::default()
        };

        let report = build(
            &root,
            summary,
            &[],
            &file_references,
            &canonical_refs,
            &replacements,
            &duplicate_of,
            &all_paths,
        );

        assert_eq!(report.summary.unique_images, 1);
        assert_eq!(report.summary.total_duplicates_found, 2);

        let updates = report.code_updates.get("index.html").unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].replace_with, "assets/img1.png");
        assert_eq!(
            updates[0].original_references,
            vec!["assets/img2.png".to_string(), "assets/img3.png".to_string()]
        );
    }
}
