//! Tests for text and JSON output formatting in explain command.
//!
//! Covers: content/structure explanation formatting, `warn_at` source display,
//! excluded file output, and edge cases like unlimited/none limits.

use std::path::PathBuf;

use crate::checker::{DirInventorySource, EmptyDirPruning};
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

fn count_exclude_inventory() -> crate::checker::DirStats {
    crate::checker::DirStats {
        files: vec!["a.rs".into(), "README.md".into(), "x.gen".into()],
        dirs: vec!["build".into()],
        empty_dir_pruning: EmptyDirPruning::default(),
        depth: 2,
    }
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
fn format_structure_text_labels_empty_directory_with_opt_out_hint() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let explanation = checker.explain(&PathBuf::from("src/api"), DirInventorySource::Empty);
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("Counts:  ignored - directory subtree is physically empty"));
    assert!(output.contains("ignore_empty_dirs = false"));
    assert!(!output.contains("raw ->"));
    assert!(!output.contains("excluded:"));
}

#[test]
fn format_structure_json_labels_empty_directory() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let explanation = checker.explain(&PathBuf::from("src/api"), DirInventorySource::Empty);
    let output = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();

    let parsed: serde_json::Value = serde_json::from_str(&output).expect("Invalid JSON output");
    assert_eq!(parsed["inventory"]["basis"], "empty");
    assert!(parsed["inventory"].get("counts").is_none());
    assert!(parsed["count_exclude"][0].get("hits").is_none());
}

#[test]
fn format_structure_text_and_json_label_all_entries_excluded_directory() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let explanation = checker.explain(
        &PathBuf::from("src/logs"),
        DirInventorySource::AllEntriesExcluded,
    );
    let text = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();
    assert!(text.contains("Counts:  ignored - all entries in this directory subtree are excluded"));
    assert!(text.contains("symlink handling"));
    assert!(!text.contains("raw ->"));

    let json_str = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("Invalid JSON output");
    assert_eq!(parsed["inventory"]["basis"], "all_entries_excluded");
    assert!(parsed["inventory"].get("counts").is_none());
    assert!(parsed["count_exclude"][0].get("hits").is_none());
}

#[test]
fn format_structure_text_surfaces_ignored_empty_child_dirs_and_regime() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let one_empty = crate::checker::DirStats {
        files: vec!["a.rs".into()],
        dirs: vec!["sub".into()],
        empty_dir_pruning: EmptyDirPruning::Enabled {
            ignored_empty_dirs: 1,
        },
        depth: 1,
    };
    let out_one = format_structure_explanation(
        &checker.explain(
            &PathBuf::from("src"),
            DirInventorySource::ConfiguredScan(&one_empty),
        ),
        ExplainFormat::Text,
    )
    .unwrap();
    assert!(out_one.contains("(1 empty dir ignored)"));
    assert!(out_one.contains("scanner excludes + gitignore + empty-dir pruning"));

    let two_empty = crate::checker::DirStats {
        empty_dir_pruning: EmptyDirPruning::Enabled {
            ignored_empty_dirs: 2,
        },
        ..one_empty
    };
    let out_two = format_structure_explanation(
        &checker.explain(
            &PathBuf::from("src"),
            DirInventorySource::ConfiguredScan(&two_empty),
        ),
        ExplainFormat::Text,
    )
    .unwrap();
    assert!(out_two.contains("(2 empty dirs ignored)"));

    let json_two = format_structure_explanation(
        &checker.explain(
            &PathBuf::from("src"),
            DirInventorySource::ConfiguredScan(&two_empty),
        ),
        ExplainFormat::Json,
    )
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_two).unwrap();
    assert_eq!(parsed["inventory"]["empty_dir_pruning"]["mode"], "enabled");
    assert_eq!(
        parsed["inventory"]["empty_dir_pruning"]["ignored_empty_dirs"],
        2
    );
    assert!(
        parsed["inventory"]["counts"]
            .get("ignored_empty_dir_count")
            .is_none()
    );
}

#[test]
fn format_structure_text_note_omits_empty_pruning_when_disabled() {
    let config = StructureConfig {
        max_dirs: Some(5),
        ignore_empty_dirs: false,
        ..Default::default()
    };
    let checker = crate::checker::StructureChecker::new(&config).unwrap();
    let stats = crate::checker::DirStats {
        files: vec!["a.rs".into()],
        dirs: vec!["empty".into()],
        empty_dir_pruning: EmptyDirPruning::Disabled,
        depth: 1,
    };

    let explanation = checker.explain(
        &PathBuf::from("src"),
        DirInventorySource::ConfiguredScan(&stats),
    );
    let output = format_structure_explanation(&explanation, ExplainFormat::Text).unwrap();

    assert!(output.contains("(scanner excludes + gitignore);"));
    assert!(!output.contains("empty-dir pruning"));

    let json_str = format_structure_explanation(&explanation, ExplainFormat::Json).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap();
    assert_eq!(parsed["inventory"]["empty_dir_pruning"]["mode"], "disabled");
    assert!(
        parsed["inventory"]["empty_dir_pruning"]
            .get("ignored_empty_dirs")
            .is_none()
    );
}

#[test]
fn format_structure_text_labels_directory_excluded_from_scan() {
    let checker = crate::checker::StructureChecker::new(&count_exclude_config()).unwrap();

    let explanation = checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ExcludedFromScan,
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

    let explanation = checker.explain(
        &PathBuf::from("src/api"),
        DirInventorySource::ExcludedFromScan,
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
    let unconfigured = format_no_structure_limits_notice(std::path::Path::new("src"), false);
    assert!(unconfigured.contains("Path: src"));
    assert!(unconfigured.contains("No structure rules configured."));
    assert!(unconfigured.contains("Add [structure] section"));

    let global_policies = format_no_structure_limits_notice(std::path::Path::new("src"), true);
    assert!(global_policies.contains("Path: src"));
    assert!(global_policies.contains("No directory limits or [[structure.rules]] configured."));
    assert!(global_policies.contains("Global [structure] allow/deny policies are active"));
    assert!(global_policies.contains("sloc-guard config show"));
    assert!(!global_policies.contains("No structure rules configured."));
}
