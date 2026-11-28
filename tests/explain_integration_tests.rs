//! Integration tests for the `explain` command.

mod common;

use common::{CONFIG_WITH_RULES, CONFIG_WITH_STRUCTURE_RULES, TestFixture};
use predicates::prelude::*;

// =============================================================================
// Basic Explain Command Tests
// =============================================================================

#[test]
fn explain_file_with_default_rules() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false

[content]
extensions = ["rs"]
max_lines = 100
warn_threshold = 0.8

[structure]
max_files = 10
max_dirs = 5
"#,
    );
    fixture.create_rust_file("src/main.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs"])
        .assert()
        .success()
        .stdout(predicate::str::contains("max_lines"))
        .stdout(predicate::str::contains("100"));
}

#[test]
fn explain_from_nested_directory_uses_project_relative_rule_path() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[content]
max_lines = 50

[[content.rules]]
pattern = "core/**"
max_lines = 200
"#,
    );
    fixture.create_rust_file("core/session/receive_test.rs", 100);
    let nested_cwd = fixture.path().join("core");

    sloc_guard!()
        .current_dir(&nested_cwd)
        .args(["explain", "session/receive_test.rs"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Path: core/session/receive_test.rs",
        ))
        .stdout(predicate::str::contains("pattern \"core/**\""))
        .stdout(predicate::str::contains("Limit:   200 lines"));

    sloc_guard!()
        .current_dir(nested_cwd)
        .args(["explain", "--sources"])
        .assert()
        .success()
        .stdout(predicate::str::contains(".sloc-guard.toml"))
        .stdout(predicate::str::contains("No configuration file found").not());
}

#[test]
fn explain_verbose_reports_source_on_stderr_without_polluting_json() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_rust_file("src/main.rs", 10);

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs", "--format", "json", "-v"])
        .assert()
        .success()
        .get_output()
        .clone();

    let _: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("Using configuration:"));
}

#[test]
fn explain_sources_does_not_emit_redundant_config_notice() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "--sources", "-v"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Using configuration:").not());
}

#[test]
fn explain_file_matching_rule() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_rust_file("tests/test_main.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "tests/test_main.rs"])
        .assert()
        .success()
        .stdout(predicate::str::contains("500")) // Rule limit for tests/**
        .stdout(predicate::str::contains("tests/**"));
}

#[test]
fn explain_directory_structure() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_STRUCTURE_RULES);
    fixture.create_dir("src/components/Button");
    fixture.create_rust_file("src/components/Button/index.rs", 10);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/components/Button"])
        .assert()
        .success()
        .stdout(predicate::str::contains("max_files"))
        .stdout(predicate::str::contains("max_dirs"));
}

#[test]
fn explain_project_root_uses_dot_identity() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_STRUCTURE_RULES);

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", ".", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();

    assert_eq!(json["path"], ".");
}

// =============================================================================
// Output Format Tests
// =============================================================================

#[test]
fn explain_text_format() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_rust_file("src/main.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs", "--format", "text"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Content Rules"));
}

#[test]
fn explain_json_format() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_rust_file("src/main.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs", "--format", "json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("{"))
        .stdout(predicate::str::contains("\"path\""));
}

#[test]
fn explain_json_parseable() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_rust_file("src/main.rs", 50);

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let json_str = String::from_utf8_lossy(&output);
    let _: serde_json::Value = serde_json::from_str(&json_str).expect("Should be valid JSON");
}

// =============================================================================
// Rule Chain Tests
// =============================================================================

#[test]
fn explain_shows_rule_chain_for_file() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false

[content]
extensions = ["rs"]
max_lines = 100
warn_threshold = 0.8

[[content.rules]]
pattern = "src/**"
max_lines = 200

[[content.rules]]
pattern = "src/core/**"
max_lines = 150

[structure]
max_files = 10
max_dirs = 5
"#,
    );
    fixture.create_rust_file("src/core/engine.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/core/engine.rs"])
        .assert()
        .success()
        // Should show the rule chain and which one matched
        .stdout(predicate::str::contains("150")); // Last matching rule wins
}

