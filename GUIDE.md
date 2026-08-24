# Architecture & Engineering Whitepaper: Visual Image Deduplication

## 1. Context & Problem Motivation

In high-throughput web systems (such as examination management platforms, CMS backends, and e-commerce catalogs), image asset duplication is a persistent data quality and storage challenge. Content authors frequently upload duplicate media assets across different records, resulting in distinct filenames and unique URLs for identical visual assets.

### 1.1 Computational Limits of Naive Approaches

A naive approach executes pairwise comparisons across all $N$ assets ($O(N^2)$ complexity):

$$\text{Pairwise Comparisons} = \frac{N(N-1)}{2}$$

For $N = 10,000$ assets, this requires $49,995,000$ full image decodes. Comparing uncompressed 1080p RGBA buffers (~8.3 MB each) at this scale requires hundreds of gigabytes of RAM and days of CPU time.

### 1.2 Multi-Stage Pruning Architecture

This system implements a multi-stage filtering funnel that eliminates non-duplicates at the earliest and cheapest computational stage:

```
+-------------------------------------------------------------------+
| Total Image References (Input Files / Database Records)          |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
| Stage 0: Regex Extraction & Asynchronous Fetch (Tokio + Semaphore)|
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
| Stage 1: Parallel SHA-256 Checksum Filtering (Rayon)             |
|          Identifies byte-identical duplicates without decoding    |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
| Stage 2: Resolution & Dimension Bucketing                         |
|          Partitions by (Width x Height); Singletons bypassed      |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
| Stage 3: YIQ Perceptual Color Comparison                          |
|          Hardware buffer memcmp + Early-exit color delta checks   |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
| Stage 4: Transitive Chain Flattening (Path Compression)          |
|          Maps multi-hop duplicate relationships to canonical root |
+---------------------------------+---------------------------------+
                                  |
                                  v
+-------------------------------------------------------------------+
| Stage 5: Mutex-Synchronized Storage & Deterministic JSON Output   |
+-------------------------------------------------------------------+
```

---

## 2. Low-Level Design (LLD) & Object-Oriented Architecture

The codebase is organized into decoupled domain modules following SOLID design principles and Clean Architecture:

```
src/
├── lib.rs                   # Public crate interfaces
├── main.rs                  # CLI driver
├── config.rs                # Target definitions & scan exclusions
├── model.rs                 # Domain entities (ImageReference, ImageAsset, DecodedImage)
├── scanner.rs               # ProjectScanner (Regex ingestion & filesystem traversal)
├── download.rs              # Async HTTP downloader with Semaphore throttling
├── consolidator.rs          # StorageConsolidator (Mutex-synchronized storage & inspection dirs)
├── engine/                  # Core Algorithmic Business Logic
│   ├── mod.rs               # Engine module exports
│   ├── hasher.rs            # ChecksumFilter (SHA-256 parallel pre-filtering)
│   ├── comparer.rs          # ImageComparator trait & YiqPixelComparator strategy
│   └── graph.rs             # DeduplicationGraph (Union-Find with path compression)
└── report.rs                # Deterministic serialization & audit formatting
```

### 2.1 Domain Modeling (`src/model.rs`)

Primitive types and anonymous tuples are encapsulated into strong domain entities:

- **`ImageReference`**: Encapsulates raw reference tokens, source file origins, and remote fetch URLs.
- **`ImageAsset`**: Represents an indexed asset in the project catalog with canonical metadata.
- **`DecodedImage`**: Normalized 32-bit RGBA pixel buffers with width and height bounds.

### 2.2 Strategy Pattern for Comparison (`src/engine/comparer.rs`)

Comparison algorithms implement the `ImageComparator` trait (Open/Closed Principle), allowing new comparison strategies (e.g. perceptual `dHash`, `SSIM`, or neural embeddings) to be plugged in without modifying pipeline orchestration:

```rust
pub trait ImageComparator: Send + Sync {
    fn are_identical(&self, a: &RgbaImage, b: &RgbaImage, width: u32, height: u32) -> bool;
}

pub struct YiqPixelComparator {
    pub threshold: f64,
}
```

### 2.3 Domain-Driven Graph Model (`src/engine/graph.rs`)

Duplicate relationship tracking and transitive resolution are encapsulated in a `DeduplicationGraph` struct (Disjoint-Set / Union-Find) supporting $O(N \cdot \alpha(N))$ path compression with cycle protection.

### 2.4 Inversion of Control in Pipeline Orchestrator (`src/pipeline.rs`)

The `PipelineOrchestrator<C: ImageComparator>` coordinates the pipeline lifecycle using dependency injection:

```rust
pub struct PipelineOrchestrator<C: ImageComparator> {
    scanner: ProjectScanner,
    consolidator: StorageConsolidator,
    comparator: C,
}
```

---

## 3. Mathematical Formulation: Perceptual Color Delta (YIQ)

