use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;

pub struct ChecksumFilter;

impl ChecksumFilter {
    /// Streams SHA-256 cryptographic hashes for all candidate files in parallel.
    pub fn compute_hashes(paths: &[PathBuf]) -> Vec<Option<[u8; 32]>> {
        paths
            .par_iter()
            .map(|p| {
                let mut file = File::open(p).ok()?;
                let mut hasher = Sha256::new();
                std::io::copy(&mut file, &mut hasher).ok()?;
                Some(hasher.finalize().into())
            })
            .collect()
    }

    /// Partitions image indices into byte-identical duplicates vs unique hash candidates.
    /// Returns: (unique_indices, duplicate_pairs: Vec<(dup_index, winner_index)>)
    pub fn partition_by_hash(hashes: &[Option<[u8; 32]>]) -> (Vec<usize>, Vec<(usize, usize)>) {
        let mut hashmap: HashMap<[u8; 32], usize> = HashMap::new();
        let mut duplicates = Vec::new();
        let mut uniques = Vec::new();

        for (i, h) in hashes.iter().enumerate() {
            match h {
                Some(hash) => match hashmap.get(hash) {
                    Some(&winner) => {
                        duplicates.push((i, winner));
                    }
                    None => {
                        hashmap.insert(*hash, i);
                        uniques.push(i);
                    }
                },
                None => uniques.push(i),
            }
        }

        (uniques, duplicates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_partition_by_hash() {
        let hash1 = [1u8; 32];
        let hash2 = [2u8; 32];
        let hashes = vec![
            Some(hash1),
            Some(hash2),
            Some(hash1), // duplicate of index 0
            Some(hash1), // duplicate of index 0
            Some(hash2), // duplicate of index 1
        ];

        let (uniques, duplicates) = ChecksumFilter::partition_by_hash(&hashes);
        assert_eq!(uniques, vec![0, 1]);
        assert_eq!(duplicates, vec![(2, 0), (3, 0), (4, 1)]);
    }
}
