//! Content rules, structure checks, and path normalization tests.

use crate::common::{BASIC_CONFIG_V2, CONFIG_WITH_RULES, STRICT_CONFIG_V2, TestFixture};
use crate::sloc_guard;
use predicates::prelude::*;

// =============================================================================
// Content Rules Tests
// =============================================================================

#[test]
fn check_content_rules_apply_pattern_limits() {
    let fixture = TestFixture::new();
    fixture.create_config(CONFIG_WITH_RULES);
    // Test file uses higher limit (500 lines) - should pass
    fixture.create_rust_file("tests/test_main.rs", 150);

    // Only check tests directory which has higher limit
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", "--include", "tests"])
        .assert()
        .success();

    // Test file exceeding test rule limit should fail
    fixture.create_rust_file("tests/test_large.rs", 600);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", "--include", "tests"])
        .assert()
        .code(1);
}

// =============================================================================
// Structure Check Tests
// =============================================================================

#[test]
fn check_structure_max_files_violation() {
    let fixture = TestFixture::new();
    fixture.create_config(STRICT_CONFIG_V2); // max_files = 2
    fixture.create_rust_file("src/file1.rs", 5);
    fixture.create_rust_file("src/file2.rs", 5);
    fixture.create_rust_file("src/file3.rs", 5); // Exceeds limit

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "--quiet"])
        .assert()
        .code(1);
}

#[test]
fn check_structure_max_dirs_violation() {
    let fixture = TestFixture::new();
    fixture.create_config(STRICT_CONFIG_V2); // max_dirs = 1
    fixture.create_rust_file("src/sub1/a.rs", 1);
    fixture.create_rust_file("src/sub2/b.rs", 1); // Exceeds limit
    fixture.create_rust_file("src/main.rs", 5);

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "--quiet"])
        .assert()
        .code(1);
}

#[test]
fn check_structure_ignores_empty_and_effectively_empty_directories_for_limits() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = true
exclude = [".git/**"]

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_dirs = 1
max_depth = 2
"#,
    );
    fixture.create_file(".gitignore", "*.log\n");
    fixture.create_rust_file("src/main.rs", 5);
    fixture.create_rust_file("src/valid/mod.rs", 5);
    // Physical empty & deeply nested empty dirs should not trigger max_dirs or max_depth
    fixture.create_dir("src/leftover");
    fixture.create_dir("src/empty_chain/a/b/c");
    // Directory containing only gitignored files has no visible files and is also omitted from limits
    fixture.create_file("src/logs/debug.log", "ignored\n");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "--quiet"])
        .assert()
        .success();
}

#[test]
fn check_structure_still_rejects_empty_and_excluded_only_forbidden_directories() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = true
exclude = []

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_dirs = 1
deny_dirs = ["forbidden", "logs"]
"#,
    );
    fixture.create_file(".gitignore", "*.log\n");
    fixture.create_rust_file("src/valid/a.rs", 1);
    fixture.create_dir("src/forbidden");
    // `logs` itself is not gitignored (only `*.log` is), so deny_dirs still rejects it.
    fixture.create_file("src/logs/debug.log", "ignored\n");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("forbidden"))
        .stdout(predicate::str::contains("logs"));
}

#[test]
fn check_structure_retains_directory_with_gitkeep() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_dirs = 1
count_exclude = [".gitkeep"]
"#,
    );
    fixture.create_rust_file("src/sub1/a.rs", 1);
    fixture.create_file("src/sub2/.gitkeep", "");

    // sub2 contains a visible .gitkeep file, so it still counts toward src's max_dirs = 1
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "--quiet"])
        .assert()
        .code(1);
}

