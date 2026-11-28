//! Tree-level visibility analysis for raw scanned directory inventories.
//!
//! Computes in a single O(D) pass which directories contain at least one
//! visible regular file in their subtrees (active for directory limits) and
//! which directories have no visible files (omitted from `max_dirs`/`max_depth`
//! while still subject to scan-time allow/deny policies).

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

use crate::project::normalize_for_matching;

use super::violation::DirStats;

/// Normalized view over a raw scanned directory map (`HashMap<PathBuf, DirStats>`).
pub(super) struct StructureTree<'a> {
    entries: HashMap<PathBuf, (&'a PathBuf, &'a DirStats)>,
    populated: HashSet<PathBuf>,
}

impl<'a> StructureTree<'a> {
    /// Analyze a raw scanned directory tree in O(D) time.
    ///
    /// A directory is marked populated iff it directly contains at least one
    /// visible file (`!stats.files.is_empty()`) or has a descendant in
    /// `dir_stats` that does.
    pub(super) fn analyze(dir_stats: &'a HashMap<PathBuf, DirStats>) -> Self {
        let mut entries: HashMap<PathBuf, (&'a PathBuf, &'a DirStats)> =
            HashMap::with_capacity(dir_stats.len());
        for (path, stats) in dir_stats {
            let norm = normalize_for_matching(path);
            let should_insert = entries
                .get(&norm)
                .is_none_or(|(_, existing)| existing.files.is_empty() && !stats.files.is_empty());
            if should_insert {
                entries.insert(norm, (path, stats));
            }
        }

        let mut populated = HashSet::new();
        for (norm_path, (_, stats)) in &entries {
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

        Self { entries, populated }
    }

    /// Look up the original path and raw stats for `path` (normalized).
    pub(super) fn entry(&self, path: &Path) -> Option<(&'a PathBuf, &'a DirStats)> {
        self.entries.get(&normalize_for_matching(path)).copied()
    }

    /// Return `true` if `norm_path`'s subtree contains at least one visible file.
    pub(super) fn is_populated(&self, norm_path: &Path) -> bool {
        self.populated.contains(norm_path)
    }

    /// Number of directories whose subtrees contain at least one visible file.
    pub(super) fn active_dir_count(&self) -> usize {
        self.populated.len()
    }

    /// Iterate over all populated directories as `(normalized_path, original_path, raw_stats)`.
    pub(super) fn populated_entries(
        &self,
    ) -> impl Iterator<Item = (&Path, &'a PathBuf, &'a DirStats)> + '_ {
        self.entries.iter().filter_map(|(norm, &(path, stats))| {
            self.populated
                .contains(norm)
                .then_some((norm.as_path(), path, stats))
        })
    }

    /// Iterate over all directories whose subtrees contain no visible files as
    /// `(normalized_path, original_path)`.
    pub(super) fn unpopulated_entries(&self) -> impl Iterator<Item = (&Path, &'a PathBuf)> + '_ {
        self.entries.iter().filter_map(|(norm, &(path, _))| {
            (!self.populated.contains(norm)).then_some((norm.as_path(), path))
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
