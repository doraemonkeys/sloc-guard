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

use crate::checker::{DirStats, InvalidDirTreeError, ScannedDirTree, StructureViolation};
use crate::error::Result;
use crate::project::{ProjectPaths, UNROOTED_PROJECT_PATHS};

/// Result of unified directory scan with raw structure stats.
#[derive(Debug, Clone, Default)]
pub struct ScanResult {
    /// All file paths discovered during scanning.
    pub files: Vec<PathBuf>,
    /// Raw directory statistics: immediate child inventory and depth for every
    /// directory reached by the scan (not pruned itself by `scanner.exclude`,
    /// `.gitignore`, or symlink handling).
    pub dir_stats: HashMap<PathBuf, DirStats>,
    /// Allowlist/denylist/naming violations detected during scanning.
    pub allowlist_violations: Vec<StructureViolation>,
}

/// Structure-checking inputs after physical tree validation and logical-path rebasing.
///
/// Building [`ScannedDirTree`] before rebasing preserves parent/child topology even when
/// logical paths fold `..` segments across the configuration root (e.g., `-c configs/foo.toml .`
/// or `check ..`).
#[derive(Debug, Clone, Default)]
pub struct RebasedStructureScan {
    /// Logical file paths (configuration-root-relative) for sibling checking.
    pub files: Vec<PathBuf>,
    /// Validated, pre-analyzed directory tree rebased to logical paths.
    pub dir_tree: ScannedDirTree,
    /// Allowlist/denylist/naming violations rebased to logical paths.
    pub allowlist_violations: Vec<StructureViolation>,
}

impl ScanResult {
    /// Merge another scan result into this one.
    pub(crate) fn merge(&mut self, other: Self) {
        self.files.extend(other.files);
        self.dir_stats.extend(other.dir_stats);
        self.allowlist_violations.extend(other.allowlist_violations);
    }

    /// Consume this scan result and build a validated [`ScannedDirTree`] without cloning
    /// directory inventories.
    ///
    /// # Errors
    /// Returns [`InvalidDirTreeError`] if `dir_stats` violates parent/child closure.
    pub fn into_dir_tree(self) -> std::result::Result<ScannedDirTree, InvalidDirTreeError> {
        ScannedDirTree::try_from_dir_stats(self.dir_stats)
    }

    /// Validate and analyze the directory tree in physical path space, then project it into
    /// configuration-root-relative logical paths.
    ///
    /// # Errors
    /// Returns [`InvalidDirTreeError`] if `dir_stats` violates parent/child closure.
    pub(crate) fn into_rebased_dir_tree(
        self,
        project_paths: &ProjectPaths,
    ) -> std::result::Result<ScannedDirTree, InvalidDirTreeError> {
        let mut dir_tree = ScannedDirTree::try_from_dir_stats(self.dir_stats)?;
        dir_tree.rebase_logical_paths(project_paths);
        Ok(dir_tree)
    }

    /// Validate the directory tree in physical path space, then rebase the tree, file list,
    /// and scan-time allowlist violations to configuration-root-relative logical paths.
    ///
    /// Directory traversal initially retains physical paths so files can be opened and filtered by
    /// git. Callers should clone the physical file list before calling this method.
    ///
    /// # Errors
    /// Returns [`InvalidDirTreeError`] if `dir_stats` violates parent/child closure.
    pub(crate) fn into_rebased_structure(
        mut self,
        project_paths: &ProjectPaths,
    ) -> std::result::Result<RebasedStructureScan, InvalidDirTreeError> {
        let mut dir_tree = ScannedDirTree::try_from_dir_stats(self.dir_stats)?;
        dir_tree.rebase_logical_paths(project_paths);

        for file in &mut self.files {
            *file = project_paths.logical(file);
        }

        for violation in &mut self.allowlist_violations {
            violation.path = project_paths.logical(&violation.path);
        }

        Ok(RebasedStructureScan {
            files: self.files,
            dir_tree,
            allowlist_violations: self.allowlist_violations,
        })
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
