use crate::config;
use crate::download;
use crate::report::{self, Summary};
use anyhow::Result;
use image::RgbaImage;
use rayon::prelude::*;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

pub async fn run(root: &Path) -> Result<Summary> {
    let start_time = Instant::now();
    let images_dir = root.join("images");
    let images_replaced_dir = root.join("images_replaced");
    let images_downloaded_dir = root.join("images_downloaded");

    // Fresh output dirs
    for dir in [&images_dir, &images_replaced_dir, &images_downloaded_dir] {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        std::fs::create_dir_all(dir)?;
    }

    // ---------- Phase 0: scan text files & download URLs ----------
    println!("\nPhase 0: Scanning text files and downloading remote URLs...");
    // (?i) for case-insensitive matching (.png, .PNG, .jpg, .JPG, .jpeg, etc.)
    let img_ref_regex = Regex::new(
        r#"(?i)(?:['"(])((?:https?:[\\/]+|\.{0,2}[\\/]*)[a-zA-Z0-9_\-/ .:%\\]+\.(?:png|jpg|jpeg|webp|gif|svg|tiff|bmp)(?:\\*[\?&][a-zA-Z0-9_\-=&.%]*)?)(?:\\*['")])"#,
    )?;

    let text_files = find_text_files(root);
    let mut total_references = 0usize;
    let mut all_urls: Vec<String> = Vec::new();
    let mut file_references: HashMap<PathBuf, Vec<(String, PathBuf)>> = HashMap::new();
    let mut canonical_refs: HashMap<PathBuf, String> = HashMap::new();

    struct RefEntry {
        original_ref: String,
        fetch_url: Option<String>,
        source_file: PathBuf,
    }
    let mut entries: Vec<RefEntry> = Vec::new();

    for tf in &text_files {
        let content = match std::fs::read_to_string(tf) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Error reading {}: {e}", tf.display());
                continue;
            }
        };
        for cap in img_ref_regex.captures_iter(&content) {
            total_references += 1;
            let orig = cap[1].to_string();
            if orig.starts_with("http") {
                let clean = orig.replace('\\', "");
                all_urls.push(clean.clone());
                entries.push(RefEntry {
                    original_ref: orig,
                    fetch_url: Some(clean),
                    source_file: tf.clone(),
                });
            } else {
                entries.push(RefEntry {
                    original_ref: orig,
                    fetch_url: None,
                    source_file: tf.clone(),
                });
            }
        }
    }

    all_urls.sort();
    all_urls.dedup();
    println!(
        "  Found {total_references} references, {} unique URLs",
        all_urls.len()
    );

    let (url_to_path, failures) = download::download_urls(&all_urls, &images_downloaded_dir).await;

    let mut all_image_paths: Vec<PathBuf> = find_image_files(root);
    let mut image_path_set: HashSet<PathBuf> = all_image_paths.iter().cloned().collect();

    for e in &entries {
        let resolved: PathBuf = match &e.fetch_url {
            Some(url) => match url_to_path.get(url) {
                Some(p) => p.clone(),
                None => continue,
            },
            None => {
                let raw = &e.original_ref;
                if raw.starts_with('/') {
                    root.join(raw.trim_start_matches('/'))
                } else {
                    e.source_file.parent().unwrap_or(Path::new(".")).join(raw)
                }
            }
        };

        if resolved.is_file() && image_path_set.insert(resolved.clone()) {
            all_image_paths.push(resolved.clone());
        }

        if image_path_set.contains(&resolved) {
            canonical_refs
                .entry(resolved.clone())
                .or_insert_with(|| e.original_ref.clone());
            let list = file_references.entry(e.source_file.clone()).or_default();
            if !list
                .iter()
                .any(|(r, p)| *r == e.original_ref && *p == resolved)
            {
                list.push((e.original_ref.clone(), resolved.clone()));
            }
        }
    }

    if all_image_paths.is_empty() {
        println!("No images found to process.");
        for dir in [&images_dir, &images_replaced_dir, &images_downloaded_dir] {
            let _ = std::fs::remove_dir_all(dir);
        }
        return Ok(Summary::default());
    }

    println!("\nFound {} images to analyze.", all_image_paths.len());

    // ---------- Phase 1: SHA256 hash dedup ----------
    println!("Phase 1: Hash-based deduplication (byte-identical files)...");
    let hashes: Vec<Option<[u8; 32]>> = all_image_paths
        .par_iter()
        .map(|p| {
            std::fs::read(p).ok().map(|data| {
                let mut h = Sha256::new();
                h.update(&data);
                h.finalize().into()
            })
        })
        .collect();

    let mut hashmap: HashMap<[u8; 32], usize> = HashMap::new();
    let mut duplicate_of: HashMap<usize, usize> = HashMap::new(); // dup_idx -> winner_idx
    let mut hash_duplicates_count = 0usize;
    let mut unique_by_hash: Vec<usize> = Vec::new();

    for (i, h) in hashes.iter().enumerate() {
        match h {
            Some(hash) => match hashmap.get(hash) {
                Some(&winner) => {
                    duplicate_of.insert(i, winner);
                    hash_duplicates_count += 1;
                }
                None => {
                    hashmap.insert(*hash, i);
                    unique_by_hash.push(i);
                }
            },
            None => unique_by_hash.push(i),
        }
    }
    println!(
        "  -> {} byte-identical duplicates found instantly.",
        hash_duplicates_count
    );
    println!(
        "  -> {} files remain for pixel comparison.\n",
        unique_by_hash.len()
    );

    // ---------- Phase 2: decode & dimension bucketing ----------
    println!("Phase 2: Decoding images and bucketing by dimensions...");
    struct Decoded {
        idx: usize,
        width: u32,
        height: u32,
        rgba: RgbaImage,
    }

    let decoded: Vec<Option<Decoded>> = unique_by_hash
        .par_iter()
        .map(|&i| match load_rgba_normalized(&all_image_paths[i]) {
            Ok(rgba) => {
                let (width, height) = rgba.dimensions();
                Some(Decoded {
                    idx: i,
                    width,
                    height,
                    rgba,
                })
            }
            Err(e) => {
                eprintln!(
                    "  Failed to decode image {}: {e}",
                    all_image_paths[i].display()
                );
                None
            }
        })
        .collect();

    let failed_files: Vec<usize> = decoded
        .iter()
        .enumerate()
        .filter(|(_, d)| d.is_none())
        .map(|(pos, _)| unique_by_hash[pos])
        .collect();

    let mut buckets: HashMap<(u32, u32), Vec<Decoded>> = HashMap::new();
    for d in decoded.into_iter().flatten() {
        buckets.entry((d.width, d.height)).or_default().push(d);
    }
    println!(
        "  -> {} dimension buckets ({} singleton).\n",
        buckets.len(),
        buckets.values().filter(|b| b.len() == 1).count()
    );

    // ---------- Phase 3: pixel comparison within buckets ----------
    println!("Phase 3: Pixel-by-pixel comparison within dimension buckets...");
    let pixel_comparisons = AtomicUsize::new(0);

    let replacements: Mutex<HashMap<usize, String>> = Mutex::new(HashMap::new());
    let duplicate_of_mutex: Mutex<HashMap<usize, usize>> = Mutex::new(duplicate_of);
    let save_mutex = Mutex::new(());

    buckets.into_par_iter().for_each(|((width, height), bucket)| {
        if bucket.len() == 1 {
            let d = &bucket[0];
            let src = save_unique(&all_image_paths[d.idx], &images_dir, root, &save_mutex);
            replacements.lock().unwrap().insert(d.idx, src);
            return;
        }

        struct UniqueEntry<'a> {
            idx: usize,
            rgba: &'a RgbaImage,
            new_src: String,
        }
        let mut uniques: Vec<UniqueEntry> = Vec::with_capacity(bucket.len());

        for d in &bucket {
            let mut is_dup = false;
            for u in &uniques {
                pixel_comparisons.fetch_add(1, Ordering::Relaxed);
                if pixelmatch_diff_zero(&d.rgba, u.rgba, width, height, 0.1) {
                    duplicate_of_mutex.lock().unwrap().insert(d.idx, u.idx);
                    replacements
                        .lock()
                        .unwrap()
                        .insert(d.idx, u.new_src.clone());
                    is_dup = true;
                    break;
                }
            }
            if !is_dup {
                let src = save_unique(&all_image_paths[d.idx], &images_dir, root, &save_mutex);
                replacements.lock().unwrap().insert(d.idx, src.clone());
                uniques.push(UniqueEntry {
                    idx: d.idx,
                    rgba: &d.rgba,
                    new_src: src,
                });
            }
        }
    });

    let pixel_comparisons_count = pixel_comparisons.load(Ordering::Relaxed);
    let mut duplicate_of = duplicate_of_mutex.into_inner().unwrap();
    let mut replacements = replacements.into_inner().unwrap();

    // ---------- Phase 4: resolve transitive duplicate chains ----------
    println!("\nPhase 4: Resolving hash-based duplicates...");
    for i in 0..all_image_paths.len() {
        if duplicate_of.contains_key(&i) {
            let mut winner = i;
            let mut visited = HashSet::new();
            visited.insert(winner);
            while let Some(&next) = duplicate_of.get(&winner) {
                if !visited.insert(next) {
                    break; // break cycle if any
                }
                winner = next;
            }
            duplicate_of.insert(i, winner);
            if let Some(src) = replacements.get(&winner).cloned() {
                replacements.insert(i, src);
            }
        }
    }

    // ---------- Phase 5: report and inspection directory ----------
    println!("\nPhase 5: Generating report and inspection directory...");
    let elapsed = start_time.elapsed().as_secs_f64();

    let summary = Summary {
        total_references_found: total_references,
        total_urls_found: all_urls.len(),
        unique_urls_downloaded: url_to_path.len(),
        failed_downloads: failures.len(),
        total_images_scanned: all_image_paths.len(),
        byte_identical_duplicates: hash_duplicates_count,
        pixel_comparisons_performed: pixel_comparisons_count,
        failed_files: failed_files.len(),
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
        &duplicate_of,
        &all_image_paths,
    );

    report.write(root.join("image_replacements.json"))?;

    build_inspection_dirs(
        root,
        &images_replaced_dir,
        &all_image_paths,
        &replacements,
    )?;

    // Cleanup temporary downloaded images folder
    if images_downloaded_dir.exists() {
        let _ = std::fs::remove_dir_all(&images_downloaded_dir);
    }

    Ok(report.summary)
}

