# ⚡ Visual Image Deduplication Engine (Rust)

A blazing-fast, pixel-precise multi-threaded image deduplication utility written in Rust. It scans project files (database exports, HTML, CSS, JS, Markdown, JSON), concurrently downloads remote image assets, identifies byte-identical and perceptual pixel duplicates, consolidates unique images into a central directory, and generates deterministic audit replacement logs.

---

## 🚀 Key Features

* **Multi-Stage Pruning Funnel**:
  1. **Async Batch Downloader**: Concurrently fetches remote images using Tokio + Semaphore connection pooling (32 workers).
  2. **SHA-256 Hash Pre-filter**: Instantly identifies byte-identical files in parallel using Rayon without image decoding.
  3. **Dimension Bucketing**: Partitions images by `Width × Height`. Singletons are immediately marked unique.
  4. **Pixelmatch in Pure Rust**: Compares same-dimension images using YIQ color space Euclidean distance ($\Delta \le 35215 \cdot \text{threshold}^2$) with hardware `memcmp` fast paths and instant early exit.
  5. **Transitive Graph Resolution**: Traverses duplicate chains ($A \to B \to C$) using path compression to map all duplicates directly to root canonical winners.
* **Collision-Free Consolidation**: Saves unique images to `images/` with thread-safe atomic renaming.
* **Visual Audit Directory**: Generates `images_replaced/` grouping each unique image alongside all original duplicates it replaced.
* **Deterministic Reporting**: Outputs `image_replacements.json` sorted lexicographically via `BTreeMap` and `BTreeSet`.
* **Zero C++ Dependencies**: Pure Rust compilation without external runtime dependencies (`libvips`/`sharp`).

---

## 🛠️ Prerequisites & Installation

Ensure you have the Rust toolchain installed:
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Clone the repository:
```bash
git clone https://github.com/abhishekgupta1025/image-deduplicator-rs.git
cd image-deduplicator-rs
```

---

## ⚙️ Configuration

Edit [`src/config.rs`](src/config.rs) before running:

```rust
// 1. Text files in project root to scan for image references/URLs
pub const INCLUDE_FILES: &[&str] = &[
    "options.json",
    "index.html",
    "styles.css",
];

// 2. Top-level folders to scan for local image files (empty = root text files only)
pub const INCLUDE_FOLDERS: &[&str] = &[
    // "src",
    // "assets",
];

// 3. Optional external directories to scan
pub const INCLUDE_EXTERNAL_PATHS: &[&str] = &[
    // "/var/www/shared/images",
];
```

---

## 💻 Usage

### Build and Run in Release Mode
```bash
cargo run --release
```

### Run Automated Tests (9 Unit & Integration Tests)
```bash
cargo test
```

---

## 📂 Output Structure

| Output | Description |
| :--- | :--- |
| `images/` | Directory containing only the unique consolidated images. |
| `images_replaced/` | Visual inspection directory. Each subfolder contains the new image alongside all original duplicates. |
| `image_replacements.json` | Detailed audit report with exact URL / path replacements. |

---

## 📄 Output Schema (`image_replacements.json`)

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
    "images_downloaded/hash1.png": "images/winner.png"
  },
  "filesToDelete": [
    "images_downloaded/hash1.png"
  ]
}
```

---

## 🔒 License

MIT / Apache-2.0 License.
