use image::{ImageBuffer, Rgba};
use image_deduplicator::engine::{DeduplicationGraph, ImageComparator, YiqPixelComparator};
use image_deduplicator::report::{build, rel, Summary};
use std::collections::HashMap;
use std::path::PathBuf;

#[test]
fn test_pixelmatch_threshold_matrix() {
    let cmp = YiqPixelComparator::default();
    let width = 50;
    let height = 50;
    let mut base: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::new(width, height);
    for pixel in base.pixels_mut() {
        *pixel = Rgba([120, 140, 160, 255]);
    }

    // Exact clone
    let clone = base.clone();
    assert!(cmp.are_identical(&base, &clone, width, height));

    // Slight shift within 0.1 threshold (YIQ delta small)
    let mut slight_shift = base.clone();
    for pixel in slight_shift.pixels_mut() {
        *pixel = Rgba([121, 140, 159, 255]);
    }
    assert!(cmp.are_identical(&base, &slight_shift, width, height));

    // Single pixel significant change
    let mut corrupted = base.clone();
    corrupted.put_pixel(10, 10, Rgba([255, 0, 0, 255]));
    assert!(!cmp.are_identical(&base, &corrupted, width, height));
}

#[test]
fn test_deduplication_graph_union_find() {
    let mut graph = DeduplicationGraph::new();
    graph.record_duplicate(3, 2);
    graph.record_duplicate(2, 1);
    graph.record_duplicate(1, 0);

    graph.flatten(4);
    assert_eq!(graph.find_canonical(3), 0);
    assert_eq!(graph.find_canonical(2), 0);
    assert_eq!(graph.find_canonical(1), 0);
    assert_eq!(graph.find_canonical(0), 0);
}

#[test]
fn test_transitive_chain_resolution() {
    let root = PathBuf::from("/mock/root");
    let p0 = root.join("images/img_a.png");
    let p1 = root.join("images/img_b.png");
    let p2 = root.join("images/img_c.png");
    let p3 = root.join("images/img_d.png");

    let all_paths = vec![p0.clone(), p1.clone(), p2.clone(), p3.clone()];

    // Chain: 3 -> 2 -> 1 -> 0
    let mut duplicate_of = HashMap::new();
    duplicate_of.insert(3, 2);
    duplicate_of.insert(2, 1);
    duplicate_of.insert(1, 0);

    let mut replacements = HashMap::new();
    replacements.insert(0, "images/img_a.png".to_string());
    replacements.insert(1, "images/img_a.png".to_string());
    replacements.insert(2, "images/img_a.png".to_string());
    replacements.insert(3, "images/img_a.png".to_string());

    let mut canonical_refs = HashMap::new();
    canonical_refs.insert(p0.clone(), "https://cdn.com/a.png".to_string());
    canonical_refs.insert(p1.clone(), "https://cdn.com/b.png".to_string());
    canonical_refs.insert(p2.clone(), "https://cdn.com/c.png".to_string());
    canonical_refs.insert(p3.clone(), "https://cdn.com/d.png".to_string());

    let mut file_references = HashMap::new();
    file_references.insert(
        root.join("data.json"),
        vec![
            ("https://cdn.com/a.png".to_string(), p0.clone()),
            ("https://cdn.com/b.png".to_string(), p1.clone()),
            ("https://cdn.com/c.png".to_string(), p2.clone()),
            ("https://cdn.com/d.png".to_string(), p3.clone()),
        ],
    );

    let summary = Summary {
        total_images_scanned: 4,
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
    assert_eq!(report.summary.total_duplicates_found, 3);

    let updates = report.code_updates.get("data.json").unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].replace_with, "https://cdn.com/a.png");
    assert_eq!(
        updates[0].original_references,
        vec![
            "https://cdn.com/b.png".to_string(),
            "https://cdn.com/c.png".to_string(),
            "https://cdn.com/d.png".to_string()
        ]
    );
}

#[test]
fn test_relative_path_helper() {
    let root = PathBuf::from("/home/user/project");
    let file = PathBuf::from("/home/user/project/src/components/logo.png");
    assert_eq!(rel(&root, &file), "src/components/logo.png");

    let outside = PathBuf::from("/opt/other/logo.png");
    assert_eq!(rel(&root, &outside), "/opt/other/logo.png");
}

#[test]
fn test_failed_files_not_counted_as_duplicates() {
    let root = PathBuf::from("/mock/failed_test");
    let p0 = root.join("assets/ok.png");
    let p1 = root.join("assets/bad.png");
    let all_paths = vec![p0, p1];

    let file_references = HashMap::new();
    let canonical_refs = HashMap::new();
    let duplicate_of = HashMap::new();
    let mut replacements = HashMap::new();
    replacements.insert(0, "images/ok.png".to_string());

    let summary = Summary {
        total_images_scanned: 2,
        failed_files: 1,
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
    assert_eq!(report.summary.failed_files, 1);
    assert_eq!(report.summary.total_duplicates_found, 0);
}

#[tokio::test]
async fn test_pipeline_svg_hash_only_and_safety_guard() {
    let root = std::env::temp_dir().join(format!("img_dedup_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let assets_dir = root.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();

    // Two identical SVGs + one distinct SVG (SVGs must be treated as hash-only, not failed decodes)
    std::fs::write(assets_dir.join("icon_a.svg"), b"<svg><circle r='5'/></svg>").unwrap();
    std::fs::write(assets_dir.join("icon_b.svg"), b"<svg><circle r='5'/></svg>").unwrap();
    std::fs::write(assets_dir.join("icon_c.svg"), b"<svg><rect width='4'/></svg>").unwrap();

    // Two identical 4x4 PNGs via different pixel encodings (wait: identical bytes or identical pixels)
    let img_a: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(4, 4, Rgba([100, 120, 140, 255]));
    let img_b: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(4, 4, Rgba([101, 120, 140, 255]));
    img_a.save(assets_dir.join("pixel_a.png")).unwrap();
    img_b.save(assets_dir.join("pixel_b.png")).unwrap();

    std::fs::write(
        root.join("options.json"),
        r#"[
            "assets/icon_a.svg",
            "assets/icon_b.svg",
            "assets/icon_c.svg",
            "assets/pixel_a.png",
            "assets/pixel_b.png"
        ]"#,
    )
    .unwrap();

    let summary = image_deduplicator::pipeline::run(&root).await.unwrap();
    assert_eq!(summary.failed_files, 0);
    assert_eq!(summary.total_images_scanned, 5);
    assert_eq!(summary.byte_identical_duplicates, 1); // icon_b == icon_a
    assert_eq!(summary.unique_images, 3); // icon_a, icon_c, pixel_a
    assert_eq!(summary.total_duplicates_found, 2); // icon_b + pixel_b
    assert!(root.join("images/.image-dedup-managed").exists());

    // Unique icon_c should NOT have an inspection folder, duplicate groups SHOULD.
    assert!(!root.join("images_replaced/images_icon_c.svg").exists());
    assert!(root.join("images_replaced/images_icon_a.svg").exists());

    // Re-running on managed directory should succeed cleanly
    let summary_second = image_deduplicator::pipeline::run(&root).await.unwrap();
    assert_eq!(summary_second.total_images_scanned, 5);

    // Safety guard: unmanaged non-empty `images/` must fail loudly
    std::fs::remove_file(root.join("images/.image-dedup-managed")).unwrap();
    let err = image_deduplicator::pipeline::run(&root).await.unwrap_err();
    assert!(err.to_string().contains("unmanaged 'images/' directory"));

    let _ = std::fs::remove_dir_all(&root);
}
