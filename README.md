# Image Deduplicator (Rust)

A multi-threaded, pixel-precise image deduplication and consolidation engine built in Rust. It scans codebases and database dumps for image references, downloads remote URLs, detects byte-identical and perceptual duplicates, and consolidates unique assets with deterministic replacement reporting.

[![Rust](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Tests](https://img.shields.io/badge/tests-18%20passed-brightgreen.svg)](tests/)

---

## Overview

Large projects and database exports often accumulate duplicate images under different filenames or URLs. Comparing thousands of high-resolution images with naive $O(N^2)$ pixel comparisons is computationally expensive and memory-intensive.

This tool uses a multi-stage pruning pipeline to eliminate non-duplicates early:

1. **Async Batch Downloader**: Fetches remote assets concurrently via Tokio with a semaphore pool of 32 workers.
2. **SHA-256 Pre-filtering**: Catches byte-identical duplicates in parallel using Rayon without image decoding.
3. **Spatial Dimension Bucketing**: Partitions images by resolution (`Width × Height`) read from file headers only. Singletons are marked unique without ever being decoded; `.svg` files are deduplicated by hash only.
4. **YIQ Perceptual Matching**: Decodes each multi-image bucket only while it is being compared, then checks candidate pairs using hardware `memcmp` fast paths and early-exit YIQ color delta checks over 4-pixel blocks (`pixelmatch` metric with threshold 0.1).
5. **Transitive Chain Flattening**: An array-backed Disjoint-Set Union (path compression + union by rank) maps all duplicate references directly to their canonical winners.
6. **Atomic Consolidation**: Copies unique files to `images/` using atomic `O_CREAT | O_EXCL` name reservation, so parallel workers never collide. A `.image-dedup-managed` marker makes the tool refuse to overwrite a non-empty `images/` folder it did not create.

---

## Performance

Comparison for a dataset of ~300 images (292 downloaded assets):

| Metric | Naive Pairwise Comparison | Multi-Stage Pipeline |
| :--- | :--- | :--- |
| **Pixel Comparisons** | 42,486 decodes | **58 targeted checks** |
| **Execution Time** | ~180 seconds | **~6.8 seconds** (including HTTP downloads) |
| **Memory Management** | Global accumulation | **Bucket-scoped buffer recycling** |
| **Complexity** | $O(N^2 \cdot W \cdot H)$ | **$O(N)$ average case** |

---

## Installation & Quick Start

### Prerequisites
Install the Rust toolchain:
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### Build and Run
```bash
git clone https://github.com/abhishekgupta1025/image-deduplicator-rs.git
cd image-deduplicator-rs
cargo build --release
cargo run --release
```

### Run Tests
```bash
cargo test
```

---

## Configuration

Edit `src/config.rs` to set target files and directories:

```rust
// Text files to scan for image paths/URLs (database dumps, HTML, CSS, JS, etc.)
pub const INCLUDE_FILES: &[&str] = &["options.json"];

// Project directories to scan for local image files
pub const INCLUDE_FOLDERS: &[&str] = &[];

// External directories outside the project to include
pub const INCLUDE_EXTERNAL_PATHS: &[&str] = &[];
```

---

## Output Structure

Running the engine produces three outputs in the project root (when run from inside `image-deduplicator-rs/`, the project root is its parent folder):

```
project-root/
├── images/                   # Consolidated unique images (collision-free naming)
│   ├── diagram.png
│   └── logo.webp
├── images_replaced/          # Verification workspace
│   ├── images_diagram.png/
│   │   ├── new_image.png     # Consolidated winner
│   │   ├── copy1.png         # Replaced duplicate 1
│   │   └── copy2.png         # Replaced duplicate 2
│   └── ...
└── image_replacements.json   # Replacement mappings and audit summary
```

### Report Example (`image_replacements.json`)

```json
{
  "summary": {
    "totalReferencesFound": 294,
    "totalUrlsFound": 292,
    "uniqueUrlsDownloaded": 292,
    "failedDownloads": 0,
    "totalImagesScanned": 292,
    "byteIdenticalDuplicates": 205,
    "pixelComparisonsPerformed": 58,
    "uniqueImages": 87,
    "totalDuplicatesFound": 205,
    "failedFiles": 0,
    "timeElapsedSeconds": 6.81
  },
  "failedDownloadUrls": [],
  "codeUpdates": {
    "options.json": [
      {
        "replaceWith": "https://cdn.com/canonical_winner.png",
        "originalReferences": [
          "https://cdn.com/duplicate_copy_1.png",
          "https://cdn.com/duplicate_copy_2.png"
        ]
      }
    ]
  },
  "generalReplacements": {
    "images_downloaded/hash2.png": "images/canonical_winner.png"
  },
  "filesToDelete": [
    "images_downloaded/hash2.png"
  ]
}
```

---

## License

MIT License.
