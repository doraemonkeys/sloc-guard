use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{FileFilter, ScanResult, ScannedDir, StructureScanConfig};
use crate::checker::{DirStats, StructureViolation};
use crate::project::{ProjectPaths, normalize_for_matching};

/// Helper state for structure-aware scanning.
///
/// Shared by both walkdir-based and gitignore-aware directory traversals so
/// directory inventory collection, allow/deny policy checks, and empty-directory
/// pruning for directory limits behave identically under either walker.
pub(super) struct StructureScanState<'a> {
    result: ScanResult,
    dir_entries: HashMap<PathBuf, DirStats>,
    structure_config: Option<&'a StructureScanConfig>,
    project_paths: ProjectPaths,
    scanner_project_paths: ProjectPaths,
    match_identity_path: bool,
}

impl<'a> StructureScanState<'a> {
    pub(super) fn new(
        structure_config: Option<&'a StructureScanConfig>,
        project_paths: ProjectPaths,
        scanner_project_paths: ProjectPaths,
        match_identity_path: bool,
    ) -> Self {
        Self {
            result: ScanResult::default(),
            dir_entries: HashMap::new(),
            structure_config,
            project_paths,
            scanner_project_paths,
            match_identity_path,
        }
    }

    pub(super) fn process_file(
        &mut self,
        path: &Path,
        depth: usize,
        filter: &impl FileFilter,
        abs_path: &Path,
    ) {
        // Check scanner_exclude - skip entry entirely.
        if filter.is_scanner_excluded(path)
            || self.structure_config.is_some_and(|cfg| {
                cfg.is_scanner_excluded_with_namespaces(
                    path,
                    false,
                    &self.scanner_project_paths,
                    self.match_identity_path,
                )
            })
        {
            return;
        }

        // Add to files list if filter allows
        if filter.should_include(path) {
            self.result.files.push(path.to_path_buf());
        }

        // Record in the parent's raw child inventory; count_exclude is applied
        // by the structure checker at check time. Allowlist/naming checks run
        // for every recorded file: count-excluded entries are exempt from
        // quotas, not from policy.
        if let Some(parent) = path.parent() {
            let parent_stats = self
                .dir_entries
                .entry(parent.to_path_buf())
                .or_insert_with(|| DirStats {
                    depth: if depth > 0 { depth - 1 } else { 0 },
                    ..Default::default()
                });
            if let Some(name) = path.file_name() {
                parent_stats.files.push(name.to_os_string());
            }

            self.check_allowlist_violations(path, parent, abs_path);
        }
    }

    fn check_allowlist_violations(&mut self, path: &Path, parent: &Path, abs_path: &Path) {
        let Some(cfg) = self.structure_config else {
            return;
        };
        let logical_file = self.project_paths.logical(abs_path);
        let logical_parent = self.project_paths.logical(parent);

        // Find matching per-rule first (needed for override checks)
        let matching_rule = cfg.find_matching_allowlist_rule_logical(&logical_parent);

        // 1. Check global level patterns
        if cfg.has_global_file_allowlist() {
            // Allow mode: file must match global allowlist
            if !cfg.file_matches_global_allow(&logical_file) {
                self.result
                    .allowlist_violations
                    .push(StructureViolation::disallowed_file(
                        path.to_path_buf(),
                        "global".to_string(),
                    ));
                return;
            }
        } else {
            // Deny mode: check global deny patterns
            // But first check if a per-rule allow would override global deny
            let overridden_by_rule = matching_rule
                .is_some_and(|rule| rule.has_allowlist() && rule.file_matches(&logical_file));

            if !overridden_by_rule
                && let Some(matched) = cfg.file_matches_global_deny(&logical_file)
            {
                self.result
                    .allowlist_violations
                    .push(StructureViolation::denied_file(
                        path.to_path_buf(),
                        "global".to_string(),
                        matched,
                    ));
                return; // Denied files don't need further checks
            }
        }

        // 2. Check per-rule patterns
        let Some(rule) = matching_rule else {
            return;
        };

        // Check per-rule deny patterns first (they take precedence over per-rule allow)
        if let Some(matched) = rule.file_matches_deny(&logical_file) {
            self.result
                .allowlist_violations
                .push(StructureViolation::denied_file(
                    path.to_path_buf(),
                    rule.scope.clone(),
                    matched,
                ));
            return; // Denied files don't need further checks
        }

        // Then check if rule is in allow mode
        if rule.has_allowlist() {
            // Allow mode: file must match allowlist
            if !rule.file_matches(&logical_file) {
                self.result
                    .allowlist_violations
                    .push(StructureViolation::disallowed_file(
                        path.to_path_buf(),
                        rule.scope.clone(),
                    ));
                return; // Disallowed files don't need further checks
            }
        }

        // Check naming convention (only for allowed files)
        if !rule.filename_matches_naming_pattern(abs_path)
            && let Some(ref pattern_str) = rule.naming_pattern_str
        {
            self.result
                .allowlist_violations
                .push(StructureViolation::naming_convention(
                    path.to_path_buf(),
                    rule.scope.clone(),
                    pattern_str.clone(),
                ));
        }
    }

