use crate::consolidator::StorageConsolidator;
use crate::download;
use crate::engine::{ChecksumFilter, DeduplicationGraph, ImageComparator, YiqPixelComparator};
use crate::report::{self, Summary};
use crate::scanner::ProjectScanner;
use anyhow::Result;
use image::RgbaImage;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const MANAGED_DIR_MARKER: &str = ".image-dedup-managed";

struct CollectedCandidates {
    all_image_paths: Vec<PathBuf>,
    file_references: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    canonical_refs: HashMap<PathBuf, String>,
    total_references: usize,
    total_urls: usize,
    unique_urls_downloaded: usize,
    failures: Vec<(String, String)>,
}

struct BucketedAssets {
    hash_only_winners: Vec<usize>,
    dimension_buckets: BTreeMap<(u32, u32), Vec<usize>>,
    failed_files: usize,
}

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
        let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let (images_dir, images_replaced_dir, images_downloaded_dir) =
            prepare_output_dirs(&canonical_root)?;

        let candidates = self
            .collect_candidates(&canonical_root, &images_downloaded_dir)
            .await?;

        if candidates.all_image_paths.is_empty() {
            println!("No images discovered to process.");
            for dir in [&images_dir, &images_replaced_dir, &images_downloaded_dir] {
                let _ = std::fs::remove_dir_all(dir);
            }
            return Ok(Summary::default());
        }

        println!(
            "Analyzing {} total image candidates...",
            candidates.all_image_paths.len()
        );

        let (mut graph, unique_by_hash, byte_identical_duplicates) =
            filter_by_hash(&candidates.all_image_paths);

        println!(
            "Identified {} byte-identical duplicates; {} candidates remain for pixel inspection.",
            byte_identical_duplicates,
            unique_by_hash.len()
        );

        let bucketed = bucket_by_dimensions(&candidates.all_image_paths, &unique_by_hash);
        let singletons = bucketed
            .dimension_buckets
            .values()
            .filter(|b| b.len() == 1)
            .count();
        println!(
            "Partitioned images into {} dimension buckets ({} singletons, {} hash-only SVG assets).",
            bucketed.dimension_buckets.len(),
            singletons,
            bucketed.hash_only_winners.len()
        );

        let (winner_ids, pixel_comparisons_count, decode_failures) = self.compare_buckets(
            &candidates.all_image_paths,
            bucketed.dimension_buckets,
            bucketed.hash_only_winners,
            &mut graph,
        );

        let replacements = self.consolidate_outputs(
            &canonical_root,
            &images_dir,
            &candidates.all_image_paths,
            &mut graph,
            winner_ids,
        )?;

        let elapsed = start_time.elapsed().as_secs_f64();
        let summary = Summary {
            total_references_found: candidates.total_references,
            total_urls_found: candidates.total_urls,
            unique_urls_downloaded: candidates.unique_urls_downloaded,
            failed_downloads: candidates.failures.len(),
            total_images_scanned: candidates.all_image_paths.len(),
            byte_identical_duplicates,
            pixel_comparisons_performed: pixel_comparisons_count,
            failed_files: bucketed.failed_files + decode_failures,
            time_elapsed_seconds: (elapsed * 100.0).round() / 100.0,
            ..Default::default()
        };

        let report = report::build(
            &canonical_root,
            summary,
            &candidates.failures,
            &candidates.file_references,
            &candidates.canonical_refs,
            &replacements,
            graph.parent_map(),
            &candidates.all_image_paths,
        );

        report.write(canonical_root.join("image_replacements.json"))?;

        self.consolidator.generate_inspection_dirs(
            &canonical_root,
            &images_replaced_dir,
            &candidates.all_image_paths,
            &replacements,
        )?;

        if images_downloaded_dir.exists() {
            let _ = std::fs::remove_dir_all(&images_downloaded_dir);
        }

        Ok(report.summary)
    }

    async fn collect_candidates(
        &self,
        root: &Path,
        images_downloaded_dir: &Path,
    ) -> Result<CollectedCandidates> {
        let (references, text_files) = self.scanner.scan_references(root).await;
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

        let (url_to_path, failures) =
            download::download_urls(&all_urls, images_downloaded_dir).await?;
        let canonical_url_map: HashMap<String, PathBuf> = url_to_path
            .into_iter()
            .map(|(url, p)| (url, canonicalize_or_keep(p)))
            .collect();
        let unique_urls_downloaded = canonical_url_map.len();

        let mut all_image_paths: Vec<PathBuf> = self
            .scanner
            .find_local_images(root)
            .into_iter()
            .map(canonicalize_or_keep)
            .collect();
        all_image_paths.sort();
        all_image_paths.dedup();

        let mut image_path_set: HashSet<PathBuf> = all_image_paths.iter().cloned().collect();
        let mut file_references: HashMap<PathBuf, Vec<(String, PathBuf)>> = HashMap::new();
        let mut canonical_refs: HashMap<PathBuf, String> = HashMap::new();

        for r in &references {
            let resolved = match &r.fetch_url {
                Some(url) => match canonical_url_map.get(url) {
                    Some(p) => p.clone(),
                    None => continue,
                },
                None => {
                    let raw = &r.raw_reference;
                    let joined = if raw.starts_with('/') {
                        root.join(raw.trim_start_matches('/'))
                    } else {
                        r.source_file.parent().unwrap_or(Path::new(".")).join(raw)
                    };
                    canonicalize_or_keep(joined)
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
                    list.push((r.raw_reference.clone(), resolved));
                }
            }
        }

        Ok(CollectedCandidates {
            all_image_paths,
            file_references,
            canonical_refs,
            total_references: references.len(),
            total_urls: all_urls.len(),
            unique_urls_downloaded,
            failures,
        })
    }

    fn compare_buckets(
        &self,
        all_image_paths: &[PathBuf],
        dimension_buckets: BTreeMap<(u32, u32), Vec<usize>>,
        hash_only_winners: Vec<usize>,
        graph: &mut DeduplicationGraph,
    ) -> (Vec<usize>, usize, usize) {
        let mut winner_ids = hash_only_winners;
        let mut multi_buckets = Vec::new();

        for (dims, bucket) in dimension_buckets {
            if bucket.len() == 1 {
                winner_ids.push(bucket[0]);
            } else {
                multi_buckets.push((dims, bucket));
            }
        }

        let pixel_comparisons = AtomicUsize::new(0);
        let decode_failures = AtomicUsize::new(0);
        let graph_mutex = Mutex::new(std::mem::take(graph));
        let multi_winners = Mutex::new(Vec::new());

        multi_buckets.into_par_iter().for_each(|((width, height), bucket)| {
            let decoded_bucket: Vec<(usize, RgbaImage)> = bucket
                .par_iter()
                .filter_map(|&asset_id| match load_rgba_normalized(&all_image_paths[asset_id]) {
                    Ok(rgba) => Some((asset_id, rgba)),
                    Err(e) => {
                        eprintln!(
                            "  Unable to decode image {}: {e}",
                            all_image_paths[asset_id].display()
                        );
                        decode_failures.fetch_add(1, Ordering::Relaxed);
                        None
                    }
                })
                .collect();

            struct UniqueEntry {
                asset_id: usize,
                rgba: RgbaImage,
            }
            let mut uniques: Vec<UniqueEntry> = Vec::with_capacity(decoded_bucket.len());

            for (asset_id, rgba) in decoded_bucket {
                let mut is_dup = false;
                for u in &uniques {
                    pixel_comparisons.fetch_add(1, Ordering::Relaxed);
                    if self.comparator.are_identical(&rgba, &u.rgba, width, height) {
                        graph_mutex
                            .lock()
                            .unwrap()
                            .record_duplicate(asset_id, u.asset_id);
                        is_dup = true;
                        break;
                    }
                }
                if !is_dup {
                    uniques.push(UniqueEntry { asset_id, rgba });
                }
            }

            let mut locked_winners = multi_winners.lock().unwrap();
            for u in uniques {
                locked_winners.push(u.asset_id);
            }
        });

        *graph = graph_mutex.into_inner().unwrap();
        winner_ids.extend(multi_winners.into_inner().unwrap());

        (
            winner_ids,
            pixel_comparisons.load(Ordering::Relaxed),
            decode_failures.load(Ordering::Relaxed),
        )
    }

    fn consolidate_outputs(
        &self,
        root: &Path,
        images_dir: &Path,
        all_image_paths: &[PathBuf],
        graph: &mut DeduplicationGraph,
        mut winner_ids: Vec<usize>,
    ) -> Result<HashMap<usize, String>> {
        winner_ids.sort_unstable();
        winner_ids.dedup();

        let mut replacements = HashMap::new();
        for winner_id in winner_ids {
            let src = self
                .consolidator
                .save_unique(&all_image_paths[winner_id], images_dir, root)?;
            replacements.insert(winner_id, src);
        }

        graph.flatten(all_image_paths.len());
        for (&dup, &winner) in graph.parent_map() {
            if let Some(src) = replacements.get(&winner).cloned() {
                replacements.insert(dup, src);
            }
        }

        Ok(replacements)
    }
}

