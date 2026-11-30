//! Tests for text and JSON output formatting in explain command.
//!
//! Covers: content/structure explanation formatting, `warn_at` source display,
//! excluded file output, and edge cases like unlimited/none limits.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::checker::{DirInventorySource, DirStats, ScannedDirTree};
use crate::cli::ExplainFormat;
use crate::config::{Config, ContentConfig, ContentRule, StructureConfig, StructureRule};

use super::super::{
    format_content_explanation, format_limit, format_no_structure_limits_notice,
    format_structure_explanation,
};

// ============================================================================
// Content formatting tests
// ============================================================================

#[test]
fn format_content_text_output_contains_expected_sections() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("Path:"));
    assert!(output.contains("Content Rules (SLOC Limits):"));
    assert!(output.contains("Matched:"));
    assert!(output.contains("Limit:"));
    assert!(output.contains("Warn at:"));
    assert!(output.contains("Skip:"));
    assert!(output.contains("Rule Chain"));
}

#[test]
fn format_content_json_output_is_valid() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Json).unwrap();

    // Verify it's valid JSON
    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert!(parsed.get("path").is_some());
    assert!(parsed.get("matched_rule").is_some());
    assert!(parsed.get("effective_limit").is_some());
}

#[test]
fn format_content_with_rule_shows_pattern() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            rules: vec![ContentRule {
                pattern: "**/*.rs".to_string(),
                max_lines: 300,
                warn_threshold: None,
                warn_at: None,
                skip_comments: None,
                skip_blank: None,
                reason: None,
                expires: None,
            }],
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("[[content.rules]]"));
    assert!(output.contains("**/*.rs"));
}

#[test]
fn format_content_with_rule_reason_shows_reason() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            rules: vec![ContentRule {
                pattern: "legacy/**".to_string(),
                max_lines: 2000,
                warn_threshold: None,
                warn_at: None,
                skip_comments: None,
                skip_blank: None,
                reason: Some("Legacy code".to_string()),
                expires: None,
            }],
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("legacy/old.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("[[content.rules]]"));
    assert!(output.contains("Legacy code"));
}

#[test]
fn format_content_excluded_file_text() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            exclude: vec!["**/*.gen.rs".to_string()],
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/api.gen.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("EXCLUDED"));
    assert!(output.contains("**/*.gen.rs"));
    assert!(output.contains("excluded from SLOC counting"));
}

#[test]
fn format_content_excluded_file_json() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            exclude: vec!["**/*.generated.ts".to_string()],
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/models.generated.ts"));
    let output = format_content_explanation(&explanation, ExplainFormat::Json).unwrap();

    // Verify it's valid JSON
    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert!(parsed.get("is_excluded").is_some());
    assert_eq!(parsed["is_excluded"].as_bool(), Some(true));
    assert!(parsed.get("matched_rule").is_some());
}

// ============================================================================
// Warn-at source formatting tests
// ============================================================================

#[test]
fn format_content_text_shows_global_percentage_source() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            warn_threshold: 0.9,
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config)
        .unwrap()
        .with_warning_threshold(0.9);
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    // Should show percentage and global source
    assert!(output.contains("(from [content], 90%)"));
}

#[test]
fn format_content_text_shows_global_absolute_source() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            warn_at: Some(400),
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    // Should show global source with absolute
    assert!(output.contains("(from [content], absolute)"));
    assert!(output.contains("400 lines"));
}

#[test]
fn format_content_text_shows_rule_absolute_source_with_index() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            rules: vec![ContentRule {
                pattern: "**/*.rs".to_string(),
                max_lines: 300,
                warn_at: Some(250),
                warn_threshold: None,
                skip_comments: None,
                skip_blank: None,
                reason: None,
                expires: None,
            }],
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    // Should show rule source with index and absolute
    assert!(output.contains("(from content.rules[0], absolute)"));
    assert!(output.contains("250 lines"));
}

