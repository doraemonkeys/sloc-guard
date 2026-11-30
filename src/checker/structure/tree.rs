//! Validated directory tree and visibility analysis for structure checking.
//!
//! [`ScannedDirTree`] enforces at construction time that every immediate child
//! directory listed in any parent's [`DirStats::dirs`] also exists in the tree,
//! preventing incomplete hand-built maps from silently dropping subdirectories
//! as unpopulated. In a single O(D) pass, it links explicit parent/child edges
//! and computes which directories contain at least one visible regular file in
//! their subtrees (active for directory limits) versus those with no visible
//! files (omitted from `max_dirs`/`max_depth` while still subject to scan-time
//! allow/deny policies).
//!
//! Separating topology from logical-path projection allows callers to build and
//! validate the tree in physical path space first, then rebase paths to the
//! configuration root via [`ScannedDirTree::rebase_logical_paths`] without
//! breaking ancestry when `..` segments fold (e.g., `-c configs/foo.toml .` or
//! `sloc-guard check ..`).

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::error::SlocGuardError;
use crate::project::{ProjectPaths, normalize_for_matching};

use super::violation::DirStats;

/// Error returned when constructing a [`ScannedDirTree`] from an inconsistent
/// raw directory inventory map.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidDirTreeError {
    /// A directory lists a child directory name in [`DirStats::dirs`], but the
    /// child directory itself is absent from the tree.
    #[error(
        "incomplete directory tree: '{}' lists child directory '{}', but '{}' is missing from the tree",
        parent.display(),
        child_name,
        expected_path.display()
    )]
    MissingChildDirectory {
        parent: PathBuf,
        child_name: String,
        expected_path: PathBuf,
    },
}

impl From<InvalidDirTreeError> for SlocGuardError {
    fn from(err: InvalidDirTreeError) -> Self {
        Self::InvalidDirTree(err.to_string())
    }
}

/// In-tree parent edge retaining the slot in the parent's `DirStats::dirs`.
///
/// Storing `dir_slot` makes child-basename lookup O(1) without duplicating names,
/// even after logical rebasing folds a child's path (e.g. `..` -> `.`).
#[derive(Debug, Clone, Copy)]
struct ParentLink {
    node_id: usize,
    dir_slot: usize,
}

#[derive(Debug, Clone)]
struct DirNode {
    /// Display/matching path (physical prior to rebasing; logical afterwards).
    path: PathBuf,
    /// Normalized key corresponding to [`Self::path`] in [`ScannedDirTree::index`].
    norm_path: PathBuf,
    /// Raw immediate child inventory and depth.
    stats: DirStats,
    /// Validated in-tree parent derived from `DirStats::dirs` edges so subsequent
    /// logical rebasing cannot sever ancestry when paths fold across the config root.
    parent: Option<ParentLink>,
    /// Resolved child node indices corresponding 1-to-1 with [`DirStats::dirs`].
    child_nodes: Vec<usize>,
    /// `true` iff this directory or an in-tree descendant has at least one visible file.
    populated: bool,
}

/// Borrowed view of a validated directory node in [`ScannedDirTree`].
///
/// Separates the preserved display/reporting path ([`Self::path`]) from the
/// normalized matching key ([`Self::norm_path`]) so callers keep display paths
/// intact for violations while performing rule matching and child-path
/// derivation strictly in normalized path space.
#[derive(Clone, Copy)]
pub(super) struct ScannedDirEntry<'a> {
    pub(super) id: usize,
    pub(super) path: &'a Path,
    pub(super) norm_path: &'a Path,
    pub(super) stats: &'a DirStats,
    pub(super) populated: bool,
}

/// Validated, pre-analyzed directory tree consumed by [`super::StructureChecker`].
///
/// Guarantees child closure (every child listed in `DirStats::dirs` has a
/// corresponding entry), preserves explicit parent/child topology across logical
/// rebasing, and precomputes populated vs no-visible-file subtrees in O(D) time
/// so both `check_with_report` and `explain` share one source of truth.
#[derive(Debug, Clone, Default)]
pub struct ScannedDirTree {
    nodes: Vec<DirNode>,
    index: HashMap<PathBuf, usize>,
    active_count: usize,
}

