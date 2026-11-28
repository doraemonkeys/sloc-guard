use std::path::Path;

use crate::cli::{Cli, ConfigAction, ConfigOutputFormat};
#[cfg(test)]
use crate::config::validate_config_semantics;
use crate::config::{Config, FetchPolicy};
use crate::{EXIT_CONFIG_ERROR, EXIT_SUCCESS, Result, SlocGuardError};

use super::config_notice::{print_config_notice, print_preset_notice};
use super::context::color_choice_to_mode;

#[must_use]
pub fn run_config(args: &crate::cli::ConfigArgs, cli: &Cli) -> i32 {
    match &args.action {
        ConfigAction::Validate { config } => run_config_validate(config),
        ConfigAction::Show { config, format } => run_config_show(config.as_deref(), *format, cli),
    }
}

fn run_config_validate(config_path: &Path) -> i32 {
    match run_config_validate_impl(config_path) {
        Ok(()) => {
            println!("Configuration is valid: {}", config_path.display());
            EXIT_SUCCESS
        }
        Err(e) => {
            crate::output::print_error_full(
                e.error_type(),
                &e.message(),
                e.detail().as_deref(),
                None,
            );
            EXIT_CONFIG_ERROR
        }
    }
}

/// Validates a configuration file.
///
/// Delegates to the full loader: per-source schema checks report syntax and
/// unknown-field errors with origin and line/column, and the extends chain
/// plus semantics are validated on the merged result.
///
/// # Errors
/// Returns an error if the file doesn't exist, contains invalid TOML,
/// extends resolution fails, or has semantic errors.
pub(crate) fn run_config_validate_impl(config_path: &Path) -> Result<()> {
    if !config_path.exists() {
        return Err(SlocGuardError::Config(format!(
            "Configuration file not found: {}",
            config_path.display()
        )));
    }

    super::context::load_config(Some(config_path), false, false, FetchPolicy::Normal)?;

    Ok(())
}

fn run_config_show(config_path: Option<&Path>, format: ConfigOutputFormat, cli: &Cli) -> i32 {
    match run_config_show_impl(config_path, format, cli) {
        Ok(output) => {
            print!("{output}");
            EXIT_SUCCESS
        }
        Err(e) => {
            crate::output::print_error_full(
                e.error_type(),
                &e.message(),
                e.detail().as_deref(),
                None,
            );
            EXIT_CONFIG_ERROR
        }
    }
}

/// Shows the effective configuration.
///
/// # Errors
/// Returns an error if the configuration file cannot be loaded or serialization fails.
pub(crate) fn run_config_show_impl(
    config_path: Option<&Path>,
    format: ConfigOutputFormat,
    cli: &Cli,
) -> Result<String> {
    let load_result = load_config(config_path, cli)?;
    let human_text = format == ConfigOutputFormat::Text;
    let color_mode = color_choice_to_mode(cli.color);
    print_config_notice(
        &load_result.origin,
        cli.quiet,
        cli.verbose,
        human_text,
        color_mode,
    );
    if let Some(ref preset_name) = load_result.preset_used {
        print_preset_notice(preset_name, cli.quiet, cli.verbose, human_text, color_mode);
    }
    let config = load_result.config;

    match format {
        ConfigOutputFormat::Json => {
            let json = serde_json::to_string_pretty(&config)?;
            Ok(format!("{json}\n"))
        }
        ConfigOutputFormat::Text => Ok(format_config_text(&config)),
    }
}

fn load_config(config_path: Option<&Path>, cli: &Cli) -> Result<crate::config::LocatedLoadResult> {
    super::context::load_config(
        config_path,
        cli.no_config,
        cli.no_extends,
        FetchPolicy::from_cli(cli.extends_policy),
    )
}