#[test]
fn format_content_text_shows_rule_percentage_source_with_index() {
    let config = Config {
        content: ContentConfig {
            max_lines: 500,
            rules: vec![ContentRule {
                pattern: "**/*.rs".to_string(),
                max_lines: 300,
                warn_at: None,
                warn_threshold: Some(0.8),
                skip_comments: None,
                skip_blank: None,
                reason: None,
                expires: None,
            }],
            ..Default::default()
        },
        ..Default::default()
    };

    let checker = crate::checker::ThresholdChecker::new(config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src/main.rs"));
    let output = format_content_explanation(&explanation, ExplainFormat::Text).unwrap();

    // Should show rule source with index and percentage (300 * 0.8 = 240)
    assert!(output.contains("(from content.rules[0], 80%)"));
    assert!(output.contains("240 lines"));
}

// ============================================================================
// Structure formatting tests
// ============================================================================

#[test]
fn format_structure_text_output_contains_expected_sections() {
    let config = StructureConfig {
        max_files: Some(10),
        max_dirs: Some(5),
        ..Default::default()
    };

    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("Path:"));
    assert!(output.contains("Structure Rules (Directory Limits):"));
    assert!(output.contains("Matched:"));
    assert!(output.contains("Limits:"));
    assert!(output.contains("Warn at:"));
    assert!(output.contains("Rule Chain"));
}

#[test]
fn format_structure_json_output_is_valid() {
    let config = StructureConfig {
        max_files: Some(10),
        max_dirs: Some(5),
        ..Default::default()
    };

    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();

    // Verify it's valid JSON
    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert!(parsed.get("path").is_some());
    assert!(parsed.get("matched_rule").is_some());
    assert!(parsed.get("effective_max_files").is_some());
}

