//! Validated directory tree and visibility analysis for structure checking.
//!
//! [`ScannedDirTree`] enforces at construction time that every immediate child
//! directory listed in any parent's [`DirStats::dirs`] also exists in the tree,
//! preventing incomplete hand-built maps from silently dropping subdirectories
//! as unpopulated. In a single O(D) pass, it computes which directories contain
//! at least one visible regular file in their subtrees (active for directory
//! limits) and which have no visible files (omitted from `max_dirs`/`max_depth`
//! while still subject to scan-time allow/deny policies).

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::error::SlocGuardError;
use crate::project::normalize_for_matching;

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

/// Validated, pre-analyzed directory tree consumed by [`super::StructureChecker`].
///
/// Guarantees child closure (every child listed in `DirStats::dirs` has a
/// corresponding entry) and precomputes populated vs no-visible-file subtrees
/// in O(D) time so both `check_with_report` and `explain` share one source of
/// truth without re-analyzing the tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScannedDirTree {
    entries: HashMap<PathBuf, (PathBuf, DirStats)>,
    populated: HashSet<PathBuf>,
}

impl ScannedDirTree {
    /// Create an empty directory tree.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Build a validated directory tree from a raw scanned directory map in O(D) time.
    ///
    /// A directory is marked populated iff it directly contains at least one
    /// visible file (`!stats.files.is_empty()`) or has a descendant in the tree
    /// that does.
    ///
    /// # Errors
    /// Returns [`InvalidDirTreeError::MissingChildDirectory`] if any directory's
    /// `DirStats::dirs` lists a child directory that is not present in `dir_stats`.
    pub fn try_from_dir_stats(
        dir_stats: &HashMap<PathBuf, DirStats>,
    ) -> std::result::Result<Self, InvalidDirTreeError> {
        let entries = normalize_and_dedup_entries(dir_stats);
        validate_child_closure(&entries)?;
        let populated = compute_populated(&entries);
        Ok(Self { entries, populated })
    }

    /// Total number of scanned directories in the tree (populated + no-visible-file).
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Return `true` if the tree contains no directories.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Return `true` if `path` (normalized) is present in the scanned tree.
    #[must_use]
    pub fn contains(&self, path: &Path) -> bool {
        self.entries.contains_key(&normalize_for_matching(path))
    }

    /// Return the raw scanned child inventory for `path` (normalized), if present.
    #[must_use]
    pub fn raw_stats(&self, path: &Path) -> Option<&DirStats> {
        self.entries
            .get(&normalize_for_matching(path))
            .map(|(_, stats)| stats)
    }

    /// Return `true` if `path`'s subtree contains at least one visible regular file.
    #[must_use]
    pub fn is_populated(&self, path: &Path) -> bool {
        self.populated.contains(&normalize_for_matching(path))
    }

    /// Number of directories whose subtrees contain at least one visible file.
    #[must_use]
    pub fn active_dir_count(&self) -> usize {
        self.populated.len()
    }

    /// Look up the original path and raw stats for `path` (normalized).
    pub(super) fn entry(&self, path: &Path) -> Option<(&PathBuf, &DirStats)> {
        self.entry_normalized(&normalize_for_matching(path))
    }

    /// Look up the original path and raw stats by an already-normalized key.
    pub(super) fn entry_normalized(&self, norm_path: &Path) -> Option<(&PathBuf, &DirStats)> {
        self.entries
            .get(norm_path)
            .map(|(orig, stats)| (orig, stats))
    }

    /// Return `true` if an already-normalized path is populated.
    pub(super) fn is_populated_normalized(&self, norm_path: &Path) -> bool {
        self.populated.contains(norm_path)
    }

    /// Iterate over all populated directories as `(normalized_path, original_path, raw_stats)`.
    pub(super) fn populated_entries(&self) -> impl Iterator<Item = (&Path, &PathBuf, &DirStats)> {
        self.entries.iter().filter_map(|(norm, (path, stats))| {
            self.populated
                .contains(norm)
                .then_some((norm.as_path(), path, stats))
        })
    }

    /// Iterate over all directories whose subtrees contain no visible files as
    /// `(normalized_path, original_path, raw_stats)`.
    pub(super) fn unpopulated_entries(&self) -> impl Iterator<Item = (&Path, &PathBuf, &DirStats)> {
        self.entries.iter().filter_map(|(norm, (path, stats))| {
            (!self.populated.contains(norm)).then_some((norm.as_path(), path, stats))
        })
    }

