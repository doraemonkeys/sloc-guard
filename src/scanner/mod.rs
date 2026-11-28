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
    /// Directory subtree contains at least one visible regular file and is
    /// evaluated against directory limits (`max_files`, `max_dirs`, `max_depth`).
    ///
    /// Any immediate child directories omitted because their subtrees have no
    /// visible regular files are tallied in `DirStats::ignored_empty_dirs`.
    Active(DirStats),
    /// Directory subtree contains no visible regular files (physically empty,
    /// nested empty chain, or all entries filtered out by `.gitignore`,
    /// `scanner.exclude`, or no-follow symlink handling). Omitted from
    /// directory limits (`max_dirs`, `max_depth`); directory allow/deny
    /// policies still apply during scanning.
    NoVisibleFiles,
}

impl ScannedDir {
    /// Return the directory inventory if this directory is active for directory limits.
    #[must_use]
    pub const fn stats(&self) -> Option<&DirStats> {
        match self {
            Self::Active(stats) => Some(stats),
            Self::NoVisibleFiles => None,
        }
    }

    /// Return `true` if this directory's subtree contains no visible regular files.
    #[must_use]
    pub const fn has_no_visible_files(&self) -> bool {
        matches!(self, Self::NoVisibleFiles)
    }
}

/// Result of unified directory scan with structure stats.
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    /// All file paths discovered during scanning.
    pub files: Vec<PathBuf>,
    /// Directories reached by the scan, keyed by path.
    ///
    /// Storing active and no-visible-files directories in a single map makes
    /// overlapping membership unrepresentable at the type level.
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

    /// Return `true` if `path` was reached by the scan but its subtree has no visible files.
    #[must_use]
    pub fn has_no_visible_files(&self, path: &Path) -> bool {
        self.directories
            .get(path)
            .is_some_and(ScannedDir::has_no_visible_files)
    }

    /// Iterate over all active (populated) directories and their stats.
    pub fn active_dirs(&self) -> impl Iterator<Item = (&PathBuf, &DirStats)> {
        self.directories
            .iter()
            .filter_map(|(path, dir)| dir.stats().map(|stats| (path, stats)))
    }

    /// Count all directories across the scanned tree omitted for having no visible files.
    ///
    /// Unlike `DirStats::ignored_empty_dirs` (which tallies immediate children of one
    /// active directory), this counts every `ScannedDir::NoVisibleFiles` node in the scan result.
    #[must_use]
    pub fn total_ignored_empty_dirs(&self) -> usize {
        self.directories
            .values()
            .filter(|dir| dir.has_no_visible_files())
            .count()
    }

    /// Insert a directory outcome with precedence `Active` > `NoVisibleFiles`.
    fn insert_directory(target: &mut HashMap<PathBuf, ScannedDir>, path: PathBuf, dir: ScannedDir) {
        if matches!(target.get(&path), Some(ScannedDir::Active(_))) && dir.has_no_visible_files() {
            return;
        }
        target.insert(path, dir);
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