fn load_rgba_normalized(path: &Path) -> Result<RgbaImage> {
    let img = image::open(path)?;
    Ok(img.to_rgba8())
}

/// Pixel comparison matching pixelmatch with threshold.
/// Returns true if images have diff == 0 (all pixels match within threshold).
pub fn pixelmatch_diff_zero(
    a: &RgbaImage,
    b: &RgbaImage,
    width: u32,
    height: u32,
    threshold: f64,
) -> bool {
    let a_bytes = a.as_raw();
    let b_bytes = b.as_raw();

    if a_bytes.len() != b_bytes.len() || a_bytes.len() != (width * height * 4) as usize {
        return false;
    }

    // Fast-path: exact byte identity
    if a_bytes == b_bytes {
        return true;
    }

    let max_delta = 35215.0 * threshold * threshold;

    for i in (0..a_bytes.len()).step_by(4) {
        let r1 = a_bytes[i];
        let g1 = a_bytes[i + 1];
        let b1 = a_bytes[i + 2];
        let a1 = a_bytes[i + 3];

        let r2 = b_bytes[i];
        let g2 = b_bytes[i + 1];
        let b2 = b_bytes[i + 2];
        let a2 = b_bytes[i + 3];

        if r1 == r2 && g1 == g2 && b1 == b2 && a1 == a2 {
            continue;
        }

        let alpha1 = a1 as f64 / 255.0;
        let alpha2 = a2 as f64 / 255.0;

        let pr1 = r1 as f64 * alpha1 + 255.0 * (1.0 - alpha1);
        let pg1 = g1 as f64 * alpha1 + 255.0 * (1.0 - alpha1);
        let pb1 = b1 as f64 * alpha1 + 255.0 * (1.0 - alpha1);

        let pr2 = r2 as f64 * alpha2 + 255.0 * (1.0 - alpha2);
        let pg2 = g2 as f64 * alpha2 + 255.0 * (1.0 - alpha2);
        let pb2 = b2 as f64 * alpha2 + 255.0 * (1.0 - alpha2);

        let y1 = pr1 * 0.29889531 + pg1 * 0.58662247 + pb1 * 0.11448223;
        let i1 = pr1 * 0.59597799 - pg1 * 0.27417610 - pb1 * 0.32180189;
        let q1 = pr1 * 0.21147017 - pg1 * 0.52261711 + pb1 * 0.31114694;

        let y2 = pr2 * 0.29889531 + pg2 * 0.58662247 + pb2 * 0.11448223;
        let i2 = pr2 * 0.59597799 - pg2 * 0.27417610 - pb2 * 0.32180189;
        let q2 = pr2 * 0.21147017 - pg2 * 0.52261711 + pb2 * 0.31114694;

        let dy = y1 - y2;
        let di = i1 - i2;
        let dq = q1 - q2;

        let delta = 0.5053 * dy * dy + 0.299 * di * di + 0.1957 * dq * dq;

        if delta > max_delta {
            return false;
        }
    }

    true
}