impl PartialEq for ScannedDirTree {
    fn eq(&self, other: &Self) -> bool {
        if self.nodes.len() != other.nodes.len() || self.active_count != other.active_count {
            return false;
        }
        self.index.iter().all(|(norm, &lhs_id)| {
            let Some(&rhs_id) = other.index.get(norm) else {
                return false;
            };
            let lhs = &self.nodes[lhs_id];
            let rhs = &other.nodes[rhs_id];
            let lhs_parent = lhs
                .parent
                .map(|p| self.nodes[p.node_id].norm_path.as_path());
            let rhs_parent = rhs
                .parent
                .map(|p| other.nodes[p.node_id].norm_path.as_path());
            lhs.path == rhs.path
                && lhs.stats == rhs.stats
                && lhs.populated == rhs.populated
                && lhs_parent == rhs_parent
                && lhs.child_nodes.len() == rhs.child_nodes.len()
                && lhs
                    .child_nodes
                    .iter()
                    .zip(&rhs.child_nodes)
                    .all(|(&lc, &rc)| self.nodes[lc].norm_path == other.nodes[rc].norm_path)
        })
    }
}

impl Eq for ScannedDirTree {}

impl ScannedDirTree {
    /// Create an empty directory tree.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Build a validated directory tree from an owned raw scanned directory map in O(D) time.
    ///
    /// Consumes `dir_stats` by value to avoid deep-cloning directory inventories.
    /// A directory is marked populated iff it directly contains at least one
    /// visible file (`!stats.files.is_empty()`) or has an in-tree descendant that does.
    ///
    /// # Errors
    /// Returns [`InvalidDirTreeError::MissingChildDirectory`] if any directory's
    /// `DirStats::dirs` lists a child directory that is not present in `dir_stats`.
    pub fn try_from_dir_stats(
        dir_stats: HashMap<PathBuf, DirStats>,
    ) -> std::result::Result<Self, InvalidDirTreeError> {
        let (mut nodes, index) = normalize_and_dedup_owned(dir_stats);
        link_and_validate_children(&mut nodes, &index)?;
        let active_count = compute_populated(&mut nodes);
        Ok(Self {
            nodes,
            index,
            active_count,
        })
    }

    /// Project all node paths and depths into the configuration-root-relative logical namespace
    /// while preserving the validated parent/child topology and populated flags.
    pub fn rebase_logical_paths(&mut self, project_paths: &ProjectPaths) {
        if !project_paths.is_rooted() || self.nodes.is_empty() {
            return;
        }

        let mut new_index = HashMap::with_capacity(self.nodes.len());
        // Preserve pre-rebase physical paths by move (zero clones) so collision compaction
        // can still break ties deterministically after `node.path` holds the shared logical path.
        let mut original_paths = Vec::with_capacity(self.nodes.len());
        let mut has_collisions = false;

        for (id, node) in self.nodes.iter_mut().enumerate() {
            let (logical, depth) = project_paths.logical_with_depth(&node.path);
            node.stats.depth = depth;
            node.norm_path = normalize_for_matching(&logical);
            original_paths.push(std::mem::replace(&mut node.path, logical));
            if new_index.insert(node.norm_path.clone(), id).is_some() {
                has_collisions = true;
            }
        }

        if !has_collisions {
            self.index = new_index;
            return;
        }

        // Overlapping multi-root scans (e.g. `src` and `./sub/../src`) can project
        // distinct physical paths onto the same logical path; compact deterministically.
        self.compact_rebased_collisions(&original_paths);
    }