#[test]
fn explain_shows_rule_with_reason() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false

[content]
extensions = ["rs"]
max_lines = 100

[[content.rules]]
pattern = "**/legacy.rs"
max_lines = 500
reason = "Legacy code"

[structure]
max_files = 10
max_dirs = 5
"#,
    );
    fixture.create_rust_file("src/legacy.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/legacy.rs"])
        .assert()
        .success()
        .stdout(predicate::str::contains("500"))
        .stdout(predicate::str::contains("Legacy code"));
}

// =============================================================================
// Structure Explain Tests
// =============================================================================

#[test]
fn explain_empty_directory_reports_no_visible_files_basis_with_raw_counts() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_STRUCTURE_RULES);
    fixture.create_dir("src/empty_dir");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/empty_dir"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Counts:  files=0 raw -> 0 effective, dirs=0 raw -> 0 effective (no visible files in subtree)",
        ))
        .stdout(predicate::str::contains(
            "directory allow/deny policies still apply",
        ))
        .stdout(predicate::str::contains(
            "add .gitkeep or another permitted file to include",
        ));

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/empty_dir", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["inventory"]["basis"], "no_visible_files");
    assert_eq!(json["inventory"]["counts"]["raw_dir_count"], 0);
    assert_eq!(
        json["inventory"]["omitted_no_file_dirs"],
        serde_json::json!([])
    );
    assert_eq!(json["inventory"]["omitted_from_dir_limits"], true);
}

#[test]
fn explain_empty_parent_preserves_raw_child_dirs_and_parent_scoped_limit_hint() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false

[[structure.rules]]
scope = "src"
max_dirs = 2
"#,
    );
    fixture.create_dir("src/wip/b");
    fixture.create_dir("src/wip/a");

    // Explaining `src/wip` preserves raw_dir_count = 2 and omitted child names,
    // and notices `src` has max_dirs = 2 (`omitted_from_dir_limits = true`).
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/wip"])
        .assert()
        .success()
        .stdout(predicate::str::contains("dirs=2 raw -> 0 effective"))
        .stdout(predicate::str::contains(
            "Omitted (no visible files): a/, b/",
        ))
        .stdout(predicate::str::contains("skipped for max_dirs/max_depth"))
        .stdout(predicate::str::contains("in leaf directories to include"));

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/wip", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["inventory"]["basis"], "no_visible_files");
    assert_eq!(json["inventory"]["counts"]["raw_dir_count"], 2);
    assert_eq!(
        json["inventory"]["omitted_no_file_dirs"],
        serde_json::json!(["a", "b"])
    );
    assert_eq!(json["inventory"]["omitted_from_dir_limits"], true);
}

#[test]
fn explain_gitignored_only_directory_reports_no_visible_files_and_lists_names_on_parent() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = true

[structure]
max_files = 10
max_dirs = 5
"#,
    );
    fixture.create_file(".gitignore", "*.log\n");
    fixture.create_rust_file("src/active/lib.rs", 1);
    fixture.create_dir("src/empty_dir");
    fixture.create_file("src/logs/debug.log", "ignored\n");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/logs"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Counts:  files=0 raw -> 0 effective, dirs=0 raw -> 0 effective (no visible files in subtree)",
        ))
        .stdout(predicate::str::contains("skipped for max_dirs/max_depth"));

    let logs_json_out = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/logs", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let logs_json: serde_json::Value = serde_json::from_slice(&logs_json_out).unwrap();
    assert_eq!(logs_json["inventory"]["basis"], "no_visible_files");

    // Parent src reports raw_dir_count = 3, effective_dir_count = 1, and lists both omitted children.
    let src_json_out = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let src_json: serde_json::Value = serde_json::from_slice(&src_json_out).unwrap();
    assert_eq!(src_json["inventory"]["counts"]["raw_dir_count"], 3);
    assert_eq!(src_json["inventory"]["counts"]["effective_dir_count"], 1);
    assert_eq!(
        src_json["inventory"]["omitted_no_file_dirs"],
        serde_json::json!(["empty_dir", "logs"])
    );
}