#[test]
fn format_structure_with_rule_reason_shows_reason() {
    let config = StructureConfig {
        max_files: Some(10),
        max_dirs: Some(5),
        rules: vec![StructureRule {
            scope: "legacy/*".to_string(),
            max_files: Some(100),
            reason: Some("Legacy directory needs more files".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    };

    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let explanation = checker.explain(
        &PathBuf::from("legacy/module"),
        DirInventorySource::NotScanned,
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("Reason:"));
    assert!(output.contains("Legacy directory needs more files"));
}

#[test]
fn format_structure_with_unlimited_shows_unlimited() {
    let config = StructureConfig {
        max_files: Some(-1),
        max_dirs: Some(5),
        ..Default::default()
    };

    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("max_files=unlimited"));
}

#[test]
fn format_structure_with_no_limits_shows_none() {
    let config = StructureConfig {
        max_files: None,
        max_dirs: None,
        max_depth: None,
        ..Default::default()
    };

    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("max_files=none"));
    assert!(output.contains("max_dirs=none"));
    assert!(output.contains("max_depth=none"));
}

// ============================================================================
// Count exclude formatting tests
// ============================================================================

fn count_exclude_config() -> StructureConfig {
    StructureConfig {
        max_files: Some(10),
        count_exclude: vec!["*.md".to_string(), ".gitkeep".to_string()],
        rules: vec![StructureRule {
            scope: "src/*".to_string(),
            count_exclude: vec!["*.gen".to_string(), "build".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn count_exclude_inventory() -> ScannedDirTree {
    let mut tree = HashMap::new();
    tree.insert(
        PathBuf::from("src/api"),
        DirStats {
            files: vec!["a.rs".into(), "README.md".into(), "x.gen".into()],
            dirs: vec!["build".into()],
            depth: 2,
        },
    );
    tree.insert(
        PathBuf::from("src/api/build"),
        DirStats {
            files: vec!["out.js".into()],
            dirs: Vec::new(),
            depth: 3,
        },
    );
    ScannedDirTree::try_from(tree).unwrap()
}

#[test]
fn format_structure_text_shows_counts_and_count_exclude_hits() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();
    let inventory = count_exclude_inventory();

    let explanation = checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ConfiguredScan(&inventory),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("Counts:  files=3 raw -> 1 effective, dirs=1 raw -> 0 effective"));
    // Residual divergence (check-time CLI flags) is labeled, not hidden.
    assert!(output.contains("Note:    counts reflect the configured scan"));
    assert!(output.contains("check-time CLI flags"));
    assert!(output.contains("Count Exclude (global + matched rule):"));
    assert!(output.contains("\"*.md\" (from [structure]) -> excluded: README.md"));
    assert!(output.contains("\".gitkeep\" (from [structure]) -> excluded: (none)"));
    assert!(output.contains("\"*.gen\" (from structure.rules[0] \"src/*\") -> excluded: x.gen"));
    // Excluded directories are marked with a trailing slash.
    assert!(output.contains("\"build\" (from structure.rules[0] \"src/*\") -> excluded: build/"));
}

#[test]
fn format_structure_text_without_inventory_lists_patterns_without_hits() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let explanation = checker.explain(&PathBuf::from("src/api"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(!output.contains("Counts:"));
    assert!(!output.contains("excluded:"));
    assert!(output.contains("\"*.md\" (from [structure])"));
    assert!(output.contains("\"*.gen\" (from structure.rules[0] \"src/*\")"));
}

#[test]
fn format_structure_text_without_count_exclude_omits_section() {
    let config = StructureConfig {
        max_files: Some(10),
        ..Default::default()
    };

    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let explanation = checker.explain(&PathBuf::from("src"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(!output.contains("Count Exclude"));
}

#[test]
fn format_structure_json_includes_count_exclude_and_counts() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();
    let inventory = count_exclude_inventory();

    let explanation = checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ConfiguredScan(&inventory),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert_eq!(parsed["inventory"]["basis"], "configured_scan");
    assert_eq!(parsed["inventory"]["counts"]["raw_file_count"], 3);
    assert_eq!(parsed["inventory"]["counts"]["effective_file_count"], 1);
    assert_eq!(parsed["count_exclude"][0]["source"]["type"], "global");
    assert_eq!(parsed["count_exclude"][0]["hits"]["files"][0], "README.md");
    assert_eq!(parsed["count_exclude"][2]["source"]["type"], "rule");
    assert_eq!(parsed["count_exclude"][2]["source"]["index"], 0);
    assert_eq!(parsed["count_exclude"][2]["source"]["scope"], "src/*");
}

#[test]
fn format_structure_json_distinguishes_not_scanned_from_no_hits() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let explanation = checker.explain(&PathBuf::from("src/api"), DirInventorySource::NotScanned);
    let output = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert_eq!(parsed["inventory"]["basis"], "not_scanned");
    assert!(parsed["inventory"].get("counts").is_none());
    // Without an inventory the hit lists are omitted entirely, so "no hits"
    // (empty arrays) stays distinguishable from "no inventory" in isolation.
    assert!(parsed["count_exclude"][0].get("hits").is_none());
}

#[test]
fn format_structure_text_labels_no_visible_files_directory() {
    // With max_files only (no max_dirs/max_depth): preserves raw->effective 0 counts,
    // mentions allow/deny policies, and omits max_dirs/max_depth hint.
    let files_only_checker =
        crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();
    let mut empty_raw = HashMap::new();
    empty_raw.insert(
        PathBuf::from("src"),
        DirStats {
            files: Vec::new(),
            dirs: vec!["api".into()],
            depth: 1,
        },
    );
    empty_raw.insert(
        PathBuf::from("src/api"),
        DirStats {
            files: Vec::new(),
            dirs: Vec::new(),
            depth: 2,
        },
    );
    let empty_tree = ScannedDirTree::try_from(empty_raw).unwrap();

    let explanation = files_only_checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ConfiguredScan(&empty_tree),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains(
        "Counts:  files=0 raw -> 0 effective, dirs=0 raw -> 0 effective (no visible files in subtree)"
    ));
    assert!(output.contains(
        "Note:    no visible files in directory subtree (directory allow/deny policies still apply)"
    ));
    assert!(!output.contains("max_dirs/max_depth"));
    assert!(!output.contains("excluded:"));

    // With finite max_dirs (inherited via parent `src` or global): mentions max_dirs/max_depth
    // and `.gitkeep` (or another permitted file) hint.
    let mut dir_limit_cfg = count_exclude_config();
    dir_limit_cfg.max_dirs = Some(5);
    let dir_limit_checker = crate::checker::StructureChecker::new(&dir_limit_cfg).unwrap();
    let dir_explanation = dir_limit_checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ConfiguredScan(&empty_tree),
    );
    let dir_output = format_structure_explanation(&dir_explanation, ExplainFormat::Text).unwrap();

    assert!(dir_output.contains("skipped for max_dirs/max_depth"));
    assert!(dir_output.contains("directory allow/deny policies still apply"));
    assert!(dir_output.contains("add .gitkeep or another permitted file to include"));

    // Empty parent directory with empty child dirs surfaces raw_dir_count, omitted child names,
    // and clarifies that leaf directories need files.
    let parent_explanation = dir_limit_checker.explain(
        &PathBuf::from("src"),
        DirInventorySource::ConfiguredScan(&empty_tree),
    );
    let parent_output =
        format_structure_explanation(&parent_explanation, ExplainFormat::Text).unwrap();
    assert!(parent_output.contains(
        "Counts:  files=0 raw -> 0 effective, dirs=1 raw -> 0 effective (1 with no visible files omitted; no visible files in subtree)"
    ));
    assert!(parent_output.contains("Omitted (no visible files): api/"));
    assert!(parent_output.contains("in leaf directories to include"));
}

#[test]
fn format_structure_json_labels_no_visible_files_directory() {
    let mut cfg = count_exclude_config();
    cfg.max_dirs = Some(5);
    let checker = crate::checker::StructureChecker::new(&cfg).unwrap();
    let mut empty_raw = HashMap::new();
    empty_raw.insert(
        PathBuf::from("src"),
        DirStats {
            files: Vec::new(),
            dirs: vec!["beta".into(), "alpha".into()],
            depth: 1,
        },
    );
    empty_raw.insert(PathBuf::from("src/beta"), DirStats::default());
    empty_raw.insert(PathBuf::from("src/alpha"), DirStats::default());
    let empty_tree = ScannedDirTree::try_from(empty_raw).unwrap();

    let explanation = checker.explain(
        &PathBuf::from("src"),
        DirInventorySource::ConfiguredScan(&empty_tree),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert_eq!(parsed["inventory"]["basis"], "no_visible_files");
    assert_eq!(parsed["inventory"]["counts"]["raw_file_count"], 0);
    assert_eq!(parsed["inventory"]["counts"]["raw_dir_count"], 2);
    assert_eq!(parsed["inventory"]["counts"]["effective_file_count"], 0);
    assert_eq!(parsed["inventory"]["counts"]["effective_dir_count"], 0);
    assert_eq!(
        parsed["inventory"]["omitted_no_file_dirs"],
        serde_json::json!(["alpha", "beta"])
    );
    assert_eq!(parsed["inventory"]["omitted_from_dir_limits"], true);
    assert!(parsed["count_exclude"][0].get("hits").is_none());
}

#[test]
fn format_structure_text_and_json_surface_omitted_no_file_child_dirs() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let mut one_omitted_raw = HashMap::new();
    one_omitted_raw.insert(
        PathBuf::from("src"),
        DirStats {
            files: vec!["a.rs".into()],
            dirs: vec!["sub".into(), "empty_one".into()],
            depth: 1,
        },
    );
    one_omitted_raw.insert(
        PathBuf::from("src/sub"),
        DirStats {
            files: vec!["mod.rs".into()],
            dirs: Vec::new(),
            depth: 2,
        },
    );
    one_omitted_raw.insert(PathBuf::from("src/empty_one"), DirStats::default());
    let one_omitted = ScannedDirTree::try_from(one_omitted_raw.clone()).unwrap();

    let out_one = format_structure_explanation(
        &checker.explain(
            &PathBuf::from("src"),
            DirInventorySource::ConfiguredScan(&one_omitted),
        ),
        ExplainFormat::Text,
    )
    .unwrap();
    assert!(out_one.contains("dirs=2 raw -> 1 effective (1 with no visible files omitted)"));
    assert!(out_one.contains("Omitted (no visible files): empty_one/"));
    assert!(out_one.contains("scanner excludes + gitignore + no-visible-file dir pruning"));

    let mut two_omitted_raw = one_omitted_raw;
    two_omitted_raw
        .get_mut(&PathBuf::from("src"))
        .unwrap()
        .dirs
        .push("logs".into());
    two_omitted_raw.insert(PathBuf::from("src/logs"), DirStats::default());
    let two_omitted = ScannedDirTree::try_from(two_omitted_raw).unwrap();

    let out_two = format_structure_explanation(
        &checker.explain(
            &PathBuf::from("src"),
            DirInventorySource::ConfiguredScan(&two_omitted),
        ),
        ExplainFormat::Text,
    )
    .unwrap();
    assert!(out_two.contains("dirs=3 raw -> 1 effective (2 with no visible files omitted)"));
    assert!(out_two.contains("Omitted (no visible files): empty_one/, logs/"));

    let json_two = format_structure_explanation(
        &checker.explain(
            &PathBuf::from("src"),
            DirInventorySource::ConfiguredScan(&two_omitted),
        ),
        ExplainFormat::Json,
    )
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_two).unwrap();
    assert_eq!(parsed["inventory"]["basis"], "configured_scan");
    assert_eq!(parsed["inventory"]["counts"]["raw_dir_count"], 3);
    assert_eq!(parsed["inventory"]["counts"]["effective_dir_count"], 1);
    assert_eq!(
        parsed["inventory"]["omitted_no_file_dirs"],
        serde_json::json!(["empty_one", "logs"])
    );
}

#[test]
fn format_structure_text_labels_directory_excluded_from_scan() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();
    let empty_scan = ScannedDirTree::empty();

    let explanation = checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ConfiguredScan(&empty_scan),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("Counts:  unavailable"));
    assert!(output.contains("the configured scan excludes this directory"));
    assert!(!output.contains("raw ->"));
    assert!(!output.contains("excluded:"));
}