pub async fn run(root: &Path) -> Result<Summary> {
    let orchestrator = PipelineOrchestrator::new()?;
    orchestrator.execute(root).await
}

fn prepare_output_dirs(root: &Path) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let images_dir = root.join("images");
    let images_replaced_dir = root.join("images_replaced");
    let images_downloaded_dir = root.join("images_downloaded");

    if images_dir.exists() {
        let marker = images_dir.join(MANAGED_DIR_MARKER);
        let is_empty = std::fs::read_dir(&images_dir)?.next().is_none();
        if !is_empty && !marker.exists() {
            anyhow::bail!(
                "Refusing to overwrite non-empty unmanaged 'images/' directory at {}. Move or delete existing files first.",
                images_dir.display()
            );
        }
        std::fs::remove_dir_all(&images_dir)?;
    }

    for dir in [&images_replaced_dir, &images_downloaded_dir] {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
    }

    for dir in [&images_dir, &images_replaced_dir, &images_downloaded_dir] {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(images_dir.join(MANAGED_DIR_MARKER), b"")?;

    Ok((images_dir, images_replaced_dir, images_downloaded_dir))
}

fn filter_by_hash(all_image_paths: &[PathBuf]) -> (DeduplicationGraph, Vec<usize>, usize) {
    let hashes = ChecksumFilter::compute_hashes(all_image_paths);
    let (unique_by_hash, hash_duplicates) = ChecksumFilter::partition_by_hash(&hashes);

    let mut graph = DeduplicationGraph::with_capacity(all_image_paths.len());
    for (dup, winner) in hash_duplicates {
        graph.record_duplicate(dup, winner);
    }

    let byte_identical_duplicates = all_image_paths.len() - unique_by_hash.len();
    (graph, unique_by_hash, byte_identical_duplicates)
}