#[test]
fn check_all_empty_dirs_emits_zero_active_notice_in_text_mode_only() {
    let fixture = TestFixture::new();
    fixture.create_dir("tmp/a");
    fixture.create_dir("tmp/b");
    fixture.create_dir("tmp/c/d/e");

    // Empty directories do not count toward --max-dirs or --max-depth; when the entire
    // scanned target has zero visible files, text mode emits a concise stderr notice
    // so users do not wonder whether the limit flags took effect.
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "tmp",
            "--no-config",
            "--no-sloc-cache",
            "--max-dirs",
            "2",
            "--max-depth",
            "1",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "No visible files found; skipped 6 directory paths for directory limits.",
        ))
        .stderr(predicate::str::contains("Add .gitkeep"));

    // Machine-readable formats stay silent on stderr without -v.
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "tmp",
            "--no-config",
            "--no-sloc-cache",
            "--max-dirs",
            "2",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("No visible files").not());

    // Passing -v surfaces the notice even in JSON format without polluting stdout.
    let json_verbose = sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "tmp",
            "--no-config",
            "--no-sloc-cache",
            "--max-dirs",
            "2",
            "--format",
            "json",
            "-v",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    let _: serde_json::Value = serde_json::from_slice(&json_verbose.stdout).unwrap();
    assert!(
        String::from_utf8_lossy(&json_verbose.stderr)
            .contains("No visible files found; skipped 6 directory paths for directory limits.")
    );

    // --quiet suppresses notices even with -v.
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "tmp",
            "--no-config",
            "--no-sloc-cache",
            "--max-dirs",
            "2",
            "-v",
            "--quiet",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("skipped").not());

    // A single childless empty directory under `--max-dirs` only (no `--max-depth`)
    // has 0 subdirectories anyway, so no misleading "skipped" notice is emitted.
    fixture.create_dir("lone_empty");
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "lone_empty",
            "--no-config",
            "--no-sloc-cache",
            "--max-dirs",
            "2",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("No visible files").not());
}

#[test]
fn check_populated_repo_stays_quiet_by_default_and_reports_omitted_dirs_under_verbose() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = true
exclude = []

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_dirs = 5
"#,
    );
    fixture.create_file(".gitignore", "*.log\n");
    fixture.create_rust_file("src/main.rs", 1);
    fixture.create_dir("src/empty_one");

    // Normal run on a populated repository emits zero stderr noise.
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Skipped").not())
        .stderr(predicate::str::contains("no visible files").not());

    // Verbose run surfaces singular count accurately.
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "-v"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Skipped 1 directory path with no visible files for directory limits.",
        ));

    fixture.create_dir("src/empty_two");
    fixture.create_file("src/logs/debug.log", "ignored\n");

    // Verbose run surfaces plural count accurately (including gitignored-only dirs).
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "-v"])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Skipped 3 directory paths with no visible files for directory limits.",
        ));

    // Configs without applicable finite max_dirs/max_depth (file-only, max_files-only,
    // unlimited, deny_dirs-only, or rule-scoped unlimited override) emit no notice under -v.
    for toml in [
        "version = \"2\"\n[structure]\ndeny_extensions = [\".exe\"]\n",
        "version = \"2\"\n[structure]\nmax_files = 10\n",
        "version = \"2\"\n[structure]\nmax_dirs = -1\ndeny_extensions = [\".exe\"]\n",
        "version = \"2\"\n[structure]\ndeny_dirs = [\"other\"]\n",
        "version = \"2\"\n[structure]\nmax_dirs = 5\n[[structure.rules]]\nscope = \"src/\"\nmax_dirs = -1\n",
    ] {
        fixture.create_config(toml);
        sloc_guard!()
            .current_dir(fixture.path())
            .args(["check", "src", "--no-sloc-cache", "-v"])
            .assert()
            .success()
            .stderr(predicate::str::contains("no visible files").not());
    }
}

#[test]
fn check_count_exclude_path_qualified_pattern_applies_through_real_scan() {
    // Drives a path-qualified count_exclude pattern through the production
    // scan -> into_rebased_structure -> check pipeline: the pattern must exempt
    // src/x.gen from the quota while an identical file outside the anchored
    // path keeps counting (no basename fallback for qualified patterns).
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_files = 1
count_exclude = ["src/*.gen"]
"#,
    );
    fixture.create_rust_file("src/a.rs", 1);
    fixture.create_file("src/x.gen", "generated\n");
    fixture.create_rust_file("other/b.rs", 1);
    fixture.create_file("other/y.gen", "generated\n");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "--quiet"])
        .assert()
        .success();

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "other", "--no-sloc-cache", "--quiet"])
        .assert()
        .code(1);
}

#[test]
fn check_count_exclude_root_anchor_survives_nested_invocation() {
    // Root-anchored count_exclude patterns match configuration-root-relative
    // keys. Running check from a subdirectory forces the scan's physical
    // paths through into_rebased_structure: a rebase regression would leave
    // "../"-style keys, silently disable "./a.gen", and fail this check.
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_files = 2
count_exclude = ["./a.gen"]
"#,
    );
    // Config root holds 3 files (.sloc-guard.toml, a.gen, a.rs); the
    // root-anchored exclusion brings the effective count to the limit of 2.
    fixture.create_file("a.gen", "generated\n");
    fixture.create_rust_file("a.rs", 1);
    fixture.create_rust_file("sub/s.rs", 1);

    sloc_guard!()
        .current_dir(fixture.path().join("sub"))
        .args(["check", "..", "--no-sloc-cache", "--quiet"])
        .assert()
        .success();
}