#[test]
fn format_structure_json_labels_directory_excluded_from_scan() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();
    let empty_scan = ScannedDirTree::empty();

    let explanation = checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ConfiguredScan(&empty_scan),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert_eq!(parsed["inventory"]["basis"], "excluded_from_scan");
    assert!(parsed["inventory"].get("counts").is_none());
    assert!(parsed["count_exclude"][0].get("hits").is_none());
}

// ============================================================================
// format_limit helper tests
// ============================================================================

#[test]
fn format_limit_helper_values() {
    assert_eq!(format_limit(None), "none");
    assert_eq!(format_limit(Some(-1)), "unlimited");
    assert_eq!(format_limit(Some(0)), "0");
    assert_eq!(format_limit(Some(50)), "50");
}

#[test]
fn format_no_structure_limits_notice_distinguishes_global_policies_from_unconfigured() {
    let unconfigured =
        format_no_structure_limits_notice(std::path::Path::new("src"), false, ExplainFormat::Text)
            .unwrap();
    assert!(unconfigured.contains("Path: src"));
    assert!(unconfigured.contains("No structure rules configured."));
    assert!(unconfigured.contains("Add [structure] section"));

    let global_policies =
        format_no_structure_limits_notice(std::path::Path::new("src"), true, ExplainFormat::Text)
            .unwrap();
    assert!(global_policies.contains("Path: src"));
    assert!(global_policies.contains("No directory limits or [[structure.rules]] configured."));
    assert!(global_policies.contains("Global [structure] allow/deny policies are active"));
    assert!(global_policies.contains("sloc-guard config show"));
    assert!(!global_policies.contains("No structure rules configured."));

    let json_global =
        format_no_structure_limits_notice(std::path::Path::new("src"), true, ExplainFormat::Json)
            .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_global).unwrap();
    assert_eq!(parsed["path"], "src");
    assert_eq!(parsed["configured"], false);
    assert_eq!(parsed["global_policies_active"], true);
    assert!(
        parsed["message"]
            .as_str()
            .unwrap()
            .contains("Global [structure] allow/deny policies are active")
    );

    let json_unconfigured =
        format_no_structure_limits_notice(std::path::Path::new("src"), false, ExplainFormat::Json)
            .unwrap();
    let parsed_unconf: serde_json::Value = serde_json::from_str(&json_unconfigured).unwrap();
    assert_eq!(parsed_unconf["global_policies_active"], false);
    assert!(
        parsed_unconf["message"]
            .as_str()
            .unwrap()
            .contains("No structure rules configured.")
    );
}