#[must_use]
pub(crate) fn format_config_text(config: &Config) -> String {
    use std::fmt::Write;

    let mut output = String::new();

    output.push_str("=== Effective Configuration ===\n\n");

    // Scanner section
    output.push_str("[scanner]\n");
    let _ = writeln!(output, "  gitignore = {}", config.scanner.gitignore);
    if !config.scanner.exclude.is_empty() {
        let _ = writeln!(output, "  exclude = {:?}", config.scanner.exclude);
    }

    // Content section
    output.push_str("\n[content]\n");
    let _ = writeln!(output, "  max_lines = {}", config.content.max_lines);
    let _ = writeln!(output, "  extensions = {:?}", config.content.extensions);
    let _ = writeln!(output, "  skip_comments = {}", config.content.skip_comments);
    let _ = writeln!(output, "  skip_blank = {}", config.content.skip_blank);
    let _ = writeln!(
        output,
        "  warn_threshold = {}",
        config.content.warn_threshold
    );
    if let Some(warn_at) = config.content.warn_at {
        let _ = writeln!(output, "  warn_at = {warn_at}");
    }
    if !config.content.exclude.is_empty() {
        let _ = writeln!(output, "  exclude = {:?}", config.content.exclude);
    }

    // Content rules
    if !config.content.rules.is_empty() {
        output.push('\n');
        for (i, rule) in config.content.rules.iter().enumerate() {
            let _ = writeln!(output, "[[content.rules]]  # rule {i}");
            let _ = writeln!(output, "  pattern = \"{}\"", rule.pattern);
            let _ = writeln!(output, "  max_lines = {}", rule.max_lines);
            if let Some(warn_threshold) = rule.warn_threshold {
                let _ = writeln!(output, "  warn_threshold = {warn_threshold}");
            }
            if let Some(warn_at) = rule.warn_at {
                let _ = writeln!(output, "  warn_at = {warn_at}");
            }
            if let Some(skip_comments) = rule.skip_comments {
                let _ = writeln!(output, "  skip_comments = {skip_comments}");
            }
            if let Some(skip_blank) = rule.skip_blank {
                let _ = writeln!(output, "  skip_blank = {skip_blank}");
            }
            if let Some(reason) = &rule.reason {
                let _ = writeln!(output, "  reason = \"{reason}\"");
            }
            if let Some(expires) = &rule.expires {
                let _ = writeln!(output, "  expires = \"{expires}\"");
            }
        }
    }

    // Structure section (if configured)
    format_structure_config_text(&config.structure, &mut output);

    // SARIF section (severity floor for Code Scanning output)
    output.push_str("\n[sarif]\n");
    let _ = writeln!(
        output,
        "  min_level = \"{}\"",
        config.sarif.min_level.as_str()
    );

    // Stats section (if configured)
    let report = &config.stats.report;
    if !report.exclude.is_empty()
        || report.top_count.is_some()
        || report.breakdown_by.is_some()
        || report.trend_since.is_some()
    {
        output.push_str("\n[stats.report]\n");
        if !report.exclude.is_empty() {
            let _ = writeln!(output, "  exclude = {:?}", report.exclude);
        }
        if let Some(top_count) = report.top_count {
            let _ = writeln!(output, "  top_count = {top_count}");
        }
        if let Some(breakdown_by) = &report.breakdown_by {
            let _ = writeln!(output, "  breakdown_by = \"{breakdown_by}\"");
        }
        if let Some(trend_since) = &report.trend_since {
            let _ = writeln!(output, "  trend_since = \"{trend_since}\"");
        }
    }

    // Check section (if non-default)
    if config.check.warnings_as_errors || config.check.fail_fast {
        output.push_str("\n[check]\n");
        if config.check.warnings_as_errors {
            let _ = writeln!(output, "  warnings_as_errors = true");
        }
        if config.check.fail_fast {
            let _ = writeln!(output, "  fail_fast = true");
        }
    }

    output
}

fn push_opt_display<T: std::fmt::Display>(output: &mut String, name: &str, value: Option<T>) {
    use std::fmt::Write;
    if let Some(v) = value {
        let _ = writeln!(output, "  {name} = {v}");
    }
}

fn push_non_empty_list(output: &mut String, name: &str, values: &[String]) {
    use std::fmt::Write;
    if !values.is_empty() {
        let _ = writeln!(output, "  {name} = {values:?}");
    }
}

