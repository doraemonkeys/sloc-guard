mod allowlist;
mod composite;
mod directory;
mod filter;
mod structure_config;
mod structure_scan;

pub use allowlist::{AllowlistRule, AllowlistRuleBuilder};
pub use composite::{CompositeScanner, scan_files, scan_files_with_project_paths};
pub use directory::DirectoryScanner;
pub use filter::{DirectoryPruner, FileFilter, GlobFilter};
pub use structure_config::StructureScanConfig;

#[cfg(test)]
pub use structure_config::TestConfigParams;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::checker::{DirStats, StructureViolation};
use crate::error::Result;
use crate::project::{ProjectPaths, UNROOTED_PROJECT_PATHS};

/// Outcome for a directory reached during structure-aware scanning
/// (not pruned itself by `scanner.exclude`, `.gitignore`, or symlink handling).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannedDir {
    /// Directory is evaluated by structure checks.
    ///
    /// When `ignore_empty_dirs` is enabled, any immediate physically empty child
    /// directories omitted from `DirStats::dirs` are tallied in
    /// `DirStats::ignored_empty_dirs`.
    Active(DirStats),
    /// Directory subtree is physically empty (no entries on disk, or only
    /// physically empty subdirectories) and was omitted because
    /// `structure.ignore_empty_dirs` is enabled.
    Empty,
    /// Directory subtree contains physical entries on disk, but every entry was
    /// filtered out by `.gitignore`, `scanner.exclude`, or no-follow symlink
    /// handling. Always omitted regardless of `ignore_empty_dirs`.
    AllEntriesExcluded,
}

impl ScannedDir {
    /// Return the directory inventory if this directory is active for structure checks.
    #[must_use]
    pub const fn stats(&self) -> Option<&DirStats> {
        match self {
            Self::Active(stats) => Some(stats),
            Self::Empty | Self::AllEntriesExcluded => None,
        }
    }

    /// Return `true` if this directory was ignored because its subtree is physically empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    /// Return `true` if this directory was skipped because all of its entries were excluded.
    #[must_use]
    pub const fn is_all_entries_excluded(&self) -> bool {
        matches!(self, Self::AllEntriesExcluded)
    }
}

/// Result of unified directory scan with structure stats.
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    /// All file paths discovered during scanning.
    pub files: Vec<PathBuf>,
    /// Directories reached by the scan, keyed by path.
    ///
    /// Storing active, physically empty, and filter-emptied directories in a
    /// single map makes overlapping membership unrepresentable at the type level.
    pub directories: HashMap<PathBuf, ScannedDir>,
    /// Allowlist violations detected during scanning.
    pub allowlist_violations: Vec<StructureViolation>,
}

impl ScanResult {
    /// Look up active directory stats for `path`, if it survived pruning.
    #[must_use]
    pub fn dir_stats(&self, path: &Path) -> Option<&DirStats> {
        self.directories.get(path).and_then(ScannedDir::stats)
    }

    /// Return `true` if `path` was reached by the scan and ignored as physically empty.
    #[must_use]
    pub fn is_empty_dir(&self, path: &Path) -> bool {
        self.directories.get(path).is_some_and(ScannedDir::is_empty)
    }

    /// Return `true` if `path` was reached by the scan but all of its entries were excluded.
    #[must_use]
    pub fn has_all_entries_excluded(&self, path: &Path) -> bool {
        self.directories
            .get(path)
            .is_some_and(ScannedDir::is_all_entries_excluded)
    }

    /// Return `true` if at least one active directory survived scanning.
    #[must_use]
    pub fn has_active_dirs(&self) -> bool {
        self.directories
            .values()
            .any(|dir| matches!(dir, ScannedDir::Active(_)))
    }

    /// Iterate over all active (non-ignored) directories and their stats.
    pub fn active_dirs(&self) -> impl Iterator<Item = (&PathBuf, &DirStats)> {
        self.directories
            .iter()
            .filter_map(|(path, dir)| dir.stats().map(|stats| (path, stats)))
    }

    /// Count all physically empty directories across the scanned tree that were ignored.
    ///
    /// Unlike `DirStats::ignored_empty_dirs` (which tallies immediate children of one
    /// active directory), this counts every `ScannedDir::Empty` node in the scan result.
    #[must_use]
    pub fn total_ignored_empty_dirs(&self) -> usize {
        self.directories
            .values()
            .filter(|dir| dir.is_empty())
            .count()
    }

