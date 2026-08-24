use anyhow::{anyhow, Result};
use md5::{Digest, Md5};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Download all unique URLs concurrently and store them under `dest_dir`.
/// Returns a map url -> local file path, and a list of failed (url, error) tuples.
pub async fn download_urls(
    urls: &[String],
    dest_dir: &Path,
) -> (HashMap<String, PathBuf>, Vec<(String, String)>) {
    if urls.is_empty() {
        return (HashMap::new(), Vec::new());
    }

    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; image-deduplicator/1.0)")
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("failed to build HTTP client");

    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(32));
    let mut handles = Vec::with_capacity(urls.len());

    for url in urls {
        let client = client.clone();
        let dest_dir = dest_dir.to_path_buf();
        let sem = sem.clone();
        let url_str = url.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await;
            match fetch_one(&client, &url_str, &dest_dir).await {
                Ok(path) => (url_str, Ok(path)),
                Err(e) => (url_str, Err(format!("{e:#}"))),
            }
        }));
    }

    let mut map = HashMap::new();
    let mut failures = Vec::new();
    for handle in handles {
        let (url, result) = handle.await.expect("download task panicked");
        match result {
            Ok(path) => {
                map.insert(url, path);
            }
            Err(e) => {
                eprintln!("  Failed to download {url}: {e}");
                failures.push((url, e));
            }
        }
    }
    (map, failures)
}

async fn fetch_one(client: &reqwest::Client, url: &str, dest_dir: &Path) -> Result<PathBuf> {
    let res = client
        .get(url)
        .send()
        .await
        .map_err(|e| anyhow!("{e}"))?
        .error_for_status()
        .map_err(|e| anyhow!("{e}"))?;

    let bytes = res.bytes().await.map_err(|e| anyhow!("{e}"))?;

    let ext = extract_extension(url);

    let mut hasher = Md5::new();
    hasher.update(url.as_bytes());
    let safe_name = format!("{}{}", hex::encode(hasher.finalize()), ext);

    let path = dest_dir.join(safe_name);
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| anyhow!("{e}"))?;
    Ok(path)
}

fn extract_extension(url: &str) -> String {
    if let Ok(parsed) = reqwest::Url::parse(url) {
        let path = parsed.path();
        if let Some(filename) = path.rsplit('/').next() {
            if let Some(dot_pos) = filename.rfind('.') {
                let ext = &filename[dot_pos..];
                if ext.len() > 1 && ext.len() <= 5 {
                    return ext.to_ascii_lowercase();
                }
            }
        }
    }
    ".png".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_extension() {
        assert_eq!(
            extract_extension("https://example.com/images/test.PNG"),
            ".png"
        );
        assert_eq!(
            extract_extension("https://example.com/images/test.jpg?v=123"),
            ".jpg"
        );
        assert_eq!(
            extract_extension("https://example.com/images/test.webp#anchor"),
            ".webp"
        );
        assert_eq!(
            extract_extension("https://example.com/images/noext"),
            ".png"
        );
    }
}
