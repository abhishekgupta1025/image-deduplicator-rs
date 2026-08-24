use std::collections::{HashMap, HashSet};

/// Disjoint-set graph model with path compression for duplicate chain resolution.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct DeduplicationGraph {
    parent: HashMap<usize, usize>,
}

impl DeduplicationGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_map(parent: HashMap<usize, usize>) -> Self {
        Self { parent }
    }

    /// Records that `duplicate_id` is a duplicate of `canonical_id`.
    pub fn record_duplicate(&mut self, duplicate_id: usize, canonical_id: usize) {
        self.parent.insert(duplicate_id, canonical_id);
    }

    /// Finds the ultimate canonical root winner for a given asset ID.
    pub fn find_canonical(&self, id: usize) -> usize {
        let mut curr = id;
        let mut visited = HashSet::new();
        visited.insert(curr);
        while let Some(&next) = self.parent.get(&curr) {
            if !visited.insert(next) {
                break; // Cycle protection
            }
            curr = next;
        }
        curr
    }

    /// Flattens all duplicate chains across all assets via path compression.
    pub fn flatten(&mut self, total_assets: usize) {
        for i in 0..total_assets {
            if self.parent.contains_key(&i) {
                let canonical = self.find_canonical(i);
                self.parent.insert(i, canonical);
            }
        }
    }

    pub fn is_duplicate(&self, id: usize) -> bool {
        self.parent.contains_key(&id)
    }

    pub fn parent_map(&self) -> &HashMap<usize, usize> {
        &self.parent
    }

    pub fn into_parent_map(self) -> HashMap<usize, usize> {
        self.parent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transitive_flattening() {
        let mut graph = DeduplicationGraph::new();
        // 3 -> 2 -> 1 -> 0
        graph.record_duplicate(3, 2);
        graph.record_duplicate(2, 1);
        graph.record_duplicate(1, 0);

        assert_eq!(graph.find_canonical(3), 0);
        assert_eq!(graph.find_canonical(2), 0);
        assert_eq!(graph.find_canonical(1), 0);
        assert_eq!(graph.find_canonical(0), 0);

        graph.flatten(4);
        assert_eq!(graph.parent_map().get(&3), Some(&0));
        assert_eq!(graph.parent_map().get(&2), Some(&0));
        assert_eq!(graph.parent_map().get(&1), Some(&0));
    }

    #[test]
    fn test_cycle_protection() {
        let mut graph = DeduplicationGraph::new();
        // 1 -> 2 -> 1 (corrupted cycle)
        graph.record_duplicate(1, 2);
        graph.record_duplicate(2, 1);

        // Does not hang in infinite loop
        let canonical = graph.find_canonical(1);
        assert!(canonical == 1 || canonical == 2);
    }
}