For assets of matching dimensions whose raw file bytes differ (e.g. due to metadata stripping or lossy compression artifacts), pixel buffers are compared in the YIQ color space.

Human vision has non-uniform sensitivity to spectral channels (highest for luminance and green, lowest for high-frequency blue). The transformation from normalized sRGB ($[0, 1]$) to YIQ is:

$$Y = 0.29889531 \cdot R + 0.58662247 \cdot G + 0.11448223 \cdot B$$
$$I = 0.59597799 \cdot R - 0.27417610 \cdot G - 0.32180189 \cdot B$$
$$Q = 0.21147017 \cdot R - 0.52261711 \cdot G + 0.31114694 \cdot B$$

Alpha transparency is composited over a neutral white canvas:

$$R_{\text{blend}} = R \cdot \alpha + 255 \cdot (1 - \alpha)$$

The perceptual delta between corresponding pixels $p_1$ and $p_2$ is:

$$\Delta = 0.5053 \cdot (Y_1 - Y_2)^2 + 0.299 \cdot (I_1 - I_2)^2 + 0.1957 \cdot (Q_1 - Q_2)^2$$

For a threshold $\tau = 0.1$, the maximum tolerable delta is:

$$\Delta_{\text{max}} = 35215.0 \cdot \tau^2 = 352.15$$

If $\Delta > \Delta_{\text{max}}$ for any pixel, comparison terminates immediately.

---

## 4. Transitive Graph Resolution

Duplicate mappings frequently form multi-hop chains (e.g., Asset $C$ duplicates Asset $B$, which duplicates Asset $A$).

```
Raw Mappings:      C ---> B ---> A
Flattened Result:  C ----------> A
                   B ----------> A
```

The engine applies path compression across all recorded duplicates:

```rust
pub fn flatten(&mut self, total_assets: usize) {
    for i in 0..total_assets {
        if self.parent.contains_key(&i) {
            let canonical = self.find_canonical(i);
            self.parent.insert(i, canonical);
        }
    }
}
```

This guarantees that replacement mappings directly reference the canonical winner, preventing dangling references.

---

## 5. Production Edge Cases & Engineering Fixes

| Issue | Root Cause | Engineering Solution |
| :--- | :--- | :--- |
| **Empty Code Updates in Audit Log** | SHA-256 hash duplicates were omitted from transitive resolution mapping. | Populated `duplicate_of` during pre-filtering and resolved multi-hop paths via `DeduplicationGraph::flatten`. |
| **Case-Sensitive Regex Misses** | Regex lacked case-insensitivity, skipping uppercase extensions (`.PNG`, `.JPG`). | Added `(?i)` flag and updated query parameter capture. |
| **Color Space Decoding Mismatch** | Mixed image decodes (RGB8, RGBA8, Luma8) produced buffer length mismatches. | Normalized all image decodes to unified 32-bit `image::RgbaImage` via `.to_rgba8()`. |
| **Parallel File Naming Race Conditions** | Concurrent Rayon threads checking `dest.exists()` simultaneously chose identical filenames. | Synchronized filename determination and disk write within a `Mutex<()>` in `StorageConsolidator::save_unique`. |
| **Non-Deterministic JSON Diffing** | Unordered `HashMap` caused JSON keys to shuffle on every execution. | Replaced with `BTreeMap` and `BTreeSet` for deterministic, sort-stable serialization. |
| **CDN Download Blocks** | Default HTTP clients were blocked by Cloudflare/CDN bot protection (403 Forbidden). | Configured custom `User-Agent: Mozilla/5.0 (compatible; image-deduplicator/1.0)`. |

---

## 6. Concurrency Model & Memory Safety

1. **Async Network I/O (Tokio)**: Uses `tokio::sync::Semaphore(32)` to throttle concurrent HTTP requests, avoiding socket starvation and CDN rate limits.
2. **CPU Parallelization (Rayon)**: Multi-threaded SHA-256 hashing, decoding, and pixel comparison utilize all available CPU cores with zero data races.
3. **Bucket-Scoped Buffer Deallocation**: RGBA buffers are allocated and dropped within the scope of their dimension bucket, allowing memory to be reclaimed immediately.

---

## 7. Scaling Considerations for Massive Catalogs ($10^7$ Assets)

1. **Distributed Workload Partitioning**: Decouple reference extraction and downloads via a message broker (e.g., Apache Kafka or RabbitMQ) distributing tasks across a worker fleet.
2. **Locality-Sensitive Hashing (LSH)**: Pre-compute 64-bit difference hashes (`dHash`) or neural embeddings, indexing candidates in a vector database (e.g., Qdrant or Milvus) to restrict candidate pair comparisons to $k$-nearest neighbors.
3. **Direct Object Storage Streaming**: Stream chunks directly from S3/GCS without intermediate local filesystem caching.
4. **Sharding by Dimension Cluster**: Partition image buckets across distinct nodes based on resolution hash keys.
