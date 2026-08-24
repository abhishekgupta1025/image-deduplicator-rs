use crate::consolidator::StorageConsolidator;
use crate::download;
use crate::engine::{ChecksumFilter, DeduplicationGraph, ImageComparator, YiqPixelComparator};
use crate::model::DecodedImage;
use crate::report::{self, Summary};
use crate::scanner::ProjectScanner;
use anyhow::Result;
use image::RgbaImage;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Core pipeline orchestrator coordinating ingestion, analysis, and consolidation.
pub struct PipelineOrchestrator<C: ImageComparator> {
    scanner: ProjectScanner,
    consolidator: StorageConsolidator,
    comparator: C,
}

impl PipelineOrchestrator<YiqPixelComparator> {
    pub fn new() -> Result<Self> {
        Ok(Self {
            scanner: ProjectScanner::new()?,
            consolidator: StorageConsolidator::new(),
            comparator: YiqPixelComparator::default(),
        })
    }
}

impl<C: ImageComparator> PipelineOrchestrator<C> {
    pub fn with_comparator(comparator: C) -> Result<Self> {
        Ok(Self {
            scanner: ProjectScanner::new()?,
            consolidator: StorageConsolidator::new(),
            comparator,
        })
    }

    pub async fn execute(&self, root: &Path) -> Result<Summary> {
        let start_time = Instant::now();
        let images_dir = root.join("images");
        let images_replaced_dir = root.join("images_replaced");
        let images_downloaded_dir = root.join("images_downloaded");

        for dir in [&images_dir, &images_replaced_dir, &images_downloaded_dir] {
            if dir.exists() {
                std::fs::remove_dir_all(dir)?;
            }
            std::fs::create_dir_all(dir)?;
        }

        // 1. Scan text files for references and URLs
        let (references, text_files) = self.scanner.scan_references(root);
        let mut all_urls: Vec<String> = references
            .iter()
            .filter_map(|r| r.fetch_url.clone())
            .collect();
        all_urls.sort();
        all_urls.dedup();

        println!(
            "Found {} references and {} unique remote URLs across {} files.",
            references.len(),
            all_urls.len(),
            text_files.len()
        );

        // 2. Fetch remote assets asynchronously
        let (url_to_path, failures) =
            download::download_urls(&all_urls, &images_downloaded_dir).await;

        // 3. Build candidate asset index
        let mut all_image_paths = self.scanner.find_local_images(root);
        let mut image_path_set: HashSet<PathBuf> = all_image_paths.iter().cloned().collect();
        let mut file_references: HashMap<PathBuf, Vec<(String, PathBuf)>> = HashMap::new();
        let mut canonical_refs: HashMap<PathBuf, String> = HashMap::new();

        for r in &references {
            let resolved = match &r.fetch_url {
                Some(url) => match url_to_path.get(url) {
                    Some(p) => p.clone(),
                    None => continue,
                },
                None => {
                    let raw = &r.raw_reference;
                    if raw.starts_with('/') {
                        root.join(raw.trim_start_matches('/'))
                    } else {
                        r.source_file.parent().unwrap_or(Path::new(".")).join(raw)
                    }
                }
            };

            if resolved.is_file() && image_path_set.insert(resolved.clone()) {
                all_image_paths.push(resolved.clone());
            }

            if image_path_set.contains(&resolved) {
                canonical_refs
                    .entry(resolved.clone())
                    .or_insert_with(|| r.raw_reference.clone());
                let list = file_references.entry(r.source_file.clone()).or_default();
                if !list
                    .iter()
                    .any(|(orig, p)| *orig == r.raw_reference && *p == resolved)
                {
                    list.push((r.raw_reference.clone(), resolved.clone()));
                }
            }
        }

        if all_image_paths.is_empty() {
            println!("No images discovered to process.");
            for dir in [&images_dir, &images_replaced_dir, &images_downloaded_dir] {
                let _ = std::fs::remove_dir_all(dir);
            }
            return Ok(Summary::default());
        }

        println!("Analyzing {} total image candidates...", all_image_paths.len());

        // 4. Cryptographic pre-filtering
        let hashes = ChecksumFilter::compute_hashes(&all_image_paths);
        let (unique_by_hash, hash_duplicates) = ChecksumFilter::partition_by_hash(&hashes);

        let mut graph = DeduplicationGraph::new();
        for (dup, winner) in hash_duplicates {
            graph.record_duplicate(dup, winner);
        }

        println!(
            "Identified {} byte-identical duplicates; {} candidates remain for pixel inspection.",
            all_image_paths.len() - unique_by_hash.len(),
            unique_by_hash.len()
        );

        // 5. Decode remaining candidates and bucket by dimensions
        let decoded: Vec<Option<DecodedImage>> = unique_by_hash
            .par_iter()
            .map(|&idx| match load_rgba_normalized(&all_image_paths[idx]) {
                Ok(rgba) => {
                    let (width, height) = rgba.dimensions();
                    Some(DecodedImage {
                        asset_id: idx,
                        width,
                        height,
                        rgba,
                    })
                }
                Err(e) => {
                    eprintln!(
                        "  Unable to decode image {}: {e}",
                        all_image_paths[idx].display()
                    );
                    None
                }
            })
            .collect();

        let failed_files = decoded.iter().filter(|d| d.is_none()).count();
        let mut buckets: HashMap<(u32, u32), Vec<DecodedImage>> = HashMap::new();
        for d in decoded.into_iter().flatten() {
            buckets.entry((d.width, d.height)).or_default().push(d);
        }

        let singletons = buckets.values().filter(|b| b.len() == 1).count();
        println!(
            "Partitioned images into {} dimension buckets ({} singletons automatically unique).",
            buckets.len(),
            singletons
        );

        // 6. Spatial comparison within multi-image buckets
        let pixel_comparisons = AtomicUsize::new(0);
        let replacements: Mutex<HashMap<usize, String>> = Mutex::new(HashMap::new());
        let graph_mutex: Mutex<DeduplicationGraph> = Mutex::new(graph);

        buckets.into_par_iter().for_each(|((width, height), bucket)| {
            if bucket.len() == 1 {
                let d = &bucket[0];
                let src = self.consolidator.save_unique(
                    &all_image_paths[d.asset_id],
                    &images_dir,
                    root,
                );
                replacements.lock().unwrap().insert(d.asset_id, src);
                return;
            }

            struct UniqueEntry<'a> {
                asset_id: usize,
                rgba: &'a RgbaImage,
                new_src: String,
            }
            let mut uniques: Vec<UniqueEntry> = Vec::with_capacity(bucket.len());

            for d in &bucket {
                let mut is_dup = false;
                for u in &uniques {
                    pixel_comparisons.fetch_add(1, Ordering::Relaxed);
                    if self.comparator.are_identical(&d.rgba, u.rgba, width, height) {
                        graph_mutex
                            .lock()
                            .unwrap()
                            .record_duplicate(d.asset_id, u.asset_id);
                        replacements
                            .lock()
                            .unwrap()
                            .insert(d.asset_id, u.new_src.clone());
                        is_dup = true;
                        break;
                    }
                }
                if !is_dup {
                    let src = self.consolidator.save_unique(
                        &all_image_paths[d.asset_id],
                        &images_dir,
                        root,
                    );
                    replacements.lock().unwrap().insert(d.asset_id, src.clone());
                    uniques.push(UniqueEntry {
                        asset_id: d.asset_id,
                        rgba: &d.rgba,
                        new_src: src,
                    });
                }
            }
        });

