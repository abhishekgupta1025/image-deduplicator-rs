use std::collections::HashMap;

/// Array-backed Disjoint-Set Union (Union-Find) with path compression and union by rank.
/// Tracks the canonical winner ID per root so duplicate resolution stays deterministic.
#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct DeduplicationGraph {
    parent: Vec<usize>,
    rank: Vec<u8>,
    winner: Vec<usize>,
    flattened: HashMap<usize, usize>,
}

impl DeduplicationGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(n: usize) -> Self {
        let mut graph = Self {
            parent: Vec::with_capacity(n),
            rank: Vec::with_capacity(n),
            winner: Vec::with_capacity(n),
            flattened: HashMap::new(),
        };
        graph.ensure_capacity(n);
        graph
    }

    fn ensure_capacity(&mut self, len: usize) {
        while self.parent.len() < len {
            let idx = self.parent.len();
            self.parent.push(idx);
            self.rank.push(0);
            self.winner.push(idx);
        }
    }

    /// Finds the DSU root of `x` using iterative path compression (O(α(N))).
    pub fn find(&mut self, x: usize) -> usize {
        self.ensure_capacity(x + 1);
        let mut root = x;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut curr = x;
        while self.parent[curr] != root {
            let next = self.parent[curr];
            self.parent[curr] = root;
            curr = next;
        }
        root
    }

    /// Unions `dup` into `winner`'s set by rank while preserving `winner`'s canonical asset ID.
    pub fn union(&mut self, dup: usize, winner: usize) {
        let root_dup = self.find(dup);
        let root_win = self.find(winner);
        if root_dup == root_win {
            return;
        }

        let canonical = self.winner[root_win];
        if self.rank[root_dup] < self.rank[root_win] {
            self.parent[root_dup] = root_win;
            self.winner[root_win] = canonical;
        } else if self.rank[root_dup] > self.rank[root_win] {
            self.parent[root_win] = root_dup;
            self.winner[root_dup] = canonical;
        } else {
            self.parent[root_dup] = root_win;
            self.rank[root_win] = self.rank[root_win].saturating_add(1);
            self.winner[root_win] = canonical;
        }
    }

    /// Records that `duplicate_id` is a duplicate of `canonical_id`.
    pub fn record_duplicate(&mut self, duplicate_id: usize, canonical_id: usize) {
        self.union(duplicate_id, canonical_id);
    }

    /// Finds the ultimate canonical winner asset ID for `id`.
    pub fn find_canonical(&mut self, id: usize) -> usize {
        let root = self.find(id);
        self.winner[root]
    }

    /// Flattens all duplicate chains across `0..total_assets` into `parent_map()`.
    pub fn flatten(&mut self, total_assets: usize) {
        self.ensure_capacity(total_assets);
        self.flattened.clear();
        for i in 0..total_assets {
            let canonical = self.find_canonical(i);
            if canonical != i {
                self.flattened.insert(i, canonical);
            }
        }
    }

    pub fn is_duplicate(&mut self, id: usize) -> bool {
        self.find_canonical(id) != id
    }

    pub fn parent_map(&self) -> &HashMap<usize, usize> {
        &self.flattened
    }

    pub fn into_parent_map(self) -> HashMap<usize, usize> {
        self.flattened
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
        assert_eq!(graph.parent_map().get(&0), None);
    }

    #[test]
    fn test_dsu_path_compression_and_deterministic_winner() {
        let mut graph = DeduplicationGraph::with_capacity(6);
        // Build two subtrees and merge them into deterministic winner 0
        graph.union(2, 1);
        graph.union(3, 2);
        graph.union(5, 4);
        graph.union(4, 1);
        graph.union(1, 0);

        for node in 0..6 {
            assert_eq!(graph.find_canonical(node), 0);
        }
        // Path compression flattens parent pointers toward the root
        let root = graph.find(0);
        assert_eq!(graph.find(5), root);
        assert_eq!(graph.parent[5], root);
    }
}