#[test]
fn check_structure_cli_override() {
    let fixture = TestFixture::new();
    fixture.create_config(BASIC_CONFIG_V2);
    // Create 15 files (exceeds default max_files=10)
    for i in 0..15 {
        fixture.create_rust_file(&format!("src/file{i}.rs"), 5);
    }

    // Without override, should fail
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache", "--quiet"])
        .assert()
        .code(1);

    // With CLI override to allow more files
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "src",
            "--no-sloc-cache",
            "--quiet",
            "--max-files",
            "20",
        ])
        .assert()
        .success();
}

#[test]
fn check_structure_allowlist_violation() {
    let fixture = TestFixture::new();
    // Config with allowlist rule: only .rs files allowed in src
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
max_lines = 100
extensions = ["rs"]

[[structure.rules]]
scope = "**/src"
allow_extensions = [".rs"]
"#,
    );
    fixture.create_rust_file("src/main.rs", 5);
    // Create a disallowed file
    fixture.create_file("src/config.json", "{}");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("disallowed file"));
}

#[test]
fn check_structure_global_allowlist_violation() {
    let fixture = TestFixture::new();
    // Global allowlist: only .rs files allowed anywhere
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
max_lines = 100
extensions = ["rs"]

[structure]
allow_extensions = [".rs"]
"#,
    );
    fixture.create_rust_file("src/main.rs", 5);
    fixture.create_file("src/config.json", "{}");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("disallowed file"));
}

#[test]
fn check_structure_global_deny_extension_violation() {
    let fixture = TestFixture::new();
    // Global denylist: deny *.json anywhere
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
max_lines = 100
extensions = ["rs"]

[structure]
deny_extensions = [".json"]
"#,
    );
    fixture.create_rust_file("src/main.rs", 5);
    fixture.create_file("src/config.json", "{}");

    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "src", "--no-sloc-cache"])
        .assert()
        .code(1)
        .stdout(predicate::str::contains("denied file"));
}

// =============================================================================
// Path Normalization Tests
// =============================================================================

/// Tests that paths with "./" prefix match the same content rules as plain paths.
#[test]
fn check_path_normalization_dot_slash_matches_rules() {
    let fixture = TestFixture::new();
    // Config with a rule that gives test files a higher limit
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 50

[[content.rules]]
pattern = "src/**/*_tests.rs"
max_lines = 200
"#,
    );
    // Create a test file with 100 lines (exceeds default 50, but under rule 200)
    fixture.create_rust_file("src/cache/cache_tests.rs", 100);

    // Check with plain path - should pass (matches rule with 200 limit)
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            "src/cache/cache_tests.rs",
        ])
        .assert()
        .success();

    // Check with "./" prefix - should also pass (same rule should apply)
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            "./src/cache/cache_tests.rs",
        ])
        .assert()
        .success();
}

/// Tests that paths with ".\" prefix (Windows style) match the same content rules.
#[test]
fn check_path_normalization_dot_backslash_matches_rules() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 50

[[content.rules]]
pattern = "tests/**"
max_lines = 300
"#,
    );
    // Create a test file with 150 lines (exceeds default 50, but under rule 300)
    fixture.create_rust_file("tests/integration.rs", 150);

    // Check with backslash path - should pass (matches rule with 300 limit)
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            ".\\tests\\integration.rs",
        ])
        .assert()
        .success();

    // Check with forward slash for comparison - should also pass
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            "tests/integration.rs",
        ])
        .assert()
        .success();
}

/// Tests that without path normalization, files would fail (proves the rule is effective).
#[test]
fn check_path_normalization_rule_is_effective() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 50

[[content.rules]]
pattern = "src/**/*_tests.rs"
max_lines = 200
"#,
    );
    // Create a non-test file with 100 lines (exceeds default 50, no matching rule)
    fixture.create_rust_file("src/cache/mod.rs", 100);

    // Non-test file should fail (no rule match, uses default 50 limit)
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", "src/cache/mod.rs"])
        .assert()
        .code(1);

    // Same with "./" prefix - should also fail
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", "./src/cache/mod.rs"])
        .assert()
        .code(1);
}

