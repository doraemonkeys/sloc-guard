//! Structure checker for directory file/subdir/depth limits.
//!
//! This module provides [`StructureChecker`] which enforces directory structure
//! constraints including:
//! - Maximum files per directory
//! - Maximum subdirectories per directory
//! - Maximum directory depth
//! - File co-location (sibling) requirements

mod builder;
mod compiled_rules;
mod tree;
mod validation;
pub mod violation;

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::config::{StructureConfig, UNLIMITED};
use crate::error::Result;
use crate::project::normalize_for_matching;

use super::explain::{
    CountExcludeHits, CountExcludePattern, CountExcludeSource, DirInventory, DirInventorySource,
    MatchStatus, StructureCounts, StructureExplanation, StructureRuleCandidate, StructureRuleMatch,
};
pub use tree::{InvalidDirTreeError, ScannedDirTree};
pub use violation::{StructureViolation, ViolationType};

use builder::{build_rules, build_sibling_rules};
use compiled_rules::{
    CompiledCountExclude, CompiledSiblingRule, CompiledStructureRule, StructureLimits,
};
use tree::ScannedDirEntry;
use validation::{validate_allow_deny_mutual_exclusion, validate_limits, validate_sibling_rules};

/// Result of evaluating directory structure limits against a raw scanned tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StructureCheckReport {
    /// Structure limit violations (`FileCount`, `DirCount`, `MaxDepth`).
    pub violations: Vec<StructureViolation>,
    /// Number of directories whose subtrees contain at least one visible regular file.
    pub active_dir_count: usize,
    /// Number of scanned directory paths with no visible files omitted from
    /// applicable finite `max_dirs` or `max_depth` limits.
    pub omitted_no_file_dir_count: usize,
}

/// Checker for directory structure limits.
pub struct StructureChecker {
    max_files: Option<i64>,
    max_dirs: Option<i64>,
    max_depth: Option<i64>,
    warn_threshold: Option<f64>,
    warn_files_at: Option<i64>,
    warn_dirs_at: Option<i64>,
    warn_files_threshold: Option<f64>,
    warn_dirs_threshold: Option<f64>,
    rules: Vec<CompiledStructureRule>,
    sibling_rules: Vec<CompiledSiblingRule>,
    /// Global `structure.count_exclude` patterns, applied when deriving
    /// effective counts from the raw child inventory at check time.
    count_exclude: CompiledCountExclude,
}

/// Default warn threshold when none specified.
const DEFAULT_WARN_THRESHOLD: f64 = 0.8;

impl StructureChecker {
    /// Create a new structure checker from config.
    ///
    /// # Errors
    /// Returns an error if any rule pattern is invalid,
    /// or if any limit value is less than -1.
    pub fn new(config: &StructureConfig) -> Result<Self> {
        validate_limits(config)?;
        validate_sibling_rules(&config.rules)?;
        validate_allow_deny_mutual_exclusion(config)?;
        let rules = build_rules(&config.rules)?;
        let sibling_rules = build_sibling_rules(&config.rules)?;
        let count_exclude = CompiledCountExclude::new(&config.count_exclude)?;

        Ok(Self {
            max_files: config.max_files,
            max_dirs: config.max_dirs,
            max_depth: config.max_depth,
            warn_threshold: config.warn_threshold,
            warn_files_at: config.warn_files_at,
            warn_dirs_at: config.warn_dirs_at,
            warn_files_threshold: config.warn_files_threshold,
            warn_dirs_threshold: config.warn_dirs_threshold,
            rules,
            sibling_rules,
            count_exclude,
        })
    }

    /// Returns true if structure checking is enabled (any limit is set).
    #[must_use]
    #[allow(clippy::missing_const_for_fn)] // Vec::is_empty() is not const
    pub fn is_enabled(&self) -> bool {
        self.max_files.is_some()
            || self.max_dirs.is_some()
            || self.max_depth.is_some()
            || !self.rules.is_empty()
    }

    const fn has_finite_limit(limit: Option<i64>) -> bool {
        matches!(limit, Some(v) if v != UNLIMITED)
    }

    /// Whether a child directory is excluded under the union of global and
    /// winning-rule `count_exclude` patterns.
    fn is_count_excluded(
        &self,
        child_path: &Path,
        child_name: &OsStr,
        rule_exclude: Option<&CompiledCountExclude>,
    ) -> bool {
        self.count_exclude
            .matches_with_basename(child_path, child_name)
            || rule_exclude
                .is_some_and(|exclude| exclude.matches_with_basename(child_path, child_name))
    }

