use anyhow::Result;
use image_deduplicator::{pipeline, report};
use std::time::Instant;

fn main() -> Result<()> {
    let start = Instant::now();
    let root = std::env::current_dir()?;

    let root = if root.file_name().map(|n| n == "image-deduplicator-rs").unwrap_or(false) {
        root.parent()
            .map(|p| p.to_path_buf())
            .unwrap_or(root)
    } else {
        root
    };

    println!("Project root: {}", root.display());

    let summary = tokio::runtime::Runtime::new()?.block_on(pipeline::run(&root))?;

    let elapsed = start.elapsed().as_secs_f64();
    report::print_summary(&summary, elapsed);
    Ok(())
}