#[test]
fn explain_parent_directory_surfaces_omitted_no_file_subdirs() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_STRUCTURE_RULES);
    fixture.create_rust_file("src/active/lib.rs", 1);
    fixture.create_dir("src/empty1");
    fixture.create_dir("src/empty2");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "dirs=3 raw -> 1 effective (2 with no visible files omitted)",
        ))
        .stdout(predicate::str::contains(
            "Omitted (no visible files): empty1/, empty2/",
        ))
        .stdout(predicate::str::contains("no-visible-file dir pruning"));

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(json["inventory"]["basis"], "configured_scan");
    assert_eq!(json["inventory"]["counts"]["raw_dir_count"], 3);
    assert_eq!(json["inventory"]["counts"]["effective_dir_count"], 1);
    assert_eq!(
        json["inventory"]["omitted_no_file_dirs"],
        serde_json::json!(["empty1", "empty2"])
    );
}

#[test]
fn explain_directory_with_global_deny_policy_only_supports_text_and_json() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[structure]
deny_dirs = ["tmp"]
"#,
    );
    fixture.create_dir("src");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Global [structure] allow/deny policies are active",
        ))
        .stdout(predicate::str::contains("No structure rules configured.").not());

    let json_out = sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&json_out).unwrap();
    assert_eq!(json["path"], "src");
    assert_eq!(json["configured"], false);
    assert_eq!(json["global_policies_active"], true);
}

#[test]
fn explain_directory_with_structure_rules() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_STRUCTURE_RULES);
    fixture.create_dir("src/generated");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/generated"])
        .assert()
        .success()
        .stdout(predicate::str::contains("max_files"))
        .stdout(predicate::str::contains("100")); // From rule for src/generated
}

#[test]
fn explain_directory_with_unlimited_setting() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_STRUCTURE_RULES);
    fixture.create_dir("src/generated");

    // The config has max_dirs = -1 for src/generated (unlimited)
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/generated"])
        .assert()
        .success()
        .stdout(predicate::str::contains("-1").or(predicate::str::contains("unlimited")));
}

#[test]
fn explain_counts_match_check_when_gitignore_excludes_children() {
    // Regression lock: explain's inventory must come from the same
    // config-driven scan check counts, not from the raw on-disk listing.
    // 12 files on disk, 5 gitignored: check counts 7 against max_files = 10.
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = true

[structure]
max_files = 10
"#,
    );
    fixture.create_file(".gitignore", "*.log\n");
    for i in 0..7 {
        fixture.create_rust_file(&format!("pkg/f{i}.rs"), 1);
    }
    for i in 0..5 {
        fixture.create_file(&format!("pkg/tmp{i}.log"), "x\n");
    }

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", ".", "--no-sloc-cache", "--quiet"])
        .assert()
        .success();

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "pkg"])
        .assert()
        .success()
        .stdout(predicate::str::contains("files=7 raw -> 7 effective"))
        .stdout(predicate::str::contains("check-time CLI flags"));
}

#[test]
fn explain_labels_directory_pruned_by_scanner_exclude() {
    // check never evaluates a scanner-excluded directory; explain must say
    // so rather than reporting counts check would never enforce.
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = ["vendor/**"]

[structure]
max_files = 10
"#,
    );
    fixture.create_rust_file("vendor/lib.rs", 1);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "vendor"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "the configured scan excludes this directory",
        ))
        .stdout(predicate::str::contains("raw ->").not());
}

#[test]
fn explain_directory_shows_count_exclude_provenance_and_counts() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[structure]
max_files = 10
count_exclude = ["*.md"]