        let pixel_comparisons_count = pixel_comparisons.load(Ordering::Relaxed);
        let mut graph = graph_mutex.into_inner().unwrap();
        let mut replacements = replacements.into_inner().unwrap();

        // 7. Transitive chain flattening
        graph.flatten(all_image_paths.len());
        for (&dup, &winner) in graph.parent_map() {
            if let Some(src) = replacements.get(&winner).cloned() {
                replacements.insert(dup, src);
            }
        }

        // 8. Generate audit report & inspection directory
        let elapsed = start_time.elapsed().as_secs_f64();
        let summary = Summary {
            total_references_found: references.len(),
            total_urls_found: all_urls.len(),
            unique_urls_downloaded: url_to_path.len(),
            failed_downloads: failures.len(),
            total_images_scanned: all_image_paths.len(),
            byte_identical_duplicates: all_image_paths.len() - unique_by_hash.len(),
            pixel_comparisons_performed: pixel_comparisons_count,
            failed_files,
            time_elapsed_seconds: (elapsed * 100.0).round() / 100.0,
            ..Default::default()
        };

        let report = report::build(
            root,
            summary,
            &failures,
            &file_references,
            &canonical_refs,
            &replacements,
            graph.parent_map(),
            &all_image_paths,
        );

        report.write(root.join("image_replacements.json"))?;

        self.consolidator.generate_inspection_dirs(
            root,
            &images_replaced_dir,
            &all_image_paths,
            &replacements,
        )?;

        if images_downloaded_dir.exists() {
            let _ = std::fs::remove_dir_all(&images_downloaded_dir);
        }

        Ok(report.summary)
    }
}

pub async fn run(root: &Path) -> Result<Summary> {
    let orchestrator = PipelineOrchestrator::new()?;
    orchestrator.execute(root).await
}

fn load_rgba_normalized(path: &Path) -> Result<RgbaImage> {
    let img = image::open(path)?;
    Ok(img.to_rgba8())
}