    fn compact_rebased_collisions(&mut self, original_paths: &[PathBuf]) {
        let mut winner_by_norm: HashMap<PathBuf, usize> = HashMap::with_capacity(self.nodes.len());
        for (id, node) in self.nodes.iter().enumerate() {
            let replace = winner_by_norm
                .get(&node.norm_path)
                .is_none_or(|&existing_id| {
                    let existing = &self.nodes[existing_id];
                    rebase_collision_priority(node, &original_paths[id])
                        > rebase_collision_priority(existing, &original_paths[existing_id])
                });
            if replace {
                winner_by_norm.insert(node.norm_path.clone(), id);
            }
        }

        let old_to_winner: Vec<usize> = self
            .nodes
            .iter()
            .map(|node| winner_by_norm[&node.norm_path])
            .collect();

        let mut winner_to_new: Vec<Option<usize>> = vec![None; self.nodes.len()];
        let mut compacted = Vec::with_capacity(winner_by_norm.len());
        let mut index = HashMap::with_capacity(winner_by_norm.len());

        for (old_id, node) in std::mem::take(&mut self.nodes).into_iter().enumerate() {
            if old_to_winner[old_id] == old_id {
                let new_id = compacted.len();
                winner_to_new[old_id] = Some(new_id);
                index.insert(node.norm_path.clone(), new_id);
                compacted.push(node);
            }
        }

        let remap = |old_id: usize| {
            winner_to_new[old_to_winner[old_id]]
                .expect("every winner id was assigned a compacted index")
        };

        // Rebuild parent links strictly from surviving `child_nodes` so discarded losers
        // cannot leave one-way child -> winner edges when colliding entries had different `dirs`.
        for node in &mut compacted {
            node.parent = None;
            for child in &mut node.child_nodes {
                *child = remap(*child);
            }
        }
        for parent_id in 0..compacted.len() {
            for dir_slot in 0..compacted[parent_id].child_nodes.len() {
                let child_id = compacted[parent_id].child_nodes[dir_slot];
                if child_id != parent_id {
                    compacted[child_id].parent = Some(ParentLink {
                        node_id: parent_id,
                        dir_slot,
                    });
                }
            }
        }

        // Propagate winner populated flags upward along rebuilt parent links (e.g. when a
        // populated detached root replaced an unpopulated child attached to a surviving parent).
        let active_count = propagate_populated_upward(&mut compacted);

        self.nodes = compacted;
        self.index = index;
        self.active_count = active_count;
    }

    /// Total number of scanned directories in the tree (populated + no-visible-file).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Return `true` if the tree contains no directories.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Return `true` if `path` (normalized) is present in the scanned tree.
    #[must_use]
    pub fn contains(&self, path: &Path) -> bool {
        self.index.contains_key(&normalize_for_matching(path))
    }

    /// Return the raw scanned child inventory for `path` (normalized), if present.
    #[must_use]
    pub fn raw_stats(&self, path: &Path) -> Option<&DirStats> {
        self.index
            .get(&normalize_for_matching(path))
            .map(|&id| &self.nodes[id].stats)
    }

    /// Return `true` if `path`'s subtree contains at least one visible regular file.
    #[must_use]
    pub fn is_populated(&self, path: &Path) -> bool {
        self.index
            .get(&normalize_for_matching(path))
            .is_some_and(|&id| self.nodes[id].populated)
    }

    /// Number of directories whose subtrees contain at least one visible file.
    #[must_use]
    pub const fn active_dir_count(&self) -> usize {
        self.active_count
    }