    /// Partition a populated directory's immediate child directories into:
    /// - populated child directory names (retained for `count_exclude` and `max_dirs`)
    /// - sorted names of child directories omitted because their subtrees contain no visible files
    pub(super) fn partition_child_dirs<'b>(
        &self,
        norm_parent: &Path,
        dirs: &'b [OsString],
    ) -> (Vec<&'b OsString>, Vec<String>) {
        let mut populated_dirs = Vec::with_capacity(dirs.len());
        let mut omitted_no_file_dirs = Vec::new();

        for name in dirs {
            let child = child_normalized(norm_parent, name);
            if self.populated.contains(&child) {
                populated_dirs.push(name);
            } else {
                omitted_no_file_dirs.push(name.to_string_lossy().into_owned());
            }
        }

        omitted_no_file_dirs.sort_unstable();
        (populated_dirs, omitted_no_file_dirs)
    }

    /// Sort immediate child directory names for deterministic diagnostic output.
    pub(super) fn sorted_child_dir_names(dirs: &[OsString]) -> Vec<String> {
        let mut names: Vec<String> = dirs
            .iter()
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort_unstable();
        names
    }
}

impl TryFrom<&HashMap<PathBuf, DirStats>> for ScannedDirTree {
    type Error = InvalidDirTreeError;

    fn try_from(dir_stats: &HashMap<PathBuf, DirStats>) -> std::result::Result<Self, Self::Error> {
        Self::try_from_dir_stats(dir_stats)
    }
}

impl TryFrom<HashMap<PathBuf, DirStats>> for ScannedDirTree {
    type Error = InvalidDirTreeError;

    fn try_from(dir_stats: HashMap<PathBuf, DirStats>) -> std::result::Result<Self, Self::Error> {
        Self::try_from_dir_stats(&dir_stats)
    }
}

/// Normalize keys into logical matching space, resolving any alias collisions
/// (e.g., `./src` vs `src`) deterministically regardless of `HashMap` iteration order.
fn normalize_and_dedup_entries(
    dir_stats: &HashMap<PathBuf, DirStats>,
) -> HashMap<PathBuf, (PathBuf, DirStats)> {
    let mut entries: HashMap<PathBuf, (PathBuf, DirStats)> =
        HashMap::with_capacity(dir_stats.len());

    for (path, stats) in dir_stats {
        let norm = normalize_for_matching(path);
        let should_insert = entries
            .get(&norm)
            .is_none_or(|(existing_path, existing_stats)| {
                entry_priority(path, stats) > entry_priority(existing_path, existing_stats)
            });
        if should_insert {
            entries.insert(norm, (path.clone(), stats.clone()));
        }
    }

    entries
}

/// Strict total order for deterministic collision resolution between distinct keys
/// that normalize to the same logical path: prefer populated entries, richer inventories,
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

/// Verify that every immediate child directory listed in `DirStats::dirs` exists in `entries`.
/// Reports the lexicographically smallest missing child for deterministic error output.
fn validate_child_closure(
    entries: &HashMap<PathBuf, (PathBuf, DirStats)>,
) -> std::result::Result<(), InvalidDirTreeError> {
    let mut first_missing: Option<(PathBuf, String, PathBuf)> = None;

    for (norm_parent, (orig_parent, stats)) in entries {
        for name in &stats.dirs {
            let child = child_normalized(norm_parent, name);
            if !entries.contains_key(&child) {
                let candidate = (
                    orig_parent.clone(),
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
    }

    if let Some((parent, child_name, expected_path)) = first_missing {
        return Err(InvalidDirTreeError::MissingChildDirectory {
            parent,
            child_name,
            expected_path,
        });
    }

    Ok(())
}

/// Mark every directory containing visible files and all of its in-tree ancestors in O(D) time.
fn compute_populated(entries: &HashMap<PathBuf, (PathBuf, DirStats)>) -> HashSet<PathBuf> {
    let mut populated = HashSet::new();
    for (norm_path, (_, stats)) in entries {
        if stats.files.is_empty() {
            continue;
        }
        let mut current = Some(norm_path.as_path());
        while let Some(dir) = current {
            if !entries.contains_key(dir) || !populated.insert(dir.to_path_buf()) {
                break;
            }
            current = parent_normalized(dir);
        }
    }
    populated
}

/// Parent path in normalized logical-path space.
///
/// The configuration root normalizes to `""` (`None` parent), `"src"` has parent
/// `""`, and parent-traversal components (`".."`, `"../.."`) stop climbing so
/// paths outside the configuration root never wrap back into `""`.
pub(super) fn parent_normalized(norm_path: &Path) -> Option<&Path> {
    if norm_path.as_os_str().is_empty()
        || matches!(
            norm_path.components().next_back(),
            Some(Component::ParentDir)
        )
    {
        return None;
    }
    norm_path.parent()
}

/// Child path in normalized logical-path space.
pub(super) fn child_normalized(norm_parent: &Path, name: &OsStr) -> PathBuf {
    if norm_parent.as_os_str().is_empty() {
        normalize_for_matching(Path::new(name))
    } else {
        normalize_for_matching(&norm_parent.join(name))
    }
}