    fn is_omitted_dir_affected_by_limits(
        &self,
        tree: &ScannedDirTree,
        entry: ScannedDirEntry<'_>,
    ) -> bool {
        let self_limits = self.resolve_limits(entry.norm_path);
        // A zero metric (effective depth 0 or 0 countable subdirs) can never exceed
        // any valid non-negative limit, so only non-zero suppressed metrics count as affected.
        if self_limits.effective_depth(entry.stats.depth) > 0
            && Self::has_finite_limit(self_limits.max_depth)
        {
            return true;
        }
        if Self::has_finite_limit(self_limits.max_dirs)
            && tree.child_dirs(entry.id).any(|(name, child_path)| {
                !self.is_count_excluded(child_path, name, self_limits.count_exclude)
            })
        {
            return true;
        }
        tree.parent_norm_path_and_name(entry.id)
            .is_some_and(|(parent_norm, child_name)| {
                let parent_limits = self.resolve_limits(parent_norm);
                Self::has_finite_limit(parent_limits.max_dirs)
                    && !self.is_count_excluded(
                        entry.norm_path,
                        child_name,
                        parent_limits.count_exclude,
                    )
            })
    }

    /// Get limits for an already-normalized directory path key.
    /// Returns a `StructureLimits` struct with all applicable limits.
    /// A limit of `-1` (UNLIMITED) means no check should be performed.
    ///
    /// # Priority Chain (high → low)
    ///
    /// 1. `[[structure.rules]]` - glob pattern, last match wins
    /// 2. `[structure]` defaults (lowest)
    ///
    /// # Glob Semantics (structure rules only match directories)
    ///
    /// - `src/components/*`  — matches DIRECT children only (e.g., `Button/`, `Icon/`)
    /// - `src/components/**` — matches ALL descendants recursively (NOT the directory itself)
    /// - `src/components/`   — subtree: the directory itself plus all descendants
    /// - `src/features`      — exact directory match only
    fn resolve_limits(&self, norm_path: &Path) -> StructureLimits<'_> {
        // Check rules (glob patterns) - last match wins
        // Iterate in reverse to find the last matching rule
        for rule in self.rules.iter().rev() {
            if rule.matcher.is_match(norm_path) {
                return StructureLimits {
                    max_files: rule.max_files.or(self.max_files),
                    max_dirs: rule.max_dirs.or(self.max_dirs),
                    max_depth: rule.max_depth.or(self.max_depth),
                    relative_depth: rule.relative_depth,
                    base_depth: rule.base_depth,
                    warn_threshold: rule.warn_threshold.or(self.warn_threshold),
                    warn_files_at: rule.warn_files_at.or(self.warn_files_at),
                    warn_dirs_at: rule.warn_dirs_at.or(self.warn_dirs_at),
                    warn_files_threshold: rule.warn_files_threshold.or(self.warn_files_threshold),
                    warn_dirs_threshold: rule.warn_dirs_threshold.or(self.warn_dirs_threshold),
                    count_exclude: Some(&rule.count_exclude),
                    override_reason: rule.reason.clone(),
                };
            }
        }

