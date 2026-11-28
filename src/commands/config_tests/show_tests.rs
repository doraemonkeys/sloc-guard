//! Tests for config show command and `format_config_text`.

use std::path::PathBuf;

use tempfile::TempDir;

use crate::cli::{Cli, ColorChoice, Commands, ConfigOutputFormat, ExtendsPolicy, InitArgs};
use crate::config::{Config, ContentRule};

use super::super::*;

fn make_cli() -> Cli {
    Cli {
        command: Commands::Init(InitArgs {
            output: PathBuf::from(".sloc-guard.toml"),
            force: false,
            detect: false,
        }),
        verbose: 0,
        quiet: false,
        color: ColorChoice::Never,
        no_config: false,
        no_extends: false,
        extends_policy: ExtendsPolicy::Normal,
    }
}

#[test]
fn config_show_default_returns_text() {
    let temp_dir = TempDir::new().unwrap();
    let config_path = temp_dir.path().join("test.toml");
    std::fs::write(&config_path, "# empty config uses defaults\n").unwrap();

    let cli = make_cli();
    let result = run_config_show_impl(Some(&config_path), ConfigOutputFormat::Text, &cli);
    assert!(result.is_ok());
    let output = result.unwrap();
    assert!(output.contains("Effective Configuration"));
    assert!(output.contains("[scanner]"));
    assert!(output.contains("[content]"));
    assert!(output.contains("max_lines = 600"));
}

#[test]
fn config_show_json_format() {
    let temp_dir = TempDir::new().unwrap();
    let config_path = temp_dir.path().join("test.toml");
    std::fs::write(&config_path, "# empty config uses defaults\n").unwrap();

    let cli = make_cli();
    let result = run_config_show_impl(Some(&config_path), ConfigOutputFormat::Json, &cli);
    assert!(result.is_ok());
    let output = result.unwrap();
    // V2 schema has scanner, content, structure sections
    assert!(output.contains("\"scanner\""));
    assert!(output.contains("\"content\""));
    assert!(output.contains("\"max_lines\""));
}

#[test]
fn config_show_from_file() {
    let temp_dir = TempDir::new().unwrap();
    let config_path = temp_dir.path().join("test.toml");
    let content = r#"
version = "2"

[content]
max_lines = 300

[scanner]
exclude = ["**/vendor/**"]
"#;
    std::fs::write(&config_path, content).unwrap();

    let cli = make_cli();
    let result = run_config_show_impl(Some(&config_path), ConfigOutputFormat::Text, &cli);
    assert!(result.is_ok());
    let output = result.unwrap();
    assert!(output.contains("max_lines = 300"));
    assert!(output.contains("vendor"));
}

#[test]
fn config_show_nonexistent_file_returns_error() {
    let path = std::path::Path::new("nonexistent_config.toml");
    let cli = make_cli();
    let result = run_config_show_impl(Some(path), ConfigOutputFormat::Text, &cli);
    assert!(result.is_err());
}

#[test]
fn format_config_text_includes_all_sections() {
    let mut config = Config::default();
    config.content.rules.push(ContentRule {
        pattern: "**/*.rs".to_string(),
        max_lines: 300,
        warn_threshold: Some(0.85),
        warn_at: None,
        skip_comments: Some(true),
        skip_blank: None,
        reason: Some("Rust files".to_string()),
        expires: None,
    });
    config.scanner.exclude = vec!["**/target/**".to_string()];

    let output = format_config_text(&config);

    assert!(output.contains("[scanner]"));
    assert!(output.contains("[content]"));
    assert!(output.contains("[[content.rules]]"));
    assert!(output.contains("**/*.rs"));
    assert!(output.contains("Rust files"));
}

#[test]
fn format_config_text_shows_sarif_default_floor() {
    // The effective SARIF floor governs what reaches GitHub's Security tab, so
    // `config show` must surface it. Default is the error floor.
    let config = Config::default();
    let output = format_config_text(&config);
    assert!(output.contains("[sarif]"));
    assert!(output.contains("min_level = \"error\""));
}

#[test]
fn format_config_text_shows_sarif_opted_in_floor() {
    use crate::output::SarifLevel;
    let mut config = Config::default();
    config.sarif.min_level = SarifLevel::Warning;
    let output = format_config_text(&config);
    assert!(output.contains("min_level = \"warning\""));
}

#[test]
fn format_config_text_shows_check_section() {
    let mut config = Config::default();
    config.check.warnings_as_errors = true;
    config.check.fail_fast = true;

    let output = format_config_text(&config);
    assert!(output.contains("[check]"));
    assert!(output.contains("warnings_as_errors = true"));
    assert!(output.contains("fail_fast = true"));
}

#[test]
fn format_config_text_hides_default_check_section() {
    let config = Config::default();
    let output = format_config_text(&config);
    // Default check section (all false) should not be shown
    assert!(!output.contains("[check]"));
}

#[test]
fn format_config_text_shows_stats_report() {
    let mut config = Config::default();
    config.stats.report.top_count = Some(20);
    config.stats.report.breakdown_by = Some("dir".to_string());
    config.stats.report.exclude = vec!["trend".to_string()];
    config.stats.report.trend_since = Some("7d".to_string());

    let output = format_config_text(&config);
    assert!(output.contains("[stats.report]"));
    assert!(output.contains("top_count = 20"));
    assert!(output.contains("breakdown_by = \"dir\""));
    assert!(output.contains("trend"));
    assert!(output.contains("trend_since = \"7d\""));
}

#[test]
fn format_config_text_omits_empty_stats_report() {
    let config = Config::default();

    let output = format_config_text(&config);
    // Default config has no stats.report settings, so section should be omitted
    assert!(!output.contains("[stats.report]"));
}