#[test]
fn format_structure_omits_gitkeep_hint_for_count_excluded_empty_dir() {
    let cfg = StructureConfig {
        max_dirs: Some(0),
        count_exclude: vec!["cache".to_string()],
        ..Default::default()
    };
    let checker = crate::checker::StructureChecker::new(&cfg).unwrap();

    let mut raw = HashMap::new();
    raw.insert(
        PathBuf::from("."),
        DirStats {
            files: vec!["main.rs".into()],
            dirs: vec!["cache".into()],
            depth: 0,
        },
    );
    raw.insert(
        PathBuf::from("cache"),
        DirStats {
            files: Vec::new(),
            dirs: Vec::new(),
            depth: 1,
        },
    );
    let tree = ScannedDirTree::try_from(raw).unwrap();

    let explanation = checker.explain(
        &PathBuf::from("cache"),
        DirInventorySource::ConfiguredScan(&tree),
    );
    let text = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();
    assert!(text.contains(
        "Note:    no visible files in directory subtree (directory allow/deny policies still apply)"
    ));
    assert!(!text.contains(".gitkeep"));
    assert!(!text.contains("skipped for max_dirs/max_depth"));

    let json = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["inventory"]["basis"], "no_visible_files");
    assert_eq!(parsed["inventory"]["omitted_from_dir_limits"], false);
}