    pub(super) fn process_directory(&mut self, path: &Path, depth: usize) {
        // Directory allow/deny policies apply to every reached directory (even when
        // empty), whereas empty-directory pruning applies only to directory limits
        // (max_dirs / max_depth) during finalize().
        self.check_directory_allowlist_violations(path);

        // Initialize this directory's stats
        self.dir_entries
            .entry(path.to_path_buf())
            .or_insert_with(|| DirStats {
                depth,
                ..Default::default()
            });

        // Record in the parent's raw child inventory (if not root)
        if depth > 0
            && let Some(parent) = path.parent()
            && let Some(name) = path.file_name()
        {
            let parent_stats = self
                .dir_entries
                .entry(parent.to_path_buf())
                .or_insert_with(|| DirStats {
                    depth: depth - 1,
                    ..Default::default()
                });
            parent_stats.dirs.push(name.to_os_string());
        }
    }

    fn check_directory_allowlist_violations(&mut self, path: &Path) {
        // Rule scopes and directory allow/deny patterns are configuration-root-relative.
        // Derive the parent after rebasing so a scan rooted at `.` from a nested cwd does not
        // accidentally treat the scan root as its own child.
        let logical_path = self.project_paths.logical(path);
        let is_configuration_root =
            normalize_for_matching(&self.scanner_project_paths.logical(path))
                .as_os_str()
                .is_empty();
        let matching_rule = if is_configuration_root {
            None
        } else {
            self.structure_config.and_then(|cfg| {
                logical_path
                    .parent()
                    .and_then(|parent| cfg.find_matching_allowlist_rule_logical(parent))
            })
        };

        // Check global level directory patterns
        if !is_configuration_root && let Some(cfg) = self.structure_config {
            if cfg.has_global_dir_allowlist() {
                if !cfg.dir_matches_global_allow(&logical_path) {
                    self.result.allowlist_violations.push(
                        StructureViolation::disallowed_directory(
                            path.to_path_buf(),
                            "global".to_string(),
                        ),
                    );
                }
            } else {
                // Check if a per-rule allow would override global deny
                let overridden_by_rule = matching_rule.is_some_and(|rule| {
                    rule.has_dir_allowlist() && rule.dir_matches(&logical_path)
                });

                if !overridden_by_rule {
                    // Deny mode: check directory-only deny patterns (patterns ending with `/`)
                    if let Some(pattern) = cfg.dir_matches_global_deny(&logical_path) {
                        self.result.allowlist_violations.push(
                            StructureViolation::denied_directory(
                                path.to_path_buf(),
                                "global".to_string(),
                                pattern,
                            ),
                        );
                    }

                    // Check deny_dirs (basename-only matching from structure.deny_dirs)
                    if let Some(pattern) = cfg.dir_matches_global_deny_basename(&logical_path) {
                        self.result.allowlist_violations.push(
                            StructureViolation::denied_directory(
                                path.to_path_buf(),
                                "global".to_string(),
                                pattern,
                            ),
                        );
                    }
                }
            }
        }

        // Check per-rule directory patterns
        if let Some(rule) = matching_rule {
            if rule.has_dir_allowlist() {
                if !rule.dir_matches(&logical_path) {
                    self.result.allowlist_violations.push(
                        StructureViolation::disallowed_directory(
                            path.to_path_buf(),
                            rule.scope.clone(),
                        ),
                    );
                }
            } else if let Some(pattern) = rule.dir_matches_deny(&logical_path) {
                self.result
                    .allowlist_violations
                    .push(StructureViolation::denied_directory(
                        path.to_path_buf(),
                        rule.scope.clone(),
                        pattern,
                    ));
            }
        }
    }

    /// Walk upward from each populated directory to mark all ancestors inside
    /// `dir_entries`. Each directory is visited at most once: O(D).
    fn collect_file_populated_dirs(&self) -> HashSet<PathBuf> {
        let mut populated = HashSet::new();
        for (path, stats) in &self.dir_entries {
            if stats.files.is_empty() {
                continue;
            }
            let mut current = Some(path.as_path());
            while let Some(dir) = current {
                if !self.dir_entries.contains_key(dir) || !populated.insert(dir.to_path_buf()) {
                    break;
                }
                current = dir.parent();
            }
        }
        populated
    }

    pub(super) fn finalize(mut self) -> ScanResult {
        let active = self.collect_file_populated_dirs();
        let mut directories = HashMap::with_capacity(self.dir_entries.len());

        for (dir_path, mut stats) in std::mem::take(&mut self.dir_entries) {
            if active.contains(&dir_path) {
                let before = stats.dirs.len();
                stats
                    .dirs
                    .retain(|name| active.contains(&dir_path.join(name)));
                stats.ignored_empty_dirs = before - stats.dirs.len();
                directories.insert(dir_path, ScannedDir::Active(stats));
            } else {
                directories.insert(dir_path, ScannedDir::NoVisibleFiles);
            }
        }

        self.result.directories = directories;
        self.result
    }
}
