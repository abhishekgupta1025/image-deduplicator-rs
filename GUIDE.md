# Architecture & Engineering Whitepaper: Visual Image Deduplication

## 1. Context & Motivation

In high-throughput web applications (such as examination management systems, content platforms, and e-commerce catalogs), asset duplication is a persistent data quality and storage problem. Content authors routinely duplicate media assets across different database records, producing separate upload entries with unique identifiers and distinct URLs.

### Computational Limitations of Naive Approaches

A naive deduplication approach compares all $N$ assets pairwise ($O(N^2)$ complexity). For a catalog of $N = 10,000$ assets:

$$\text{Pairwise Comparisons} = \frac{N(N-1)}{2} = 49,995,000$$

Decoding and comparing uncompressed 1080p RGBA image buffers (~8.3 MB each) at this scale requires hundreds of gigabytes of throughput and days of processing time.

### Multi-Stage Pruning Architecture

To achieve $O(N)$ average time complexity, this system implements a multi-stage filtering funnel that eliminates candidate pairs before invoking pixel-level decoding.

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

## 2. Component Design & Implementation

### 2.1 Asynchronous Ingestion & Concurrency Throttling

Remote image assets referenced in database records are extracted using a case-insensitive regular expression that captures relative paths and remote URLs with optional query strings.

Downloads execute via `tokio::spawn` with concurrency constrained by a `tokio::sync::Semaphore` (32 concurrent permits). Each downloaded asset is persisted locally with an MD5-hashed filename to avoid path collisions in temporary cache storage.

```rust
let sem = Arc::new(Semaphore::new(32));
for url in urls {
    let permit = sem.clone().acquire_owned().await?;
    tokio::spawn(async move {
        let _permit = permit;
        fetch_one(&client, &url, &dest_dir).await
    });
}
```

### 2.2 Parallel Cryptographic Pre-filtering

In production databases, 70% to 90% of duplicate assets are byte-identical copies. The engine computes 256-bit SHA-256 hashes directly from raw disk buffers using `rayon::par_iter()`.

Matched hashes are recorded into a parent-pointer mapping (`duplicate_of`), removing those assets from subsequent memory-intensive decoding phases.

### 2.3 Image Normalization & Dimension Bucketing

Remaining assets with unique cryptographic hashes are decoded in parallel into normalized `image::RgbaImage` structs (32 bits per pixel, 8 bits per channel in standard sRGB color space).

Images are grouped into hash buckets keyed by `(u32, u32)` corresponding to pixel dimensions:
- **Singletons**: Dimension buckets containing exactly one asset cannot have visual matches; they are marked unique with $O(1)$ overhead.
- **Multi-Asset Buckets**: Buckets with multiple entries are routed to pixel-level verification.

### 2.4 Perceptual Verification in YIQ Color Space

For assets of matching dimensions whose raw file bytes differ (e.g. due to metadata stripping or lossy compression artifacts), pixel buffers are compared in the YIQ color space.

#### Mathematical Formulation

Human vision has non-uniform sensitivity to spectral channels (highest for luminance and green, lowest for high-frequency blue). The transformation from normalized sRGB ($[0, 1]$) to YIQ is:

$$Y = 0.29889531 \cdot R + 0.58662247 \cdot G + 0.11448223 \cdot B$$
$$I = 0.59597799 \cdot R - 0.27417610 \cdot G - 0.32180189 \cdot B$$
$$Q = 0.21147017 \cdot R - 0.52261711 \cdot G + 0.31114694 \cdot B$$

Alpha transparency is composited over a neutral white matte:

$$R_{\text{blend}} = R \cdot \alpha + 255 \cdot (1 - \alpha)$$

The perceptual delta between corresponding pixels $p_1$ and $p_2$ is:

$$\Delta = 0.5053 \cdot (Y_1 - Y_2)^2 + 0.299 \cdot (I_1 - I_2)^2 + 0.1957 \cdot (Q_1 - Q_2)^2$$

For a threshold $\tau = 0.1$, the maximum tolerable delta is:

$$\Delta_{\text{max}} = 35215.0 \cdot \tau^2 = 352.15$$

If $\Delta > \Delta_{\text{max}}$ for any pixel, the comparison terminates immediately, minimizing CPU cycles spent on dissimilar candidates.

---

## 3. Transitive Graph Resolution

Duplicate mappings frequently form multi-hop chains (e.g., Asset $C$ duplicates Asset $B$, which duplicates Asset $A$).

```
Raw Mappings:      C ---> B ---> A
Flattened Result:  C ----------> A
                   B ----------> A
```

The engine applies path compression across all recorded duplicates:

```rust
for i in 0..all_image_paths.len() {
    if duplicate_of.contains_key(&i) {
        let mut winner = i;
        let mut visited = HashSet::new();
        visited.insert(winner);
        while let Some(&next) = duplicate_of.get(&winner) {
            if !visited.insert(next) { break; } // Cycle protection
            winner = next;
        }
        duplicate_of.insert(i, winner);
        if let Some(src) = replacements.get(&winner).cloned() {
            replacements.insert(i, src);
        }
    }
}
```

This guarantees that replacement mappings directly reference the canonical winner, preventing dangling references.

---

## 4. Concurrency Safety & Determinism

### 4.1 Storage Race Prevention

When worker threads save unique assets into `images/`, filenames may collide (e.g., `fig.png` and `fig.png` from different subdirectories). The file allocation and copy routine is guarded by a `Mutex<()>`:

```rust
fn save_unique(src: &Path, images_dir: &Path, root: &Path, mutex: &Mutex<()>) -> String {
    let _guard = mutex.lock().unwrap();
    let mut dest = images_dir.join(&name);
    let mut n = 1;
    while dest.exists() {
        dest = images_dir.join(format!("{stem}_{n}{ext}"));
        n += 1;
    }
    std::fs::copy(src, &dest).unwrap();
    // Return relative path
}
```

### 4.2 Deterministic Output Serialization

To ensure consistent output across test environments and clean version control diffs, the report generator utilizes `BTreeMap` and `BTreeSet` for lexicographical ordering of replacement keys and URL arrays.

---

## 5. Architectural Scaling Considerations ($10^7$ Assets)

For deployments operating on tens of millions of assets:

1. **Distributed Workload Partitioning**: Decouple reference extraction and downloads via a message broker (e.g., Apache Kafka or RabbitMQ) distributing tasks across a worker fleet.
2. **Locality-Sensitive Hashing (LSH)**: Pre-compute 64-bit difference hashes (`dHash`) or neural embeddings, indexing candidates in a vector database (e.g., Qdrant or Milvus) to restrict candidate pair comparisons to $k$-nearest neighbors.
3. **Direct Object Storage Streaming**: Stream chunks directly from S3/GCS without intermediate local filesystem caching.
4. **Sharding by Dimension Cluster**: Partition image buckets across distinct nodes based on resolution hash keys.