    fn entry(&self, id: usize) -> ScannedDirEntry<'_> {
        let node = &self.nodes[id];
        ScannedDirEntry {
            id,
            path: &node.path,
            norm_path: &node.norm_path,
            stats: &node.stats,
            populated: node.populated,
        }
    }

    /// Look up a node by an already-normalized path key.
    pub(super) fn lookup_normalized(&self, norm_path: &Path) -> Option<ScannedDirEntry<'_>> {
        self.index.get(norm_path).map(|&id| self.entry(id))
    }

    /// Return `(parent_norm_path, child_basename)` for `node_id`'s validated
    /// in-tree parent, if any.
    pub(super) fn parent_norm_path_and_name(&self, node_id: usize) -> Option<(&Path, &OsStr)> {
        let link = self.nodes[node_id].parent?;
        let parent = &self.nodes[link.node_id];
        Some((
            parent.norm_path.as_path(),
            parent.stats.dirs[link.dir_slot].as_os_str(),
        ))
    }

    /// Iterate over all populated directories.
    pub(super) fn populated_entries(&self) -> impl Iterator<Item = ScannedDirEntry<'_>> {
        (0..self.nodes.len())
            .filter(|&id| self.nodes[id].populated)
            .map(|id| self.entry(id))
    }

    /// Iterate over all directories whose subtrees contain no visible files.
    pub(super) fn unpopulated_entries(&self) -> impl Iterator<Item = ScannedDirEntry<'_>> {
        (0..self.nodes.len())
            .filter(|&id| !self.nodes[id].populated)
            .map(|id| self.entry(id))
    }

    /// Iterate over all immediate child directories as `(basename, norm_path)` pairs.
    pub(super) fn child_dirs(&self, node_id: usize) -> impl Iterator<Item = (&OsStr, &Path)> {
        let node = &self.nodes[node_id];
        node.stats
            .dirs
            .iter()
            .zip(&node.child_nodes)
            .map(|(name, &child_id)| (name.as_os_str(), self.nodes[child_id].norm_path.as_path()))
    }

    /// Iterate over populated immediate child directories as `(basename, norm_path)` pairs
    /// without allocating or sorting omitted child names.
    pub(super) fn populated_child_dirs(
        &self,
        node_id: usize,
    ) -> impl Iterator<Item = (&OsStr, &Path)> {
        let node = &self.nodes[node_id];
        node.stats
            .dirs
            .iter()
            .zip(&node.child_nodes)
            .filter_map(|(name, &child_id)| {
                let child = &self.nodes[child_id];
                child
                    .populated
                    .then_some((name.as_os_str(), child.norm_path.as_path()))
            })
    }

    /// Sorted names of immediate child directories omitted because their subtrees
    /// contain no visible files. Reserved for diagnostic output (`explain`).
    pub(super) fn omitted_child_dir_names(&self, node_id: usize) -> Vec<String> {
        let node = &self.nodes[node_id];
        let mut names: Vec<String> = node
            .stats
            .dirs
            .iter()
            .zip(&node.child_nodes)
            .filter(|&(_, &child_id)| !self.nodes[child_id].populated)
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        names
    }
}

impl TryFrom<HashMap<PathBuf, DirStats>> for ScannedDirTree {
    type Error = InvalidDirTreeError;

    fn try_from(dir_stats: HashMap<PathBuf, DirStats>) -> std::result::Result<Self, Self::Error> {
        Self::try_from_dir_stats(dir_stats)
    }
}

/// Normalize keys into matching space by value, moving `DirStats` without deep-cloning
/// and resolving alias collisions (e.g., `./src` vs `src`) deterministically regardless
/// of `HashMap` iteration order.
fn normalize_and_dedup_owned(
    dir_stats: HashMap<PathBuf, DirStats>,
) -> (Vec<DirNode>, HashMap<PathBuf, usize>) {
    let mut nodes: Vec<DirNode> = Vec::with_capacity(dir_stats.len());
    let mut index: HashMap<PathBuf, usize> = HashMap::with_capacity(dir_stats.len());

    for (path, stats) in dir_stats {
        let norm = normalize_for_matching(&path);
        if let Some(&existing_id) = index.get(&norm) {
            let existing = &mut nodes[existing_id];
            if entry_priority(&path, &stats) > entry_priority(&existing.path, &existing.stats) {
                existing.path = path;
                existing.stats = stats;
            }
        } else {
            let id = nodes.len();
            index.insert(norm.clone(), id);
            nodes.push(DirNode {
                path,
                norm_path: norm,
                stats,
                parent: None,
                child_nodes: Vec::new(),
                populated: false,
            });
        }
    }

    (nodes, index)
}

/// Strict total order for deterministic collision resolution between distinct keys
/// that normalize to the same path: prefer populated entries, richer inventories,
/// and lexicographically smaller paths.
const fn entry_priority<'a>(
    path: &'a Path,
    stats: &DirStats,
) -> (bool, usize, usize, Reverse<&'a Path>) {
    (
        !stats.files.is_empty(),
        stats.files.len(),
        stats.dirs.len(),
        Reverse(path),
    )
}

/// Strict total order for deterministic collision compaction after logical rebasing.
///
/// `Reverse(original_path)` must remain the final tie-breaker because pre-rebase physical
/// paths are already unique across `nodes` and would otherwise shadow `parent.is_some()`.
const fn rebase_collision_priority<'a>(
    node: &DirNode,
    original_path: &'a Path,
) -> (bool, bool, usize, usize, bool, Reverse<&'a Path>) {
    (
        node.populated,
        !node.stats.files.is_empty(),
        node.stats.files.len(),
        node.stats.dirs.len(),
        node.parent.is_some(),
        Reverse(original_path),
    )
}

