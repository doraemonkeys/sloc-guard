//! Check-time `count_exclude` tests.
//!
//! Effective counts are derived from the raw child inventory at check time.
//! These tests lock parity with the former scan-time counting: path-qualified
//! globs, basename fallback for unqualified patterns, and exclusion of both
//! files and directories.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::checker::CountExcludeSource;

use super::*;

fn stats_with_children(files: &[&str], dirs: &[&str], depth: usize) -> DirStats {
    DirStats {
        files: files.iter().map(OsString::from).collect(),
        dirs: dirs.iter().map(OsString::from).collect(),
        depth,
    }
}

fn tree_with_populated_dir(
    path: &str,
    files: &[&str],
    dirs: &[&str],
    depth: usize,
) -> ScannedDirTree {
    let mut stats = HashMap::new();
    insert_populated_children(&mut stats, path, files, dirs, depth);
    dir_tree(stats)
}

fn scanned_counts(explanation: &StructureExplanation) -> StructureCounts {
    match &explanation.inventory {
        DirInventory::ConfiguredScan { counts, .. } => *counts,
        other => panic!("expected scanned inventory, got {other:?}"),
    }
}

const fn scanned_inventory(dir_tree: &ScannedDirTree) -> DirInventorySource<'_> {
    DirInventorySource::ConfiguredScan(dir_tree)
}

fn hits(explanation: &StructureExplanation, index: usize) -> &CountExcludeHits {
    explanation.count_exclude[index]
        .hits
        .as_ref()
        .expect("inventory was supplied, so hits must be recorded")
}

fn config_with_count_exclude(max_files: i64, count_exclude: &[&str]) -> StructureConfig {
    StructureConfig {
        max_files: Some(max_files),
        count_exclude: count_exclude.iter().map(ToString::to_string).collect(),
        ..Default::default()
    }
}

#[test]
fn basename_pattern_excludes_files_from_effective_count() {
    let checker =
        StructureChecker::new(&config_with_count_exclude(2, &["*.md", ".gitkeep"])).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src"),
        stats_with_children(&["a.rs", "b.rs", "README.md", ".gitkeep"], &[], 1),
    );

    let violations = checker.check(&dir_tree(stats));

    assert!(violations.is_empty());
}

#[test]
fn without_count_exclude_raw_counts_are_used() {
    let checker = StructureChecker::new(&config_with_count_exclude(2, &[])).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src"),
        stats_with_children(&["a.rs", "b.rs", "README.md", ".gitkeep"], &[], 1),
    );

    let violations = checker.check(&dir_tree(stats));

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].violation_type, ViolationType::FileCount);
    assert_eq!(violations[0].actual, 4);
    assert_eq!(violations[0].limit, 2);
}

#[test]
fn path_qualified_pattern_matches_only_its_directory() {
    let checker = StructureChecker::new(&config_with_count_exclude(1, &["src/*.gen"])).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src"),
        stats_with_children(&["main.rs", "a.gen"], &[], 1),
    );
    stats.insert(
        PathBuf::from("other"),
        stats_with_children(&["main.rs", "b.gen"], &[], 1),
    );

    let violations = checker.check(&dir_tree(stats));

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("other"));
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn count_exclude_preserves_root_anchors_and_basename_patterns() {
    // Same semantics the scan-time matcher had: unqualified patterns fall back
    // to basename matching, explicit paths never do.
    let checker = StructureChecker::new(&config_with_count_exclude(
        0,
        &["./root.rs", "*.tmp", "./src/**"],
    ))
    .unwrap();
    let mut stats = HashMap::new();
    // Configuration root is keyed as "." after logical rebasing.
    stats.insert(
        PathBuf::from("."),
        stats_with_children(&["root.rs"], &[], 0),
    );
    stats.insert(
        PathBuf::from("nested"),
        stats_with_children(&["root.rs", "cache.tmp"], &[], 1),
    );
    stats.insert(
        PathBuf::from("src"),
        stats_with_children(&["generated.rs"], &[], 1),
    );
    stats.insert(
        PathBuf::from("other/src"),
        stats_with_children(&["generated.rs"], &[], 2),
    );

    let violations = checker.check(&dir_tree(stats));

    // "./root.rs" excludes only the root-level file; "*.tmp" excludes by
    // basename everywhere; "./src/**" excludes the src subtree only.
    assert_eq!(violations.len(), 2);
    assert_eq!(violations[0].path, PathBuf::from("nested"));
    assert_eq!(violations[0].actual, 1);
    assert_eq!(violations[1].path, PathBuf::from("other/src"));
    assert_eq!(violations[1].actual, 1);
}