fn bucket_by_dimensions(all_image_paths: &[PathBuf], unique_by_hash: &[usize]) -> BucketedAssets {
    enum Inspection {
        Svg(usize),
        Dims(usize, (u32, u32)),
        Failed,
    }

    let inspected: Vec<Inspection> = unique_by_hash
        .par_iter()
        .map(|&idx| {
            let path = &all_image_paths[idx];
            if is_svg(path) {
                return Inspection::Svg(idx);
            }
            match image::image_dimensions(path) {
                Ok(dims) => Inspection::Dims(idx, dims),
                Err(e) => {
                    eprintln!("  Unable to inspect image {}: {e}", path.display());
                    Inspection::Failed
                }
            }
        })
        .collect();

    let mut hash_only_winners = Vec::new();
    let mut dimension_buckets: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    let mut failed_files = 0;

    for item in inspected {
        match item {
            Inspection::Svg(idx) => hash_only_winners.push(idx),
            Inspection::Dims(idx, dims) => dimension_buckets.entry(dims).or_default().push(idx),
            Inspection::Failed => failed_files += 1,
        }
    }

    BucketedAssets {
        hash_only_winners,
        dimension_buckets,
        failed_files,
    }
}

fn canonicalize_or_keep(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

fn is_svg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

fn load_rgba_normalized(path: &Path) -> Result<RgbaImage> {
    let img = image::open(path)?;
    Ok(img.to_rgba8())
}
