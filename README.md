<div align="center">

# ⚡ Image Deduplicator (Rust)

**A high-performance, pixel-precise, multi-threaded image deduplication and consolidation engine written in Rust.**

[![Rust 1.75+](https://img.shields.io/badge/rust-1.75%2B-orange.svg?style=flat-square&logo=rust)](https://www.rust-lang.org)
[![License: MIT / Apache-2.0](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue.svg?style=flat-square)](LICENSE)
[![Build & Tests](https://img.shields.io/badge/tests-9%2F9%20passing-brightgreen.svg?style=flat-square)](tests/)
[![Platform](https://img.shields.io/badge/platform-linux%20%7C%20macos%20%7C%20windows-lightgrey.svg?style=flat-square)](Cargo.toml)

<p align="center">
  <a href="#-key-features">Key Features</a> •
  <a href="#-architecture--pruning-funnel">Architecture</a> •
  <a href="#-performance--benchmarks">Performance</a> •
  <a href="#-quick-start">Quick Start</a> •
  <a href="#-configuration">Configuration</a> •
  <a href="#-output-structure">Output Structure</a> •
  <a href="GUIDE.md">System Design & Interview Guide</a>
</p>

---

</div>

## 📌 Overview

Large-scale systems (such as examination portals, CMS backends, and e-commerce platforms) frequently accumulate thousands of redundant image uploads with disparate URLs and filenames. Naive $O(N^2)$ pixel comparisons on thousands of high-resolution images are computationally prohibitive and cause memory exhaustion.

**`image-deduplicator-rs`** solves this by implementing an optimized **multi-stage pruning pipeline**. By chaining asynchronous network I/O, parallel SHA-256 pre-filtering, spatial dimension bucketing, perceptual YIQ color matching, and transitive graph path compression, it achieves near-linear $O(N)$ execution speeds with zero native C++ runtime dependencies.

---

## ✨ Key Features

* 🚀 **Multi-Stage Pruning Funnel**: Eliminates non-duplicates at the earliest and cheapest computational stage:
  * **Stage 1 (SHA-256)**: Prunes 70–90% of byte-identical files in $O(N)$ without decoding pixels.
  * **Stage 2 (Dimension Bucketing)**: Partitions files by `Width × Height`. Singletons are immediately marked unique.
  * **Stage 3 (Pixelmatch in YIQ Space)**: Hardware `memcmp` fast path combined with early-exit perceptual distance checks.
  * **Stage 4 (Transitive Graph Resolution)**: Traverses duplicate chains ($A \to B \to C$) using path compression to map all duplicates directly to root canonical winners.
* ⚡ **High Concurrency & Async I/O**:
  * **Tokio Async Downloader**: Fetches hundreds of remote assets concurrently with `tokio::sync::Semaphore` connection throttling (32 workers).
  * **Rayon Multi-Threading**: Parallelizes hashing, image decodes, and pixel comparisons across all available CPU cores.
* 🎨 **Multi-Format Normalization**: Standardizes all major formats (`.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`, `.tiff`, `.bmp`) to unified 32-bit RGBA pixel buffers.
* 🔒 **Thread-Safe File Consolidation**: Employs critical-section synchronization to prevent race conditions during collision-free unique file naming.
* 📊 **Deterministic Audit Logs**: Employs `BTreeMap` and `BTreeSet` to generate reproducible, alphabetically-sorted `image_replacements.json` audit reports.
* 📦 **Zero External C++ Runtime Bindings**: Pure Rust compilation without dependencies on `libvips` or `sharp`.

---

## 🏛️ Architecture & Pruning Funnel

```
                      ┌────────────────────────────────────────────────────────┐
                      │ 292 Raw Image References in DB / Source Files          │
                      └───────────────────────────┬────────────────────────────┘
                                                  │
                                                  ▼
                      ┌────────────────────────────────────────────────────────┐
                      │ Phase 0: Regex Extraction & Async Downloader (Tokio)   │
                      │   • 32 concurrent HTTP streams with Semaphore pool     │
                      └───────────────────────────┬────────────────────────────┘
                                                  │
                                                  ▼
                      ┌────────────────────────────────────────────────────────┐
                      │ Phase 1: Parallel SHA-256 Hash Pre-filter (Rayon)      │
                      │   • Prunes 205 byte-identical duplicates in ~0.15s     │
                      └───────────────────────────┬────────────────────────────┘
                                                  │
                                                  ▼
                      ┌────────────────────────────────────────────────────────┐
                      │ Phase 2: RGBA8 Normalization & Dimension Bucketing     │
                      │   • 60 buckets (49 singletons instantly marked unique) │
                      └───────────────────────────┬────────────────────────────┘
                                                  │
                                                  ▼
                      ┌────────────────────────────────────────────────────────┐
                      │ Phase 3: Pixelmatch in YIQ Color Space (Threshold 0.1) │
                      │   • Hardware memcmp fast path + early-exit delta       │
                      └───────────────────────────┬────────────────────────────┘
                                                  │
                                                  ▼
                      ┌────────────────────────────────────────────────────────┐
                      │ Phase 4: Transitive Graph Resolution (Path Compression)│
                      │   • Resolves duplicate chains (A → B → C) to root A    │
                      └───────────────────────────┬────────────────────────────┘
                                                  │
                                                  ▼
                      ┌────────────────────────────────────────────────────────┐
                      │ Phase 5: Thread-Safe Consolidation & Audit Report      │
                      │   • 87 Unique Images saved to images/                  │
                      │   • 87 Inspection folders in images_replaced/          │
                      │   • Deterministic JSON report: image_replacements.json │
                      └────────────────────────────────────────────────────────┘
```

---

## 📈 Performance & Benchmarks

| Metric | Naive $O(N^2)$ Approach | `image-deduplicator-rs` |
| :--- | :--- | :--- |
| **Comparisons Needed (300 Images)** | $44,850$ full image decodes | **$58$ targeted pixel checks** |
| **CPU Time** | $\approx 220\text{ seconds}$ | **$\approx 6.8\text{ seconds}$** *(including network downloads)* |
| **Memory Footprint** | Global buffer accumulation | **Bucket-scoped & stream-reclaimed** |
| **Complexity** | $O(N^2 \cdot W \cdot H)$ | **$O(N)$ average case** |

---

## 🚀 Quick Start

### 1. Prerequisites
Install the [Rust toolchain](https://www.rust-lang.org/tools/install):
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

### 2. Clone & Build
```bash
git clone https://github.com/abhishekgupta1025/image-deduplicator-rs.git
cd image-deduplicator-rs
cargo build --release
```

### 3. Run the Engine
```bash
cargo run --release
```

### 4. Run Test Suite
```bash
cargo test
```

---

## ⚙️ Configuration

Configure targets in [`src/config.rs`](src/config.rs):

```rust
// 1. Specific text files to scan for image paths/URLs (DB dumps, HTML, CSS, JS, etc.)
pub const INCLUDE_FILES: &[&str] = &[
    "options.json",
    "index.html",
    "styles.css",
];

// 2. Top-level project folders to scan for local image assets
pub const INCLUDE_FOLDERS: &[&str] = &[
    // "src",
    // "assets",
];

// 3. Optional external directories on your system to scan
pub const INCLUDE_EXTERNAL_PATHS: &[&str] = &[
    // "/var/www/shared/images",
];
```

---

## 📂 Output Structure

Execution produces three structured outputs in your project root:

```
my-project/
├── images/                   # Consolidated unique images (collision-free naming)
│   ├── math_fig.png
│   ├── logo.webp
│   └── diagram_1.png
├── images_replaced/          # Visual verification workspace
│   ├── images_math_fig.png/
│   │   ├── new_image.png     # The consolidated canonical winner
│   │   ├── uuid1_fig.png     # Replaced duplicate 1
│   │   └── uuid2_fig.png     # Replaced duplicate 2
│   └── ...
└── image_replacements.json   # Machine-readable audit report & URL replacements
```

---

## 📄 Audit Report Schema (`image_replacements.json`)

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
        "replaceWith": "https://cdn.com/uploads/uuid1/math_fig.png",
        "originalReferences": [
          "https://cdn.com/uploads/uuid2/math_fig.png",
          "https://cdn.com/uploads/uuid3/math_fig.png"
        ]
      }
    ]
  },
  "generalReplacements": {
    "images_downloaded/hash2.png": "images/math_fig.png"
  },
  "filesToDelete": [
    "images_downloaded/hash2.png"
  ]
}
```

---

## 🔬 In-Depth Engineering & Interview Guide

A comprehensive architectural breakdown, mathematical formulation of YIQ color metrics, concurrency design patterns, and top 10 technical interview Q&As are documented in [`GUIDE.md`](GUIDE.md).

---

## 🛡️ License

This project is dual-licensed under either of:
* Apache License, Version 2.0 ([LICENSE-APACHE](http://www.apache.org/licenses/LICENSE-2.0))
* MIT License ([LICENSE-MIT](http://opensource.org/licenses/MIT))

at your option.