#[test]
fn directories_are_excluded_from_dir_count() {
    let config = StructureConfig {
        max_dirs: Some(1),
        count_exclude: vec!["build".to_string()],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir("src", &[], &["api", "build"], 1);

    let violations = checker.check(&tree);

    assert!(violations.is_empty());
}

#[test]
fn excluded_directory_still_counts_without_pattern() {
    let config = StructureConfig {
        max_dirs: Some(1),
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir("src", &[], &["api", "build"], 1);

    let violations = checker.check(&tree);

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].violation_type, ViolationType::DirCount);
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn warn_thresholds_apply_to_effective_counts() {
    let config = StructureConfig {
        max_files: Some(10),
        warn_threshold: Some(0.8), // Warn above 8 files
        count_exclude: vec!["*.md".to_string()],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    // 10 raw children, 8 effective: at (not above) the warn boundary.
    let files: Vec<String> = (0..8)
        .map(|i| format!("f{i}.rs"))
        .chain(["a.md".to_string(), "b.md".to_string()])
        .collect();
    let file_refs: Vec<&str> = files.iter().map(String::as_str).collect();
    stats.insert(
        PathBuf::from("src"),
        stats_with_children(&file_refs, &[], 1),
    );

    let violations = checker.check(&dir_tree(stats));

    assert!(violations.is_empty());
}

#[test]
fn count_exclude_applies_within_rule_scoped_limits() {
    // The global exclusion caliber applies no matter which rule's limits win.
    let config = StructureConfig {
        max_files: Some(100),
        count_exclude: vec!["*.gen".to_string()],
        rules: vec![StructureRule {
            scope: "src/api/**".to_string(),
            max_files: Some(1),
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api/v1"),
        stats_with_children(&["handler.rs", "schema.gen"], &[], 3),
    );

    let violations = checker.check(&dir_tree(stats));

    assert!(violations.is_empty());
}

#[test]
fn invalid_count_exclude_pattern_returns_error() {
    let config = StructureConfig {
        max_files: Some(10),
        count_exclude: vec!["[invalid".to_string()],
        ..Default::default()
    };

    let result = StructureChecker::new(&config);

    assert!(result.is_err());
}

// =============================================================================
// Rule-level count_exclude: the rule that wins limit resolution (last match)
// also defines the counting caliber, unioned with the global exclusions.
// =============================================================================

#[test]
fn rule_count_exclude_applies_only_within_rule_scope() {
    let config = StructureConfig {
        max_files: Some(1),
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            count_exclude: vec!["*.gen".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api"),
        stats_with_children(&["handler.rs", "schema.gen"], &[], 2),
    );
    stats.insert(
        PathBuf::from("docs"),
        stats_with_children(&["index.md", "site.gen"], &[], 1),
    );

    let violations = checker.check(&dir_tree(stats));

    // The rule sets no limits, so max_files falls back to the global value,
    // but its counting caliber still applies inside its scope. Outside the
    // scope, *.gen counts normally.
    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("docs"));
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn earlier_matching_rule_count_exclude_is_superseded() {
    // Both rules match src/api/v1; the LAST one wins and it defines the
    // caliber, so the first rule's *.gen exclusion must not leak through.
    let config = StructureConfig {
        rules: vec![
            StructureRule {
                scope: "src/**".to_string(),
                max_files: Some(1),
                count_exclude: vec!["*.gen".to_string()],
                ..Default::default()
            },
            StructureRule {
                scope: "src/api/**".to_string(),
                max_files: Some(1),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api/v1"),
        stats_with_children(&["main.rs", "schema.gen"], &[], 3),
    );
    stats.insert(
        PathBuf::from("src/lib"),
        stats_with_children(&["main.rs", "schema.gen"], &[], 2),
    );

    let violations = checker.check(&dir_tree(stats));

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("src/api/v1"));
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn last_matching_rule_count_exclude_wins() {
    // Mirror of the superseded case: the exclusion sits on the LAST rule.
    let config = StructureConfig {
        rules: vec![
            StructureRule {
                scope: "src/**".to_string(),
                max_files: Some(1),
                ..Default::default()
            },
            StructureRule {
                scope: "src/api/**".to_string(),
                max_files: Some(1),
                count_exclude: vec!["*.gen".to_string()],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api/v1"),
        stats_with_children(&["main.rs", "schema.gen"], &[], 3),
    );
    stats.insert(
        PathBuf::from("src/lib"),
        stats_with_children(&["main.rs", "schema.gen"], &[], 2),
    );

    let violations = checker.check(&dir_tree(stats));

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("src/lib"));
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn rule_count_exclude_unions_with_global() {
    // Global housekeeping excludes stay active when a rule adds its own.
    let config = StructureConfig {
        count_exclude: vec![".gitkeep".to_string()],
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            max_files: Some(1),
            count_exclude: vec!["*.gen".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api"),
        stats_with_children(&["main.rs", "schema.gen", ".gitkeep"], &[], 2),
    );

    let violations = checker.check(&dir_tree(stats));

    assert!(violations.is_empty());
}

#[test]
fn global_count_exclude_applies_when_matched_rule_adds_none() {
    let config = StructureConfig {
        count_exclude: vec![".gitkeep".to_string()],
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            max_files: Some(1),
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api"),
        stats_with_children(&["main.rs", ".gitkeep"], &[], 2),
    );

    let violations = checker.check(&dir_tree(stats));

    assert!(violations.is_empty());
}

#[test]
fn rule_count_exclude_path_qualified_vs_basename() {
    // Within one rule's scope: a path-qualified pattern only excludes under
    // its anchored directory, while an unqualified pattern matches basenames
    // anywhere the rule applies.
    let config = StructureConfig {
        max_files: Some(1),
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            count_exclude: vec!["src/api/*.gen".to_string(), "*.tmp".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    stats.insert(
        PathBuf::from("src/api"),
        stats_with_children(&["main.rs", "schema.gen", "cache.tmp"], &[], 2),
    );
    stats.insert(
        PathBuf::from("src/lib"),
        stats_with_children(&["main.rs", "schema.gen", "cache.tmp"], &[], 2),
    );

    let violations = checker.check(&dir_tree(stats));

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("src/lib"));
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn rule_count_exclude_applies_to_dir_count() {
    let config = StructureConfig {
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            max_dirs: Some(1),
            count_exclude: vec!["build".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut stats = HashMap::new();
    insert_populated_children(&mut stats, "src/app", &[], &["api", "build"], 2);
    insert_populated_children(&mut stats, "src/pkg", &[], &["api", "cache"], 2);

    let violations = checker.check(&dir_tree(stats));

    assert_eq!(violations.len(), 1);
    assert_eq!(violations[0].path, PathBuf::from("src/pkg"));
    assert_eq!(violations[0].violation_type, ViolationType::DirCount);
    assert_eq!(violations[0].actual, 2);
}

#[test]
fn invalid_rule_count_exclude_pattern_error_identifies_the_rule() {
    let config = StructureConfig {
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            max_files: Some(10),
            count_exclude: vec!["[invalid".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };

    let Err(error) = StructureChecker::new(&config) else {
        panic!("invalid pattern must fail checker construction");
    };

    // With many [[structure.rules]], the pattern alone does not locate the
    // offending entry; the error must name the rule's index and scope.
    let message = error.to_string();
    assert!(message.contains("[invalid"), "message: {message}");
    assert!(message.contains("structure.rules[0]"), "message: {message}");
    assert!(message.contains("src/**"), "message: {message}");
}

// =============================================================================
// Explain: count_exclude provenance and raw vs effective counts.
// =============================================================================

#[test]
fn explain_lists_global_then_winning_rule_count_exclude() {
    let config = StructureConfig {
        count_exclude: vec![".gitkeep".to_string()],
        rules: vec![
            StructureRule {
                scope: "src/**".to_string(),
                count_exclude: vec!["*.gen".to_string()],
                ..Default::default()
            },
            StructureRule {
                scope: "src/api/**".to_string(),
                count_exclude: vec!["*.tmp".to_string()],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();

    let explanation = checker.explain(&PathBuf::from("src/api/v1"), DirInventorySource::NotScanned);

    // Global first, then the winning (last-match) rule; the superseded
    // rule's *.gen contributes nothing even though its scope matches.
    assert_eq!(explanation.inventory, DirInventory::NotScanned);
    assert_eq!(explanation.count_exclude.len(), 2);
    assert_eq!(explanation.count_exclude[0].pattern, ".gitkeep");
    assert_eq!(
        explanation.count_exclude[0].source,
        CountExcludeSource::Global
    );
    assert_eq!(explanation.count_exclude[1].pattern, "*.tmp");
    assert_eq!(
        explanation.count_exclude[1].source,
        CountExcludeSource::Rule {
            index: 1,
            scope: "src/api/**".to_string()
        }
    );
    // No inventory means no hits at all, not merely empty hit lists.
    assert!(explanation.count_exclude[1].hits.is_none());
}

#[test]
fn explain_reports_raw_and_effective_counts_with_per_pattern_hits() {
    let config = StructureConfig {
        count_exclude: vec!["*.md".to_string()],
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            count_exclude: vec!["*.gen".to_string(), "build".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir(
        "src/app",
        &["main.rs", "README.md", "schema.gen"],
        &["api", "build"],
        2,
    );

    let explanation = checker.explain(&PathBuf::from("src/app"), scanned_inventory(&tree));

    let counts = scanned_counts(&explanation);
    assert_eq!(counts.raw_file_count, 3);
    assert_eq!(counts.raw_dir_count, 2);
    assert_eq!(counts.effective_file_count, 1);
    assert_eq!(counts.effective_dir_count, 1);

    assert_eq!(hits(&explanation, 0).files, vec!["README.md"]);
    assert!(hits(&explanation, 0).dirs.is_empty());
    assert_eq!(hits(&explanation, 1).files, vec!["schema.gen"]);
    assert_eq!(hits(&explanation, 2).dirs, vec!["build"]);
    assert!(hits(&explanation, 2).files.is_empty());
}

#[test]
fn explain_attributes_child_to_every_matching_pattern() {
    // A child matched by both a global and a rule pattern shows up under
    // each, while the effective count drops it only once.
    let config = StructureConfig {
        count_exclude: vec!["*.md".to_string()],
        rules: vec![StructureRule {
            scope: "docs/**".to_string(),
            count_exclude: vec!["README.*".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir("docs/site", &["README.md", "guide.md"], &[], 2);

    let explanation = checker.explain(&PathBuf::from("docs/site"), scanned_inventory(&tree));

    assert_eq!(hits(&explanation, 0).files, vec!["README.md", "guide.md"]);
    assert_eq!(hits(&explanation, 1).files, vec!["README.md"]);
    assert_eq!(scanned_counts(&explanation).effective_file_count, 0);
}

#[test]
fn explain_shows_rule_caliber_even_when_limits_fall_back_to_global() {
    // The winning rule defines the counting caliber even though every limit
    // field falls back to the global value.
    let config = StructureConfig {
        max_files: Some(5),
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            count_exclude: vec!["*.gen".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();

    let explanation = checker.explain(&PathBuf::from("src/api"), DirInventorySource::NotScanned);

    assert_eq!(explanation.effective_max_files, Some(5));
    assert_eq!(explanation.count_exclude.len(), 1);
    assert_eq!(
        explanation.count_exclude[0].source,
        CountExcludeSource::Rule {
            index: 0,
            scope: "src/**".to_string()
        }
    );
}

#[test]
fn explain_outside_any_rule_lists_only_global_patterns() {
    let config = StructureConfig {
        count_exclude: vec!["*.md".to_string()],
        rules: vec![StructureRule {
            scope: "src/**".to_string(),
            count_exclude: vec!["*.gen".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir("docs", &["site.gen", "index.md"], &[], 1);

    let explanation = checker.explain(&PathBuf::from("docs"), scanned_inventory(&tree));

    assert_eq!(explanation.count_exclude.len(), 1);
    assert_eq!(
        explanation.count_exclude[0].source,
        CountExcludeSource::Global
    );
    let counts = scanned_counts(&explanation);
    assert_eq!(counts.raw_file_count, 2);
    // *.gen is not active here: the rule did not win for this directory.
    assert_eq!(counts.effective_file_count, 1);
}

#[test]
fn explain_path_qualified_pattern_reports_no_hits_elsewhere() {
    let config = StructureConfig {
        count_exclude: vec!["docs/*.md".to_string()],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir("src", &["README.md"], &[], 1);

    let explanation = checker.explain(&PathBuf::from("src"), scanned_inventory(&tree));

    // An inventory exists, so the pattern reports empty hits (not absent).
    assert!(hits(&explanation, 0).files.is_empty());
    let counts = scanned_counts(&explanation);
    assert_eq!(counts.effective_file_count, counts.raw_file_count);
}

#[test]
fn explain_no_visible_files_preserves_raw_counts_and_reports_no_hits() {
    let config = StructureConfig {
        max_files: Some(5),
        count_exclude: vec!["*.md".to_string()],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut raw = HashMap::new();
    raw.insert(PathBuf::from("empty"), stats_with_children(&[], &[], 1));
    let tree = dir_tree(raw);

    let empty = checker.explain(&PathBuf::from("empty"), scanned_inventory(&tree));
    assert_eq!(
        empty.inventory,
        DirInventory::NoVisibleFiles {
            counts: StructureCounts {
                raw_file_count: 0,
                raw_dir_count: 0,
                effective_file_count: 0,
                effective_dir_count: 0,
            },
            omitted_no_file_dirs: Vec::new(),
            omitted_from_dir_limits: false,
        }
    );
    assert!(empty.count_exclude[0].hits.is_none());
}

#[test]
fn explain_configured_scan_lists_omitted_no_file_dirs() {
    let config = StructureConfig {
        max_dirs: Some(5),
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("src"),
        stats_with_children(&["lib.rs"], &["active", "zeta", "alpha"], 1),
    );
    raw.insert(
        PathBuf::from("src/active"),
        stats_with_children(&["mod.rs"], &[], 2),
    );
    raw.insert(PathBuf::from("src/zeta"), stats_with_children(&[], &[], 2));
    raw.insert(PathBuf::from("src/alpha"), stats_with_children(&[], &[], 2));
    let tree = dir_tree(raw);

    let explanation = checker.explain(&PathBuf::from("src"), scanned_inventory(&tree));
    assert_eq!(
        explanation.inventory,
        DirInventory::ConfiguredScan {
            counts: StructureCounts {
                raw_file_count: 1,
                raw_dir_count: 3,
                effective_file_count: 1,
                effective_dir_count: 1,
            },
            omitted_no_file_dirs: vec!["alpha".to_string(), "zeta".to_string()],
        }
    );
}

#[test]
fn explain_excluded_from_scan_reports_no_counts_and_no_hits() {
    // A directory absent from the scanned tree has no roster: the explanation
    // must say so instead of inventing counts `check` would never enforce.
    let config = StructureConfig {
        max_files: Some(5),
        count_exclude: vec!["*.md".to_string()],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();
    let tree = tree_with_populated_dir("src", &["main.rs"], &[], 1);

    let explanation = checker.explain(&PathBuf::from("vendor"), scanned_inventory(&tree));

    assert_eq!(explanation.inventory, DirInventory::ExcludedFromScan);
    assert!(explanation.count_exclude[0].hits.is_none());
}

#[test]
fn explain_matches_path_qualified_count_exclude_for_non_canonical_dir_paths() {
    // Non-canonical caller paths (`src///`, `././`, `..///`) hit normalized tree
    // nodes and must join file names in normalized path space so repeated
    // separators or leading `./` do not break path-qualified `count_exclude`.
    let config = StructureConfig {
        max_files: Some(1),
        count_exclude: vec![
            "src/foo.rs".to_string(),
            "./README.md".to_string(),
            "../shared.rs".to_string(),
        ],
        ..Default::default()
    };
    let checker = StructureChecker::new(&config).unwrap();

    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("."),
        stats_with_children(&["README.md", "main.rs"], &["src"], 0),
    );
    raw.insert(
        PathBuf::from("src"),
        stats_with_children(&["foo.rs", "bar.rs"], &[], 1),
    );
    raw.insert(
        PathBuf::from(".."),
        stats_with_children(&["shared.rs", "keep.rs"], &[], 1),
    );
    let tree = dir_tree(raw);

    assert!(checker.check(&tree).is_empty());

    let src_exp = checker.explain(Path::new("src///"), scanned_inventory(&tree));
    assert_eq!(src_exp.path, Path::new("src///"));
    assert_eq!(hits(&src_exp, 0).files, vec!["foo.rs"]);
    assert_eq!(scanned_counts(&src_exp).raw_file_count, 2);
    assert_eq!(scanned_counts(&src_exp).effective_file_count, 1);

    for root_alias in ["././", "./.", ".//"] {
        let root_exp = checker.explain(Path::new(root_alias), scanned_inventory(&tree));
        assert_eq!(root_exp.path, Path::new(root_alias));
        assert_eq!(hits(&root_exp, 1).files, vec!["README.md"]);
        assert_eq!(scanned_counts(&root_exp).raw_file_count, 2);
        assert_eq!(scanned_counts(&root_exp).effective_file_count, 1);
    }

    let parent_exp = checker.explain(Path::new("..///"), scanned_inventory(&tree));
    assert_eq!(parent_exp.path, Path::new("..///"));
    assert_eq!(hits(&parent_exp, 2).files, vec!["shared.rs"]);
    assert_eq!(scanned_counts(&parent_exp).raw_file_count, 2);
    assert_eq!(scanned_counts(&parent_exp).effective_file_count, 1);
}

#[test]
fn check_with_report_matches_path_qualified_count_exclude_for_unrooted_non_canonical_keys() {
    // Unrooted `ScannedDirTree` entries may retain raw keys (`src///`, `./.`);
    // `count_exclude` matching must use `norm_path` while violations still
    // report the preserved display path.
    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("src///"),
        stats_with_children(&["foo.rs", "bar.rs"], &[], 1),
    );
    raw.insert(
        PathBuf::from("./."),
        stats_with_children(&["README.md", "lib.rs"], &[], 0),
    );
    let tree = dir_tree(raw);

    let pass_checker = StructureChecker::new(&config_with_count_exclude(
        1,
        &["src/foo.rs", "./README.md"],
    ))
    .unwrap();
    assert!(pass_checker.check_with_report(&tree).violations.is_empty());

    let fail_checker = StructureChecker::new(&config_with_count_exclude(
        0,
        &["src/foo.rs", "./README.md"],
    ))
    .unwrap();
    let violations = fail_checker.check_with_report(&tree).violations;
    assert_eq!(violations.len(), 2);
    assert_eq!(violations[0].path, PathBuf::from("./."));
    assert_eq!(violations[0].actual, 1);
    assert_eq!(violations[1].path, PathBuf::from("src///"));
    assert_eq!(violations[1].actual, 1);
}