/// Verify that every immediate child directory listed in `DirStats::dirs` exists in `index`
/// and populate explicit `child_nodes` / `parent` links.
///
/// Reports the lexicographically smallest missing child for deterministic error output.
fn link_and_validate_children(
    nodes: &mut [DirNode],
    index: &HashMap<PathBuf, usize>,
) -> std::result::Result<(), InvalidDirTreeError> {
    let mut first_missing: Option<(PathBuf, String, PathBuf)> = None;
    let mut resolved_children: Vec<Vec<usize>> = Vec::with_capacity(nodes.len());
    let mut parent_links: Vec<(usize, ParentLink)> = Vec::new();

    for (parent_id, node) in nodes.iter().enumerate() {
        let mut child_ids = Vec::with_capacity(node.stats.dirs.len());
        for (dir_slot, name) in node.stats.dirs.iter().enumerate() {
            let child = child_normalized(&node.norm_path, name);
            if let Some(&child_id) = index.get(&child) {
                child_ids.push(child_id);
                if child_id != parent_id {
                    parent_links.push((
                        child_id,
                        ParentLink {
                            node_id: parent_id,
                            dir_slot,
                        },
                    ));
                }
            } else {
                let candidate = (
                    node.path.clone(),
                    name.to_string_lossy().into_owned(),
                    child,
                );
                let replace = first_missing
                    .as_ref()
                    .is_none_or(|current| (&candidate.0, &candidate.1) < (&current.0, &current.1));
                if replace {
                    first_missing = Some(candidate);
                }
            }
        }
        resolved_children.push(child_ids);
    }

    if let Some((parent, child_name, expected_path)) = first_missing {
        return Err(InvalidDirTreeError::MissingChildDirectory {
            parent,
            child_name,
            expected_path,
        });
    }

    for (node, child_ids) in nodes.iter_mut().zip(resolved_children) {
        node.child_nodes = child_ids;
    }
    for (child_id, link) in parent_links {
        nodes[child_id].parent = Some(link);
    }

    Ok(())
}

/// Mark every directory containing visible files and all of its in-tree ancestors in O(D) time.
fn compute_populated(nodes: &mut [DirNode]) -> usize {
    let mut active_count = 0;
    for id in 0..nodes.len() {
        if nodes[id].stats.files.is_empty() {
            continue;
        }
        let mut current = Some(id);
        while let Some(node_id) = current {
            if nodes[node_id].populated {
                break;
            }
            nodes[node_id].populated = true;
            active_count += 1;
            current = nodes[node_id].parent.map(|link| link.node_id);
        }
    }
    active_count
}

/// Propagate pre-existing `populated` flags upward after collision compaction and return
/// the total active directory count.
fn propagate_populated_upward(nodes: &mut [DirNode]) -> usize {
    let mut seeds = Vec::new();
    for (id, node) in nodes.iter().enumerate() {
        if node.populated {
            seeds.push(id);
        }
    }
    for id in seeds {
        let mut current = nodes[id].parent.map(|link| link.node_id);
        while let Some(parent_id) = current {
            if nodes[parent_id].populated {
                break;
            }
            nodes[parent_id].populated = true;
            current = nodes[parent_id].parent.map(|link| link.node_id);
        }
    }
    nodes.iter().filter(|node| node.populated).count()
}

/// Child path in normalized path space matching [`normalize_for_matching`].
///
/// Retains a zero-allocation fast path when `norm_parent.join(name)` is already
/// valid UTF-8 with normalized separators and no trailing slash; otherwise falls
/// back to [`normalize_for_matching`] so non-UTF-8 bytes (`Cow::Owned` lossy
/// conversion) and separator normalization stay identical to `index` insertion.
fn child_normalized(norm_parent: &Path, name: &OsStr) -> PathBuf {
    if norm_parent.as_os_str().is_empty() {
        normalize_for_matching(Path::new(name))
    } else {
        let joined = norm_parent.join(name);
        if matches!(
            joined.to_string_lossy(),
            Cow::Borrowed(s) if !s.contains('\\') && !s.ends_with('/')
        ) {
            joined
        } else {
            normalize_for_matching(&joined)
        }
    }
}