        // Fall back to global defaults
        StructureLimits {
            max_files: self.max_files,
            max_dirs: self.max_dirs,
            max_depth: self.max_depth,
            relative_depth: false,
            base_depth: 0,
            warn_threshold: self.warn_threshold,
            warn_files_at: self.warn_files_at,
            warn_dirs_at: self.warn_dirs_at,
            warn_files_threshold: self.warn_files_threshold,
            warn_dirs_threshold: self.warn_dirs_threshold,
            count_exclude: None,
            override_reason: None,
        }
    }

    /// Check directory tree against limits and return violations.
    ///
    /// Subtrees containing no visible regular files are omitted from directory
    /// and depth limits (`max_dirs`, `max_depth`). Effective file/dir counts for
    /// active directories are derived from each directory's raw child inventory
    /// by omitting no-visible-file subdirectories and applying the union of
    /// global and winning-rule `count_exclude` patterns. Limits of `-1`
    /// (UNLIMITED) are skipped.
    #[must_use]
    pub fn check(&self, tree: &ScannedDirTree) -> Vec<StructureViolation> {
        self.check_with_report(tree).violations
    }

    /// Check directory tree against limits and return violations together with
    /// active/omitted directory summary counts.
    #[must_use]
    pub fn check_with_report(&self, tree: &ScannedDirTree) -> StructureCheckReport {
        let mut violations = Vec::new();

        for entry in tree.populated_entries() {
            let limits = self.resolve_limits(entry.norm_path);
            let (file_count, dir_count) = self.effective_counts_for(
                entry.norm_path,
                &entry.stats.files,
                tree.populated_child_dirs(entry.id),
                limits.count_exclude,
            );
            Self::check_directory_limits(
                entry.path,
                file_count,
                dir_count,
                entry.stats.depth,
                limits,
                &mut violations,
            );
        }

        let omitted_no_file_dir_count = tree
            .unpopulated_entries()
            .filter(|&entry| self.is_omitted_dir_affected_by_limits(tree, entry))
            .count();

        // Sort by path for consistent output
        violations.sort_by(|a, b| a.path.cmp(&b.path));
        StructureCheckReport {
            violations,
            active_dir_count: tree.active_dir_count(),
            omitted_no_file_dir_count,
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )] // Limits are validated to be non-negative (if not UNLIMITED), so casting is safe.
    fn check_directory_limits(
        path: &Path,
        file_count: usize,
        dir_count: usize,
        depth: usize,
        limits: StructureLimits<'_>,
        violations: &mut Vec<StructureViolation>,
    ) {
        // Check file count (skip if unlimited)
        if let Some(limit) = limits.max_files
            && limit != UNLIMITED
        {
            let limit_usize = limit as usize;
            // Warn threshold fallback: absolute → percentage → global → default 0.8
            let warn_limit = Self::calculate_warn_limit(
                limit,
                limits.warn_files_at,
                limits.warn_files_threshold,
                limits.warn_threshold,
                DEFAULT_WARN_THRESHOLD,
            );

            if file_count > limit_usize {
                violations.push(StructureViolation::new(
                    path.to_path_buf(),
                    ViolationType::FileCount,
                    file_count,
                    limit_usize,
                    limits.override_reason.clone(),
                ));
            } else if file_count > warn_limit {
                violations.push(StructureViolation::warning(
                    path.to_path_buf(),
                    ViolationType::FileCount,
                    file_count,
                    limit_usize,
                    limits.override_reason.clone(),
                ));
            }
        }

        // Check directory count (skip if unlimited)
        if let Some(limit) = limits.max_dirs
            && limit != UNLIMITED
        {
            let limit_usize = limit as usize;
            // Warn threshold fallback: absolute → percentage → global → default 0.8
            let warn_limit = Self::calculate_warn_limit(
                limit,
                limits.warn_dirs_at,
                limits.warn_dirs_threshold,
                limits.warn_threshold,
                DEFAULT_WARN_THRESHOLD,
            );

            if dir_count > limit_usize {
                violations.push(StructureViolation::new(
                    path.to_path_buf(),
                    ViolationType::DirCount,
                    dir_count,
                    limit_usize,
                    limits.override_reason.clone(),
                ));
            } else if dir_count > warn_limit {
                violations.push(StructureViolation::warning(
                    path.to_path_buf(),
                    ViolationType::DirCount,
                    dir_count,
                    limit_usize,
                    limits.override_reason.clone(),
                ));
            }
        }

        // Check depth (skip if unlimited)
        // Note: depth uses global warn_threshold only (no granular threshold)
        if let Some(limit) = limits.max_depth
            && limit != UNLIMITED
        {
            let limit_usize = limit as usize;
            let warn_limit = limits.warn_threshold.unwrap_or(DEFAULT_WARN_THRESHOLD);
            let warn_limit = ((limit as f64) * warn_limit).ceil() as usize;

            let effective_depth = limits.effective_depth(depth);

            if effective_depth > limit_usize {
                violations.push(StructureViolation::new(
                    path.to_path_buf(),
                    ViolationType::MaxDepth,
                    effective_depth,
                    limit_usize,
                    limits.override_reason,
                ));
            } else if effective_depth > warn_limit {
                violations.push(StructureViolation::warning(
                    path.to_path_buf(),
                    ViolationType::MaxDepth,
                    effective_depth,
                    limit_usize,
                    limits.override_reason,
                ));
            }
        }
    }

    /// Derive effective counts under the union of the global and (when a rule
    /// won limit resolution) the rule's count-exclusions. The rule's set
    /// extends — never replaces — the global set, so housekeeping excludes
    /// stay active under any rule.
    fn effective_counts_for<'a>(
        &self,
        norm_dir_path: &Path,
        files: &[OsString],
        populated_dirs: impl Iterator<Item = (&'a OsStr, &'a Path)>,
        rule_exclude: Option<&CompiledCountExclude>,
    ) -> (usize, usize) {
        if let Some(rule_exclude) = rule_exclude {
            effective_counts(
                norm_dir_path,
                files,
                populated_dirs,
                &[&self.count_exclude, rule_exclude],
            )
        } else {
            effective_counts(norm_dir_path, files, populated_dirs, &[&self.count_exclude])
        }
    }

    /// Calculate the warn limit using the fallback chain:
    /// absolute → percentage → global → default
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn calculate_warn_limit(
        limit: i64,
        absolute: Option<i64>,
        percentage: Option<f64>,
        global_threshold: Option<f64>,
        default_threshold: f64,
    ) -> usize {
        // 1. Absolute threshold takes highest precedence
        if let Some(abs) = absolute {
            return abs as usize;
        }

        // 2. Per-metric percentage threshold
        if let Some(pct) = percentage {
            return ((limit as f64) * pct).ceil() as usize;
        }

        // 3. Global warn_threshold
        if let Some(global) = global_threshold {
            return ((limit as f64) * global).ceil() as usize;
        }

        // 4. Default threshold (0.8)
        ((limit as f64) * default_threshold).ceil() as usize
    }

    /// Check files for missing siblings.
    ///
    /// Supports two rule types:
    /// - **Directed**: If a file matches the pattern, require specific sibling(s).
    /// - **Group**: If ANY file in the group exists, ALL must exist.
    ///
    /// # Returns
    /// A vector of sibling violations (`MissingSibling` or `GroupIncomplete`).
    #[must_use]
    pub fn check_siblings(&self, files: &[PathBuf]) -> Vec<StructureViolation> {
        if self.sibling_rules.is_empty() {
            return Vec::new();
        }

        // Build a HashSet of all file paths for O(1) sibling lookup
        let file_set: HashSet<&PathBuf> = files.iter().collect();

        // Group files by parent directory to optimize rule matching
        // This reduces directory pattern matching from O(Files * Rules) to O(Dirs * Rules)
        let mut files_by_parent: HashMap<&Path, Vec<&PathBuf>> = HashMap::new();
        for file in files {
            if let Some(parent) = file.parent() {
                files_by_parent.entry(parent).or_default().push(file);
            }
        }

        let mut violations = Vec::new();

        for (parent, dir_files) in files_by_parent {
            let normalized_parent = normalize_for_matching(parent);
            // Find rules that apply to this directory
            let applicable_rules: Vec<_> = self
                .sibling_rules
                .iter()
                .filter(|rule| match rule {
                    CompiledSiblingRule::Directed { dir_matcher, .. }
                    | CompiledSiblingRule::Group { dir_matcher, .. } => {
                        dir_matcher.is_match(&normalized_parent)
                    }
                })
                .collect();

            if applicable_rules.is_empty() {
                continue;
            }

            for file_path in dir_files {
                let Some(file_name) = file_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };

                for rule in &applicable_rules {
                    match rule {
                        CompiledSiblingRule::Directed {
                            dir_scope,
                            file_matcher,
                            sibling_templates,
                            is_warning,
                            ..
                        } => {
                            // Check if filename matches the rule's file pattern
                            if !file_matcher.is_match(file_name) {
                                continue;
                            }

                            // Check each required sibling
                            for template in sibling_templates {
                                if let Some(expected_sibling) =
                                    Self::derive_sibling_path(file_path, template)
                                    && !file_set.contains(&expected_sibling)
                                {
                                    let violation = if *is_warning {
                                        StructureViolation::missing_sibling_warning(
                                            file_path.clone(),
                                            dir_scope.clone(),
                                            template.clone(),
                                        )
                                    } else {
                                        StructureViolation::missing_sibling(
                                            file_path.clone(),
                                            dir_scope.clone(),
                                            template.clone(),
                                        )
                                    };
                                    violations.push(violation);
                                }
                            }
                        }
                        #[allow(clippy::literal_string_with_formatting_args)]
                        // {stem} is template syntax, not a format arg
                        CompiledSiblingRule::Group {
                            dir_scope,
                            group_patterns,
                            is_warning,
                            ..
                        } => {
                            // Try ALL patterns to extract possible stems, then find the best one
                            // (the one that results in the most complete group)
                            let stems: Vec<String> = group_patterns
                                .iter()
                                .filter_map(|pattern| {
                                    Self::extract_stem_from_pattern(file_name, pattern)
                                })
                                .collect();

                            if stems.is_empty() {
                                // File doesn't match any pattern in the group
                                continue;
                            }

                            // Find the stem that results in the most complete group
                            // (fewest missing files, prefer complete groups)
                            let best_stem = stems.iter().min_by_key(|stem| {
                                group_patterns
                                    .iter()
                                    .filter(|pattern| {
                                        let expected_name = pattern.replace("{stem}", stem);
                                        let expected_path = parent.join(&expected_name);
                                        !file_set.contains(&expected_path)
                                    })
                                    .count()
                            });

                            let Some(stem) = best_stem else {
                                continue;
                            };

                            // This file triggers the group check - find missing members using the best stem
                            let missing: Vec<String> = group_patterns
                                .iter()
                                .filter(|pattern| {
                                    let expected_name = pattern.replace("{stem}", stem);
                                    let expected_path = parent.join(&expected_name);
                                    !file_set.contains(&expected_path)
                                })
                                .cloned()
                                .collect();

                            if !missing.is_empty() {
                                let violation = if *is_warning {
                                    StructureViolation::group_incomplete_warning(
                                        file_path.clone(),
                                        dir_scope.clone(),
                                        group_patterns.clone(),
                                        missing,
                                    )
                                } else {
                                    StructureViolation::group_incomplete(
                                        file_path.clone(),
                                        dir_scope.clone(),
                                        group_patterns.clone(),
                                        missing,
                                    )
                                };
                                violations.push(violation);
                            }
                        }
                    }
                }
            }
        }

        // Sort by path for consistent output
        violations.sort_by(|a, b| a.path.cmp(&b.path));
        violations
    }

    /// Derive sibling path from source file and template.
    ///
    /// Template syntax: `{stem}` is replaced with the source file's stem.
    #[allow(clippy::literal_string_with_formatting_args)] // {stem} is template syntax, not a format arg
    fn derive_sibling_path(source: &Path, template: &str) -> Option<PathBuf> {
        let parent = source.parent()?;
        let stem = source.file_stem()?.to_str()?;

        let sibling_name = template.replace("{stem}", stem);
        Some(parent.join(sibling_name))
    }

    /// Extract the stem value from a file name matching a pattern.
    ///
    /// Template syntax: `{stem}` is a placeholder. The function checks if the file name
    /// matches the pattern and extracts what `{stem}` represents.
    ///
    /// Examples:
    /// - `Button.tsx` matching `{stem}.tsx` → `Some("Button")`
    /// - `Button.test.tsx` matching `{stem}.test.tsx` → `Some("Button")`
    /// - `Button.tsx` matching `{stem}.test.tsx` → `None` (no match)
    #[allow(clippy::literal_string_with_formatting_args)] // {stem} is template syntax, not a format arg
    fn extract_stem_from_pattern(file_name: &str, pattern: &str) -> Option<String> {
        // Split the pattern by {stem} to get prefix and suffix
        let parts: Vec<&str> = pattern.split("{stem}").collect();
        if parts.len() != 2 {
            // Pattern must contain exactly one {stem}
            return None;
        }
        let (prefix, suffix) = (parts[0], parts[1]);

        // Check if file_name starts with prefix and ends with suffix
        if !file_name.starts_with(prefix) {
            return None;
        }
        if !file_name.ends_with(suffix) {
            return None;
        }

        // Extract the stem (the part between prefix and suffix)
        let stem_start = prefix.len();
        let stem_end = file_name.len() - suffix.len();

        // Reject both overlapping ranges AND empty stems (when stem_start == stem_end)
        if stem_start >= stem_end {
            return None;
        }

        Some(file_name[stem_start..stem_end].to_string())
    }

    /// Explain which rule matches a given directory path.
    ///
    /// Returns a detailed breakdown of all evaluated rules and which one won,
    /// plus the active count-exclusion patterns with their provenance. When a
    /// scanned child inventory is supplied, the explanation also reports raw
    /// vs effective counts and the concrete children each pattern excludes;
    /// the other [`DirInventorySource`] variants surface honestly in the
    /// output instead of pretending counts exist.
    #[must_use]
    pub fn explain(&self, path: &Path, inventory: DirInventorySource<'_>) -> StructureExplanation {
        let normalized = normalize_for_matching(path);
        let mut rule_chain = Vec::new();
        let mut matched_rule = StructureRuleMatch::Default;
        let mut found_match = false;
        let mut override_reason = None;

        // Check rules (last match wins for consistency with content rules)
        // First find the index of the last matching rule
        let last_matching_rule_idx = self
            .rules
            .iter()
            .enumerate()
            .rev()
            .find(|(_, rule)| rule.matcher.is_match(&normalized))
            .map(|(i, _)| i);

        // Then iterate forward to build rule chain with correct statuses
        for (i, rule) in self.rules.iter().enumerate() {
            let matches = rule.matcher.is_match(&normalized);
            let is_last_match = last_matching_rule_idx == Some(i);
            let status = if is_last_match && !found_match {
                found_match = true;
                override_reason.clone_from(&rule.reason);
                matched_rule = StructureRuleMatch::Rule {
                    index: i,
                    pattern: rule.scope.clone(),
                    reason: rule.reason.clone(),
                };
                MatchStatus::Matched
            } else if matches {
                MatchStatus::Superseded
            } else {
                MatchStatus::NoMatch
            };

            rule_chain.push(StructureRuleCandidate {
                source: format!("structure.rules[{i}]"),
                pattern: Some(rule.scope.clone()),
                max_files: rule.max_files,
                max_dirs: rule.max_dirs,
                max_depth: rule.max_depth,
                status,
            });
        }

        // Add default
        rule_chain.push(StructureRuleCandidate {
            source: "structure (default)".to_string(),
            pattern: None,
            max_files: self.max_files,
            max_dirs: self.max_dirs,
            max_depth: self.max_depth,
            status: if found_match {
                MatchStatus::Superseded
            } else {
                MatchStatus::Matched
            },
        });

        // Get effective limits using the same logic as resolve_limits
        let limits = self.resolve_limits(&normalized);

        let mut count_exclude = self.build_count_exclude_entries(last_matching_rule_idx);
        let inventory = match inventory {
            DirInventorySource::ConfiguredScan(tree) => {
                if let Some(entry) = tree.lookup_normalized(&normalized) {
                    let omitted_no_file_dirs = tree.omitted_child_dir_names(entry.id);
                    if entry.populated {
                        Self::record_count_exclude_hits(
                            entry.norm_path,
                            &entry.stats.files,
                            tree.populated_child_dirs(entry.id),
                            &self.count_exclude,
                            limits.count_exclude,
                            &mut count_exclude,
                        );
                        let (effective_file_count, effective_dir_count) = self
                            .effective_counts_for(
                                entry.norm_path,
                                &entry.stats.files,
                                tree.populated_child_dirs(entry.id),
                                limits.count_exclude,
                            );
                        DirInventory::ConfiguredScan {
                            counts: StructureCounts {
                                raw_file_count: entry.stats.files.len(),
                                raw_dir_count: entry.stats.dirs.len(),
                                effective_file_count,
                                effective_dir_count,
                            },
                            omitted_no_file_dirs,
                        }
                    } else {
                        let omitted_from_dir_limits =
                            self.is_omitted_dir_affected_by_limits(tree, entry);
                        DirInventory::NoVisibleFiles {
                            counts: StructureCounts {
                                raw_file_count: 0,
                                raw_dir_count: entry.stats.dirs.len(),
                                effective_file_count: 0,
                                effective_dir_count: 0,
                            },
                            omitted_no_file_dirs,
                            omitted_from_dir_limits,
                        }
                    }
                } else {
                    DirInventory::ExcludedFromScan
                }
            }
            DirInventorySource::NotScanned => DirInventory::NotScanned,
        };

        StructureExplanation {
            path: path.to_path_buf(),
            matched_rule,
            effective_max_files: limits.max_files,
            effective_max_dirs: limits.max_dirs,
            effective_max_depth: limits.max_depth,
            warn_threshold: limits.warn_threshold.unwrap_or(DEFAULT_WARN_THRESHOLD),
            override_reason,
            count_exclude,
            inventory,
            rule_chain,
        }
    }

    /// Active count-exclusion patterns for a directory: the global set plus
    /// the winning rule's, mirroring the union `check` applies. Hits start
    /// absent; `record_count_exclude_hits` fills them from an inventory.
    fn build_count_exclude_entries(
        &self,
        winning_rule_idx: Option<usize>,
    ) -> Vec<CountExcludePattern> {
        let entry = |pattern: &String, source: CountExcludeSource| CountExcludePattern {
            pattern: pattern.clone(),
            source,
            hits: None,
        };

        let mut entries: Vec<CountExcludePattern> = self
            .count_exclude
            .patterns()
            .iter()
            .map(|pattern| entry(pattern, CountExcludeSource::Global))
            .collect();

        if let Some(index) = winning_rule_idx {
            let rule = &self.rules[index];
            entries.extend(rule.count_exclude.patterns().iter().map(|pattern| {
                entry(
                    pattern,
                    CountExcludeSource::Rule {
                        index,
                        scope: rule.scope.clone(),
                    },
                )
            }));
        }

        entries
    }

    /// Attribute each excluded child to every pattern that matches it.
    ///
    /// `entries` is laid out global-first (see `build_count_exclude_entries`),
    /// so rule-pattern indices are offset by the global pattern count.
    /// Directory hits are evaluated on populated child directories only
    /// (children already omitted for having no visible files are reported
    /// separately so counts never double-subtract).
    fn record_count_exclude_hits<'a>(
        dir_path: &Path,
        files: &[OsString],
        populated_dirs: impl Iterator<Item = (&'a OsStr, &'a Path)>,
        global: &CompiledCountExclude,
        rule: Option<&CompiledCountExclude>,
        entries: &mut [CountExcludePattern],
    ) {
        // An inventory exists, so every pattern gets concrete (possibly empty)
        // hits — distinguishing "no hits" from "no inventory" in the output.
        for entry in entries.iter_mut() {
            entry.hits = Some(CountExcludeHits::default());
        }
        let global_len = global.patterns().len();
        let mut record_one = |name: &OsStr, child_path: &Path, is_dir: bool| {
            let display = name.to_string_lossy().into_owned();
            let global_hits = global
                .matching_pattern_indices_with_basename(child_path, name)
                .into_iter();
            let rule_hits = rule
                .map_or_default(|rule| {
                    rule.matching_pattern_indices_with_basename(child_path, name)
                })
                .into_iter()
                .map(|index| global_len + index);
            for index in global_hits.chain(rule_hits) {
                let Some(hits) = entries[index].hits.as_mut() else {
                    continue;
                };
                if is_dir {
                    hits.dirs.push(display.clone());
                } else {
                    hits.files.push(display.clone());
                }
            }
        };
        for name in files {
            let child = dir_path.join(name);
            record_one(name.as_os_str(), &child, false);
        }
        for (name, child_path) in populated_dirs {
            record_one(name, child_path, true);
        }

        // Inventory order is not guaranteed; sort for deterministic output.
        for entry in entries {
            if let Some(hits) = entry.hits.as_mut() {
                hits.files.sort_unstable();
                hits.dirs.sort_unstable();
            }
        }
    }
}

/// Derive effective child counts from visible files and populated child
/// directories by dropping entries matched by any of the count-exclusion
/// matchers (their union).
///
/// Files are matched as `dir_path/name`; child directories use their already
/// resolved logical paths (with explicit basenames) so folded paths across the
/// configuration root (e.g. `..` → `.`) match both path-qualified and basename
/// patterns accurately.
fn effective_counts<'a>(
    dir_path: &Path,
    files: &[OsString],
    populated_dirs: impl Iterator<Item = (&'a OsStr, &'a Path)>,
    excludes: &[&CompiledCountExclude],
) -> (usize, usize) {
    if excludes.iter().all(|exclude| exclude.is_empty()) {
        return (files.len(), populated_dirs.count());
    }

    let is_included = |child_path: &Path, name: &OsStr| {
        !excludes
            .iter()
            .any(|exclude| exclude.matches_with_basename(child_path, name))
    };

    let file_count = files
        .iter()
        .filter(|name| {
            let child = dir_path.join(name);
            is_included(&child, name.as_os_str())
        })
        .count();
    let dir_count = populated_dirs
        .filter(|&(name, child_path)| is_included(child_path, name))
        .count();

    (file_count, dir_count)
}

#[cfg(test)]
mod check_tests;
