use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::{FileFilter, ScanResult, ScannedDir, StructureScanConfig};
use crate::checker::{DirStats, EmptyDirPruning, StructureViolation};
use crate::project::{ProjectPaths, normalize_for_matching};

/// Helper state for structure-aware scanning.
///
/// Shared by both walkdir-based and gitignore-aware directory traversals so
/// directory inventory collection, allow/deny policy checks, and pruning
/// classification behave identically under either walker.
pub(super) struct StructureScanState<'a> {
    result: ScanResult,
    dir_entries: HashMap<PathBuf, DirStats>,
    /// Visited directories in traversal order so deferred directory policy
    /// checks produce violations in deterministic order.
    visited_dirs: Vec<PathBuf>,
    /// Directories where traversal observed at least one direct entry that was
    /// filtered out (`scanner.exclude` file or unfollowed symlink).
    excluded_direct_entry_dirs: HashSet<PathBuf>,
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
            visited_dirs: Vec::new(),
            excluded_direct_entry_dirs: HashSet::new(),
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
        // Check scanner_exclude - skip entry entirely, but record on parent so
        // finalize() distinguishes filter-emptied dirs from physically empty ones.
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
            if let Some(parent) = path.parent() {
                self.excluded_direct_entry_dirs.insert(parent.to_path_buf());
            }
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

    /// Record an unfollowed symlink so its parent is not misclassified as physically empty.
    pub(super) fn process_symlink(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            self.excluded_direct_entry_dirs.insert(parent.to_path_buf());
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
        // Directory allow/deny policy checks are deferred to finalize() so
        // pruned directories (physically empty when ignore_empty_dirs is enabled,
        // or filter-emptied) are excluded consistently across quotas, depth
        // limits, and allow/deny rules.
        self.visited_dirs.push(path.to_path_buf());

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

    /// Walk upward from each seed directory, inserting into `target` until leaving
    /// `dir_entries`, hitting an already-marked ancestor, or reaching `stop_at`.
    /// Each directory is visited at most once across all seeds: O(D).
    fn mark_ancestors<'b>(
        &self,
        seeds: impl IntoIterator<Item = &'b Path>,
        target: &mut HashSet<PathBuf>,
        stop_at: Option<&HashSet<PathBuf>>,
    ) {
        for seed in seeds {
            let mut current = Some(seed);
            while let Some(path) = current {
                if !self.dir_entries.contains_key(path)
                    || stop_at.is_some_and(|boundary| boundary.contains(path))
                    || !target.insert(path.to_path_buf())
                {
                    break;
                }
                current = path.parent();
            }
        }
    }

    /// Collect directories whose subtrees contain at least one visible regular file.
    fn collect_file_populated_dirs(&self) -> HashSet<PathBuf> {
        let mut populated = HashSet::new();
        self.mark_ancestors(
            self.dir_entries
                .iter()
                .filter(|(_, stats)| !stats.files.is_empty())
                .map(|(path, _)| path.as_path()),
            &mut populated,
            None,
        );
        populated
    }

    /// Identify unpopulated directories that physically contain at least one
    /// excluded entry (gitignored file/dir, `scanner.exclude`'d entry, or symlink).
    ///
    /// Populated directories are skipped entirely so normal directories pay
    /// zero extra filesystem calls.
    fn collect_direct_excluded_dirs(&self, file_populated: &HashSet<PathBuf>) -> HashSet<PathBuf> {
        self.dir_entries
            .iter()
            .filter(|(path, _)| !file_populated.contains(*path))
            .filter(|(path, stats)| {
                self.excluded_direct_entry_dirs.contains(*path)
                    || has_unvisited_physical_entry(path, &stats.dirs)
            })
            .map(|(path, _)| path.clone())
            .collect()
    }

    const fn ignore_empty_dirs(&self) -> bool {
        match self.structure_config {
            Some(cfg) => cfg.ignore_empty_dirs,
            None => true,
        }
    }

    pub(super) fn finalize(mut self) -> ScanResult {
        let file_populated = self.collect_file_populated_dirs();
        let direct_excluded = self.collect_direct_excluded_dirs(&file_populated);

        let (active, excluded_subtrees) = if self.ignore_empty_dirs() {
            let mut excluded_subtrees = HashSet::new();
            self.mark_ancestors(
                direct_excluded.iter().map(PathBuf::as_path),
                &mut excluded_subtrees,
                Some(&file_populated),
            );
            (file_populated, excluded_subtrees)
        } else {
            // Retain physically empty leaf directories and all their ancestors;
            // directories whose subtrees contain only excluded entries stay pruned.
            let mut active = file_populated;
            let empty_leaves: Vec<PathBuf> = self
                .dir_entries
                .iter()
                .filter(|(path, stats)| {
                    !active.contains(*path)
                        && stats.dirs.is_empty()
                        && !direct_excluded.contains(*path)
                })
                .map(|(path, _)| path.clone())
                .collect();
            self.mark_ancestors(empty_leaves.iter().map(PathBuf::as_path), &mut active, None);
            (active, HashSet::new())
        };

        let ignore_empty = self.ignore_empty_dirs();
        let mut directories = HashMap::with_capacity(self.dir_entries.len());

        for (dir_path, mut stats) in std::mem::take(&mut self.dir_entries) {
            if active.contains(&dir_path) {
                let mut omitted_empty_children = 0usize;
                stats.dirs.retain(|name| {
                    let child = dir_path.join(name);
                    if active.contains(&child) {
                        true
                    } else {
                        if ignore_empty && !excluded_subtrees.contains(&child) {
                            omitted_empty_children += 1;
                        }
                        false
                    }
                });
                stats.empty_dir_pruning = if ignore_empty {
                    EmptyDirPruning::Enabled {
                        ignored_empty_dirs: omitted_empty_children,
                    }
                } else {
                    EmptyDirPruning::Disabled
                };
                directories.insert(dir_path, ScannedDir::Active(stats));
            } else if !ignore_empty || excluded_subtrees.contains(&dir_path) {
                directories.insert(dir_path, ScannedDir::AllEntriesExcluded);
            } else {
                directories.insert(dir_path, ScannedDir::Empty);
            }
        }

        for dir_path in std::mem::take(&mut self.visited_dirs) {
            if active.contains(&dir_path) {
                self.check_directory_allowlist_violations(&dir_path);
            }
        }

        self.result.directories = directories;
        self.result
    }
}

/// Check whether `dir_path` physically contains any on-disk entry other than the
/// child directories already visited during traversal.
///
/// Any unvisited entry on an unpopulated directory (which has no visible files)
/// must have been filtered out by `.gitignore`, `scanner.exclude`, or symlink
/// handling.
fn has_unvisited_physical_entry(dir_path: &Path, visited_child_dirs: &[OsString]) -> bool {
    let Ok(mut entries) = std::fs::read_dir(dir_path) else {
        // Avoid mislabeling an unreadable directory as physically empty.
        return true;
    };
    if visited_child_dirs.is_empty() {
        return entries.next().is_some();
    }
    let visited: HashSet<&OsStr> = visited_child_dirs.iter().map(OsString::as_os_str).collect();
    for entry in entries {
        let Ok(entry) = entry else {
            return true;
        };
        if !visited.contains(entry.file_name().as_os_str()) {
            return true;
        }
    }
    false
}