#[test]
fn format_config_text_shows_ignore_empty_dirs_when_structure_enabled() {
    let mut config = Config::default();
    assert!(config.structure.ignore_empty_dirs);
    assert!(!format_config_text(&config).contains("[structure]"));

    // Setting ignore_empty_dirs alone does not enable structure checking, so the section stays hidden.
    config.structure.ignore_empty_dirs = false;
    assert!(!config.structure.is_enabled());
    assert!(!format_config_text(&config).contains("[structure]"));

    // Once structure checking is enabled, ignore_empty_dirs is surfaced explicitly in both states.
    config.structure.ignore_empty_dirs = true;
    config.structure.max_files = Some(20);
    config.structure.max_dirs = Some(10);
    config.structure.max_depth = Some(4);
    config.structure.warn_threshold = Some(0.8);
    let enabled_default = format_config_text(&config);
    assert!(enabled_default.contains("[structure]"));
    assert!(enabled_default.contains("max_files = 20"));
    assert!(enabled_default.contains("max_dirs = 10"));
    assert!(enabled_default.contains("max_depth = 4"));
    assert!(enabled_default.contains("warn_threshold = 0.8"));
    assert!(enabled_default.contains("ignore_empty_dirs = true"));

    config.structure.ignore_empty_dirs = false;
    let enabled_false = format_config_text(&config);
    assert!(enabled_false.contains("ignore_empty_dirs = false"));

    // Deny-only structure config also counts as enabled and surfaces both policy and ignore_empty_dirs.
    let mut deny_only = Config::default();
    deny_only.structure.deny_dirs = vec!["tmp".to_string()];
    let deny_output = format_config_text(&deny_only);
    assert!(deny_output.contains("[structure]"));
    assert!(deny_output.contains("ignore_empty_dirs = true"));
    assert!(deny_output.contains("deny_dirs = [\"tmp\"]"));
}

#[test]
fn format_config_text_renders_all_structure_fields_and_rules() {
    use crate::config::{SiblingRequire, SiblingRule, SiblingSeverity, StructureRule};

    let mut config = Config::default();
    config.structure.max_files = Some(20);
    config.structure.warn_files_at = Some(15);
    config.structure.warn_dirs_at = Some(8);
    config.structure.warn_files_threshold = Some(0.75);
    config.structure.warn_dirs_threshold = Some(0.8);
    config.structure.count_exclude = vec!["*.md".to_string()];
    config.structure.allow_extensions = vec![".rs".to_string()];
    config.structure.allow_files = vec!["Cargo.toml".to_string()];
    config.structure.allow_dirs = vec!["src".to_string()];
    config.structure.deny_extensions = vec![".exe".to_string()];
    config.structure.deny_patterns = vec!["**/tmp/".to_string()];
    config.structure.deny_files = vec!["*.bak".to_string()];
    config.structure.deny_dirs = vec!["scratch".to_string()];
    config.structure.rules.push(StructureRule {
        scope: "src/**".to_string(),
        max_files: Some(30),
        max_dirs: Some(10),
        max_depth: Some(4),
        relative_depth: true,
        warn_threshold: Some(0.85),
        warn_files_at: Some(25),
        warn_dirs_at: Some(8),
        warn_files_threshold: Some(0.8),
        warn_dirs_threshold: Some(0.7),
        count_exclude: vec!["*_tests.rs".to_string()],
        allow_extensions: vec![".rs".to_string()],
        allow_patterns: vec!["*.rs".to_string()],
        allow_files: vec!["mod.rs".to_string()],
        allow_dirs: vec!["api".to_string()],
        deny_extensions: vec![".dll".to_string()],
        deny_patterns: vec!["*.tmp".to_string()],
        deny_files: vec!["utils.rs".to_string()],
        deny_dirs: vec!["tests".to_string()],
        file_naming_pattern: Some("^[a-z_]+\\.rs$".to_string()),
        siblings: vec![SiblingRule::Directed {
            match_pattern: "*.tsx".to_string(),
            require: SiblingRequire::Single("{stem}.test.tsx".to_string()),
            severity: SiblingSeverity::Error,
        }],
        reason: Some("Keep modules tidy".to_string()),
        expires: Some("2027-01-01".to_string()),
    });

    let output = format_config_text(&config);
    for expected in [
        "[structure]",
        "warn_files_at = 15",
        "warn_dirs_at = 8",
        "warn_files_threshold = 0.75",
        "warn_dirs_threshold = 0.8",
        "count_exclude = [\"*.md\"]",
        "allow_extensions = [\".rs\"]",
        "allow_files = [\"Cargo.toml\"]",
        "allow_dirs = [\"src\"]",
        "deny_extensions = [\".exe\"]",
        "deny_patterns = [\"**/tmp/\"]",
        "deny_files = [\"*.bak\"]",
        "deny_dirs = [\"scratch\"]",
        "[[structure.rules]]  # rule 0",
        "scope = \"src/**\"",
        "relative_depth = true",
        "count_exclude = [\"*_tests.rs\"]",
        "allow_patterns = [\"*.rs\"]",
        "deny_files = [\"utils.rs\"]",
        "deny_dirs = [\"tests\"]",
        "file_naming_pattern = \"^[a-z_]+\\.rs$\"",
        "siblings = 1 rule(s)",
        "reason = \"Keep modules tidy\"",
        "expires = \"2027-01-01\"",
    ] {
        assert!(
            output.contains(expected),
            "expected `{expected}` in config show output:\n{output}"
        );
    }
}