fn format_structure_config_text(structure: &crate::config::StructureConfig, output: &mut String) {
    use std::fmt::Write;

    if !structure.is_enabled() {
        return;
    }

    output.push_str("\n[structure]\n");
    push_opt_display(output, "max_files", structure.max_files);
    push_opt_display(output, "max_dirs", structure.max_dirs);
    push_opt_display(output, "max_depth", structure.max_depth);
    push_opt_display(output, "warn_threshold", structure.warn_threshold);
    push_opt_display(output, "warn_files_at", structure.warn_files_at);
    push_opt_display(output, "warn_dirs_at", structure.warn_dirs_at);
    push_opt_display(
        output,
        "warn_files_threshold",
        structure.warn_files_threshold,
    );
    push_opt_display(output, "warn_dirs_threshold", structure.warn_dirs_threshold);
    let _ = writeln!(
        output,
        "  ignore_empty_dirs = {}",
        structure.ignore_empty_dirs
    );
    push_non_empty_list(output, "count_exclude", &structure.count_exclude);
    push_non_empty_list(output, "allow_extensions", &structure.allow_extensions);
    push_non_empty_list(output, "allow_files", &structure.allow_files);
    push_non_empty_list(output, "allow_dirs", &structure.allow_dirs);
    push_non_empty_list(output, "deny_extensions", &structure.deny_extensions);
    push_non_empty_list(output, "deny_patterns", &structure.deny_patterns);
    push_non_empty_list(output, "deny_files", &structure.deny_files);
    push_non_empty_list(output, "deny_dirs", &structure.deny_dirs);

    if !structure.rules.is_empty() {
        output.push('\n');
        for (i, rule) in structure.rules.iter().enumerate() {
            format_structure_rule_text(i, rule, output);
        }
    }
}

fn format_structure_rule_text(
    index: usize,
    rule: &crate::config::StructureRule,
    output: &mut String,
) {
    use std::fmt::Write;

    let _ = writeln!(output, "[[structure.rules]]  # rule {index}");
    let _ = writeln!(output, "  scope = \"{}\"", rule.scope);
    push_opt_display(output, "max_files", rule.max_files);
    push_opt_display(output, "max_dirs", rule.max_dirs);
    push_opt_display(output, "max_depth", rule.max_depth);
    if rule.relative_depth {
        output.push_str("  relative_depth = true\n");
    }
    push_opt_display(output, "warn_threshold", rule.warn_threshold);
    push_opt_display(output, "warn_files_at", rule.warn_files_at);
    push_opt_display(output, "warn_dirs_at", rule.warn_dirs_at);
    push_opt_display(output, "warn_files_threshold", rule.warn_files_threshold);
    push_opt_display(output, "warn_dirs_threshold", rule.warn_dirs_threshold);
    push_non_empty_list(output, "count_exclude", &rule.count_exclude);
    push_non_empty_list(output, "allow_extensions", &rule.allow_extensions);
    push_non_empty_list(output, "allow_patterns", &rule.allow_patterns);
    push_non_empty_list(output, "allow_files", &rule.allow_files);
    push_non_empty_list(output, "allow_dirs", &rule.allow_dirs);
    push_non_empty_list(output, "deny_extensions", &rule.deny_extensions);
    push_non_empty_list(output, "deny_patterns", &rule.deny_patterns);
    push_non_empty_list(output, "deny_files", &rule.deny_files);
    push_non_empty_list(output, "deny_dirs", &rule.deny_dirs);
    if let Some(pattern) = &rule.file_naming_pattern {
        let _ = writeln!(output, "  file_naming_pattern = \"{pattern}\"");
    }
    if !rule.siblings.is_empty() {
        let _ = writeln!(output, "  siblings = {} rule(s)", rule.siblings.len());
    }
    if let Some(reason) = &rule.reason {
        let _ = writeln!(output, "  reason = \"{reason}\"");
    }
    if let Some(expires) = &rule.expires {
        let _ = writeln!(output, "  expires = \"{expires}\"");
    }
}

#[cfg(test)]
#[path = "config_tests/mod.rs"]
mod tests;