[[structure.rules]]
scope = "src/**"
count_exclude = ["*.gen"]
"#,
    );
    fixture.create_rust_file("src/api/main.rs", 5);
    fixture.create_file("src/api/README.md", "# doc\n");
    fixture.create_file("src/api/schema.gen", "generated\n");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/api"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Counts:  files=3 raw -> 1 effective",
        ))
        .stdout(predicate::str::contains(
            "\"*.md\" (from [structure]) -> excluded: README.md",
        ))
        .stdout(predicate::str::contains(
            "\"*.gen\" (from structure.rules[0] \"src/**\") -> excluded: schema.gen",
        ));
}

// =============================================================================
// Custom Config Path Tests
// =============================================================================

#[test]
fn explain_with_custom_config() {
    let fixture = TestFixture::new();
    fixture.create_file(
        "custom.toml",
        r#"
version = "2"

[scanner]
gitignore = false

[content]
extensions = ["rs"]
max_lines = 999

[structure]
max_files = 10
max_dirs = 5
"#,
    );
    fixture.create_rust_file("src/main.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs", "--config", "custom.toml"])
        .assert()
        .success()
        .stdout(predicate::str::contains("999"));
}

// =============================================================================
// Edge Cases
// =============================================================================

#[test]
fn explain_nonexistent_file_returns_error() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);

    // Explain requires the path to exist
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/future_file.rs"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("not found").or(predicate::str::contains("Path")));
}

#[test]
fn explain_file_outside_extensions_filter() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_file("src/config.yaml", "key: value\n");

    // YAML is not in extensions, should still explain what would apply
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/config.yaml"])
        .assert()
        .success();
}

#[test]
fn explain_deep_nested_path() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    fixture.create_rust_file("src/deep/nested/path/to/file.rs", 10);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/deep/nested/path/to/file.rs"])
        .assert()
        .success()
        .stdout(predicate::str::contains("max_lines"));
}

// =============================================================================
// No Config Mode Tests
// =============================================================================

#[test]
fn explain_no_config_uses_defaults() {
    let fixture = TestFixture::new();
    fixture.create_rust_file("src/main.rs", 50);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["explain", "src/main.rs", "--no-config"])
        .assert()
        .success()
        .stdout(predicate::str::contains("max_lines"));
}

#[test]
fn explain_directory_with_subdirectory_config_and_parent_target_succeeds() {
    let fixture = TestFixture::new();
    fixture.create_file(
        "configs/sloc-guard.toml",
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[structure]
max_dirs = 5
count_exclude = ["configs"]
"#,
    );
    fixture.create_rust_file("src/main.rs", 5);
    std::fs::create_dir(fixture.path().join("empty_dir")).unwrap();

    let output = sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "explain",
            ".",
            "-c",
            "configs/sloc-guard.toml",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let parsed: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(parsed["inventory"]["basis"], "configured_scan");
    assert_eq!(parsed["inventory"]["counts"]["raw_dir_count"], 3);
    assert_eq!(parsed["inventory"]["counts"]["effective_dir_count"], 1);
    assert_eq!(
        parsed["inventory"]["omitted_no_file_dirs"],
        serde_json::json!(["empty_dir"])
    );
    assert_eq!(
        parsed["count_exclude"][0]["hits"]["dirs"],
        serde_json::json!(["configs"])
    );

    // Also verify `sloc-guard explain ..` from a repo root with `.sloc-guard.toml`.
    let workspace = TestFixture::new();
    workspace.create_file(
        "myrepo/.sloc-guard.toml",
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[structure]
max_dirs = 5
"#,
    );
    workspace.create_rust_file("myrepo/src/lib.rs", 5);
    workspace.create_rust_file("other/mod.rs", 5);

    let parent_output = sloc_guard!()
        .current_dir(workspace.path().join("myrepo"))
        .args(["explain", "..", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let parent_parsed: serde_json::Value = serde_json::from_slice(&parent_output).unwrap();
    assert_eq!(parent_parsed["inventory"]["basis"], "configured_scan");
    assert_eq!(parent_parsed["inventory"]["counts"]["raw_dir_count"], 2);
    assert_eq!(
        parent_parsed["inventory"]["counts"]["effective_dir_count"],
        2
    );
}