/// Tests checking from a subdirectory with relative paths.
///
/// When running from `src/cache` with path `cache_tests.rs`:
/// 1. Pattern `src/**/*_tests.rs` matches → uses 200 limit instead of 50
///
/// Verification: Creates two files with same line count (100 lines):
/// - `src/cache/cache_tests.rs` - matches rule pattern → PASS (100 < 200)
/// - `src/cache/mod.rs` - no rule match → FAIL (100 > 50 default)
#[test]
fn check_from_subdirectory_with_relative_paths() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 50

[[content.rules]]
pattern = "src/**/*_tests.rs"
max_lines = 200
"#,
    );
    fixture.create_rust_file("src/cache/cache_tests.rs", 100);
    // Also create a non-test file with same lines to prove the rule matters
    fixture.create_rust_file("src/cache/mod.rs", 100);
    let nested_cwd = fixture.path().join("src/cache");

    // Test file should pass - matches rule with 200 limit
    sloc_guard!()
        .current_dir(&nested_cwd)
        .args(["check", "--no-sloc-cache", "--quiet", "cache_tests.rs"])
        .assert()
        .success();

    // Verification: Non-test file with same lines should FAIL (default 50 limit)
    // This proves the test file passed because of the rule, not a bug
    sloc_guard!()
        .current_dir(&nested_cwd)
        .args(["check", "--no-sloc-cache", "--quiet", "mod.rs"])
        .assert()
        .code(1);

    // Also verify "./" prefix works consistently
    sloc_guard!()
        .current_dir(&nested_cwd)
        .args(["check", "--no-sloc-cache", "--quiet", "./cache_tests.rs"])
        .assert()
        .success();
}

#[test]
fn cli_exclude_from_subdirectory_remains_relative_to_invocation_cwd() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false

[content]
extensions = ["rs"]
max_lines = 5
"#,
    );
    fixture.create_rust_file("core/session/large.rs", 20);
    let nested_cwd = fixture.path().join("core");

    sloc_guard!()
        .current_dir(&nested_cwd)
        .args(["check", "--no-sloc-cache", "--quiet"])
        .assert()
        .code(1);

    sloc_guard!()
        .current_dir(nested_cwd)
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            "--exclude",
            "session/**",
        ])
        .assert()
        .success();
}

/// Tests that content.exclude patterns also respect path normalization.
#[test]
fn check_path_normalization_exclude_patterns() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 50
exclude = ["**/generated/**"]
"#,
    );
    // Create a file in excluded directory with 100 lines (would exceed limit)
    fixture.create_rust_file("src/generated/types.rs", 100);
    // Create a normal file that passes
    fixture.create_rust_file("src/main.rs", 10);

    // Excluded path with "./" prefix - should be excluded and pass
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            "./src/generated/types.rs",
        ])
        .assert()
        .success();

    // Excluded path with backslash - should also be excluded and pass
    sloc_guard!()
        .current_dir(fixture.path())
        .args([
            "check",
            "--no-sloc-cache",
            "--quiet",
            ".\\src\\generated\\types.rs",
        ])
        .assert()
        .success();
}

/// Tests checking entire directory with mixed path formats.
#[test]
fn check_directory_with_normalized_paths() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 50

[[content.rules]]
pattern = "src/**/*_tests.rs"
max_lines = 200
"#,
    );
    // Test file with 100 lines - should pass due to rule
    fixture.create_rust_file("src/cache/cache_tests.rs", 100);
    // Regular file with 30 lines - should pass due to default limit
    fixture.create_rust_file("src/lib.rs", 30);

    // Check directory with "./" prefix
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", "./src"])
        .assert()
        .success();

    // Check directory with backslash
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", ".\\src"])
        .assert()
        .success();
}

/// Tests path normalization with structure rules for directories.
/// Note: structure.rules `scope` patterns must match the directory path, not its contents.
/// Using `**/generated` to match any directory named "generated".
#[test]
fn check_structure_path_normalization() {
    let fixture = TestFixture::new();
    fixture.create_config(
        r#"
version = "2"

[scanner]
gitignore = false
exclude = []

[content]
extensions = ["rs"]
max_lines = 100

[structure]
max_files = 2
max_dirs = 1

[[structure.rules]]
scope = "**/generated"
max_files = 100
max_dirs = 10
"#,
    );
    // Create many files in generated (allowed by rule)
    for i in 0..5 {
        fixture.create_rust_file(&format!("src/generated/file{i}.rs"), 10);
    }

    // Check with "./" prefix - should use structure rule
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", "./src/generated"])
        .assert()
        .success();

    // Check with backslash - should also use structure rule
    sloc_guard!()
        .current_dir(fixture.path())
        .args(["check", "--no-sloc-cache", "--quiet", ".\\src\\generated"])
        .assert()
        .success();
}