fn save_unique(
    src: &Path,
    images_dir: &Path,
    root: &Path,
    save_mutex: &Mutex<()>,
) -> String {
    let _guard = save_mutex.lock().unwrap();

    let name = src
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let ext = std::path::Path::new(&name)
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

fn build_inspection_dirs(
    root: &Path,
    replaced_dir: &Path,
    all_paths: &[PathBuf],
    replacements: &HashMap<usize, String>,
) -> Result<()> {
    use std::collections::BTreeMap;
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

        // Copy the unique image itself as "new_image<ext>"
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
            let ext = std::path::Path::new(&name)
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

fn walk(root: &Path, filter: impl Fn(&Path) -> bool + Sync) -> Vec<PathBuf> {
    walkdir::WalkDir::new(root)
        .max_depth(usize::MAX)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                if config::skip_dirs().contains(name.as_str()) {
                    return false;
                }
                if name.starts_with('.') {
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

fn find_image_files(root: &Path) -> Vec<PathBuf> {
    let mut v = walk(root, |p| config::is_image_file(&p.to_string_lossy()));
    for ext in config::INCLUDE_EXTERNAL_PATHS {
        let p = PathBuf::from(ext);
        if p.is_dir() {
            v.extend(walk(&p, |p| config::is_image_file(&p.to_string_lossy())));
        }
    }
    v.sort();
    v.dedup();
    v
}

fn find_text_files(root: &Path) -> Vec<PathBuf> {
    let mut v = walk(root, |p| {
        config::is_text_file(&p.file_name().unwrap_or_default().to_string_lossy())
    });
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pixelmatch_diff_zero_identical() {
        let mut img1 = RgbaImage::new(10, 10);
        let mut img2 = RgbaImage::new(10, 10);
        for x in 0..10 {
            for y in 0..10 {
                img1.put_pixel(x, y, image::Rgba([100, 150, 200, 255]));
                img2.put_pixel(x, y, image::Rgba([100, 150, 200, 255]));
            }
        }
        assert!(pixelmatch_diff_zero(&img1, &img2, 10, 10, 0.1));
    }

    #[test]
    fn test_pixelmatch_diff_zero_small_delta() {
        let mut img1 = RgbaImage::new(10, 10);
        let mut img2 = RgbaImage::new(10, 10);
        for x in 0..10 {
            for y in 0..10 {
                img1.put_pixel(x, y, image::Rgba([100, 150, 200, 255]));
                // slight color difference (within 0.1 threshold)
                img2.put_pixel(x, y, image::Rgba([101, 150, 199, 255]));
            }
        }
        assert!(pixelmatch_diff_zero(&img1, &img2, 10, 10, 0.1));
    }

    #[test]
    fn test_pixelmatch_diff_zero_large_delta() {
        let mut img1 = RgbaImage::new(10, 10);
        let mut img2 = RgbaImage::new(10, 10);
        for x in 0..10 {
            for y in 0..10 {
                img1.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
                img2.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        assert!(!pixelmatch_diff_zero(&img1, &img2, 10, 10, 0.1));
    }

    #[test]
    fn test_img_ref_regex_matching() {
        let regex = Regex::new(
            r#"(?i)(?:['"(])((?:https?:[\\/]+|\.{0,2}[\\/]*)[a-zA-Z0-9_\-/ .:%\\]+\.(?:png|jpg|jpeg|webp|gif|svg|tiff|bmp)(?:\\*[\?&][a-zA-Z0-9_\-=&.%]*)?)(?:\\*['")])"#,
        ).unwrap();

        let text = r#"
            <img src="https:\/\/offee.online\/test\/img1.PNG">
            <img src="https:\/\/offee.online\/test\/img2.JPG">
            <img src="./assets/logo.webp?version=2">
            <img src="/static/header.jpeg">
        "#;

        let matches: Vec<String> = regex
            .captures_iter(text)
            .map(|c| c[1].to_string())
            .collect();

        assert_eq!(matches.len(), 4);
        assert_eq!(matches[0], r#"https:\/\/offee.online\/test\/img1.PNG"#);
        assert_eq!(matches[1], r#"https:\/\/offee.online\/test\/img2.JPG"#);
        assert_eq!(matches[2], r#"./assets/logo.webp?version=2"#);
        assert_eq!(matches[3], r#"/static/header.jpeg"#);
    }
}