    /// Count all directories across the scanned tree whose entries were all excluded.
    #[must_use]
    pub fn total_excluded_only_dirs(&self) -> usize {
        self.directories
            .values()
            .filter(|dir| dir.is_all_entries_excluded())
            .count()
    }

    /// Insert a directory outcome with precedence `Active` > `AllEntriesExcluded` > `Empty`.
    fn insert_directory(target: &mut HashMap<PathBuf, ScannedDir>, path: PathBuf, dir: ScannedDir) {
        match (target.get(&path), &dir) {
            (Some(ScannedDir::Active(_)), ScannedDir::Empty | ScannedDir::AllEntriesExcluded)
            | (Some(ScannedDir::AllEntriesExcluded), ScannedDir::Empty) => {}
            _ => {
                target.insert(path, dir);
            }
        }
    }

    /// Merge another scan result into this one.
    pub(crate) fn merge(&mut self, other: Self) {
        self.files.extend(other.files);
        for (path, dir) in other.directories {
            Self::insert_directory(&mut self.directories, path, dir);
        }
        self.allowlist_violations.extend(other.allowlist_violations);
    }

    /// Rebase paths used for rules, output, and persistent identity to the configuration root.
    ///
    /// Directory traversal initially retains physical paths so files can be opened and filtered by
    /// git. Callers should clone the physical file list before rebasing it for structure checks.
    pub(crate) fn rebase_logical_paths(&mut self, project_paths: &ProjectPaths) {
        for file in &mut self.files {
            *file = project_paths.logical(file);
        }

        let mut rebased = HashMap::with_capacity(self.directories.len());
        for (path, mut dir) in std::mem::take(&mut self.directories) {
            let logical = project_paths.logical(&path);
            if let ScannedDir::Active(ref mut stats) = dir
                && project_paths.config_root().is_some()
            {
                stats.depth = project_paths.logical_depth(&path);
            }
            Self::insert_directory(&mut rebased, logical, dir);
        }
        self.directories = rebased;

        for violation in &mut self.allowlist_violations {
            violation.path = project_paths.logical(&violation.path);
        }
    }
}

/// Trait for scanning directories and finding files.
///
/// Implementations must be thread-safe (`Send + Sync`) for parallel processing.
pub trait FileScanner: Send + Sync {
    /// Path namespace used by this scanner's configured globs and logical conversion.
    fn project_paths(&self) -> &ProjectPaths {
        &UNROOTED_PROJECT_PATHS
    }

    /// Scan a directory and return all matching file paths.
    ///
    /// # Errors
    /// Returns an error if the directory cannot be read.
    fn scan(&self, root: &Path) -> Result<Vec<PathBuf>>;

    /// Scan multiple directories and return all matching file paths.
    ///
    /// Default implementation calls `scan` for each path.
    ///
    /// # Errors
    /// Returns an error if any directory cannot be read.
    fn scan_all(&self, paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let mut all_files = Vec::new();
        for path in paths {
            all_files.extend(self.scan(path)?);
        }
        Ok(all_files)
    }

    /// Scan a directory with structure-aware statistics collection.
    ///
    /// Returns files, directory statistics, and allowlist violations in a single traversal.
    ///
    /// # Errors
    /// Returns an error if the directory cannot be read.
    fn scan_with_structure(
        &self,
        root: &Path,
        structure_config: Option<&StructureScanConfig>,
    ) -> Result<ScanResult>;

    /// Scan multiple directories with structure-aware statistics collection.
    ///
    /// # Errors
    /// Returns an error if any directory cannot be read.
    fn scan_all_with_structure(
        &self,
        paths: &[PathBuf],
        structure_config: Option<&StructureScanConfig>,
    ) -> Result<ScanResult> {
        let mut combined = ScanResult::default();
        for path in paths {
            combined.merge(self.scan_with_structure(path, structure_config)?);
        }
        Ok(combined)
    }
}

#[cfg(test)]
mod allowlist_tests;
#[cfg(test)]
mod composite_tests;
#[cfg(test)]
mod directory_tests;
#[cfg(test)]
mod global_allow_tests;
#[cfg(test)]
mod global_deny_tests;
#[cfg(test)]
mod naming_pattern_tests;
#[cfg(test)]
mod structure_config_tests;
#[cfg(test)]
mod structure_scan_tests;
