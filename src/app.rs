//! Command line behaviour: `build`, `check`, `list` and exit codes.
//!
//! Exit codes: `0` success; `1` build or content error; `2` usage or configuration error.

use std::io::Write;
use std::process::ExitCode;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::build::{self, BuildOptions, Mode, Options};
use crate::cli::{
    BuildArgs, CheckArgs, Cli, Command, DiagramBackend, InitArgs, ListArgs, ReportFormat, Verbosity,
};
use crate::compile;
use crate::config::{Config, DiagramBackendConfig};
use crate::discover;
use crate::error::{ConfigError, WarningCode};
use crate::linkmap::UnresolvedLink;
use crate::report::{self, Report, Stats};

/// Exit code for a successful run.
pub const EXIT_OK: u8 = 0;
/// Exit code for a content or build error.
pub const EXIT_CONTENT: u8 = 1;
/// Exit code for a usage or configuration error.
pub const EXIT_USAGE: u8 = 2;

fn resolve_verbosity(cli: &Cli) -> Verbosity {
    if cli.quiet {
        Verbosity::Error
    } else if cli.verbose {
        Verbosity::Debug
    } else {
        cli.verbosity.unwrap_or(Verbosity::Info)
    }
}

/// Entry point of the CLI: resolve verbosity, dispatch the subcommand and map the result
/// to a process exit code. Configuration errors are printed and yield [`EXIT_USAGE`].
pub fn run(cli: Cli) -> ExitCode {
    let verbosity = resolve_verbosity(&cli);
    crate::logger::init(verbosity);
    let result = match cli.command {
        Command::Build(args) => build_command(args, verbosity),
        Command::Check(args) => check_command(args, verbosity),
        Command::List(args) => list_command(args, verbosity),
        Command::Init(args) => init_command(args, verbosity),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("error: {}", e.0);
            ExitCode::from(EXIT_USAGE)
        }
    }
}

fn load_config(
    input: &Utf8PathBuf,
    explicit: &Option<Utf8PathBuf>,
    diagram_command: Option<&str>,
) -> Result<Config, ConfigError> {
    let path = explicit.clone().unwrap_or_else(|| input.join("hideo.toml"));
    Config::load_with_diagram_command(&path, diagram_command)
}

fn select_tiers(config: &Config, requested: &[String]) -> Result<Vec<String>, ConfigError> {
    if requested.is_empty() {
        return Ok(config.tiers.clone());
    }
    for t in requested {
        if !config.tiers.contains(t) {
            return Err(ConfigError(format!(
                "unknown tier `{t}`; the configuration defines: {}",
                config.tiers.join(", ")
            )));
        }
    }
    // Keep config order, drop duplicates.
    Ok(config
        .tiers
        .iter()
        .filter(|t| requested.contains(t))
        .cloned()
        .collect())
}

fn validate_jobs(jobs: Option<usize>) -> Result<(), ConfigError> {
    if jobs == Some(0) {
        return Err(ConfigError("--jobs must be at least 1".to_string()));
    }
    Ok(())
}

fn backend_from_cli(config: &Config, flag: Option<DiagramBackend>) -> DiagramBackendConfig {
    match flag {
        Some(DiagramBackend::Sekien) => DiagramBackendConfig::Sekien,
        Some(DiagramBackend::Merman) => DiagramBackendConfig::Merman,
        Some(DiagramBackend::MermaidRs) => DiagramBackendConfig::MermaidRs,
        Some(DiagramBackend::External) => DiagramBackendConfig::External,
        Some(DiagramBackend::Off) => DiagramBackendConfig::Off,
        None => config.diagrams.backend,
    }
}

fn init_command(args: InitArgs, verbosity: Verbosity) -> Result<u8, ConfigError> {
    log::debug!(
        "init: writing reference config to {} (force={})",
        args.output,
        args.force
    );
    crate::init::write(&args.output, args.force)?;
    if verbosity.includes(Verbosity::Info) {
        println!("created {}", args.output);
    }
    Ok(EXIT_OK)
}

fn build_command(args: BuildArgs, verbosity: Verbosity) -> Result<u8, ConfigError> {
    let config = load_config(&args.input, &args.config, args.diagram_command.as_deref())?;
    let tiers = select_tiers(&config, &args.tiers)?;
    let today = compile::source_date(std::env::var("SOURCE_DATE_EPOCH").ok().as_deref())?;
    let backend = backend_from_cli(&config, args.diagrams);
    log::debug!(
        "build: input={}, output={}, tiers={:?}, diagrams={:?}",
        args.input,
        args.output,
        tiers,
        backend
    );
    if backend == DiagramBackendConfig::External && config.diagrams.command.trim().is_empty() {
        return Err(ConfigError(
            "--diagram-command must not be empty with the external backend".to_string(),
        ));
    }
    if !config.accessibility.pdf_ua {
        log::warn!("accessibility.pdf_ua is off; the PDF is not validated against PDF/UA-1");
    }
    validate_jobs(args.jobs)?;

    let options = Options {
        source_dir: args.input.clone(),
        tiers,
        verbose: verbosity.includes(Verbosity::Debug),
        mode: Mode::Build(BuildOptions {
            output: args.output.clone(),
            keep_typst: args.keep_typst.clone(),
            diagrams: backend,
            today,
        }),
    };
    let started = std::time::Instant::now();
    let outcome = build::run_with_jobs(&config, &options, args.jobs);
    let unresolved = report_unresolved(&config, &outcome.unresolved);
    let report = Report::new(&outcome.diagnostics, unresolved, outcome.stats.clone());
    let _ = report::write_text(
        &mut std::io::stderr(),
        &report,
        unresolved,
        !verbosity.includes(Verbosity::Warning),
    );

    for tier in &outcome.tiers {
        if verbosity.includes(Verbosity::Info)
            && let (Some(pdf), Some(pages)) = (&tier.pdf, tier.pdf_pages)
        {
            println!("{pdf} ({pages} pages)");
        }
    }
    log::debug!(
        "built {} PDFs from {} pages in {:.1}s ({} images, {} diagrams)",
        outcome.stats.pdfs,
        outcome.stats.pages,
        started.elapsed().as_secs_f64(),
        outcome.stats.images,
        outcome.stats.diagrams
    );

    let denied = args.deny_unresolved && !outcome.unresolved.is_empty();
    if denied {
        eprintln!(
            "error: {} unresolved links and --deny-unresolved is set",
            outcome.unresolved.len()
        );
    }
    Ok(if outcome.diagnostics.has_errors() || denied {
        EXIT_CONTENT
    } else {
        EXIT_OK
    })
}

fn check_command(args: CheckArgs, verbosity: Verbosity) -> Result<u8, ConfigError> {
    let config = load_config(&args.input, &args.config, None)?;
    let tiers = select_tiers(&config, &args.tiers)?;
    log::debug!("check: input={}, tiers={:?}", args.input, tiers);
    let options = Options {
        source_dir: args.input.clone(),
        tiers,
        mode: Mode::Check,
        verbose: verbosity.includes(Verbosity::Debug),
    };
    let outcome = build::run(&config, &options);
    let unresolved = report_unresolved(&config, &outcome.unresolved);
    let report = Report::new(&outcome.diagnostics, unresolved, outcome.stats.clone());
    match args.format {
        ReportFormat::Json => println!("{}", report.to_json()),
        ReportFormat::Text => {
            let mut stdout = std::io::stdout();
            let _ = report::write_text(
                &mut stdout,
                &report,
                unresolved,
                !verbosity.includes(Verbosity::Warning),
            );
            if verbosity.includes(Verbosity::Info) {
                let _ = writeln!(
                    stdout,
                    "checked {} tiers, {} pages: {} errors, {} warnings",
                    report.stats.tiers,
                    report.stats.pages,
                    report.errors.len(),
                    report.warnings.len()
                );
            }
        }
    }
    Ok(if outcome.diagnostics.has_errors() {
        EXIT_CONTENT
    } else {
        EXIT_OK
    })
}

fn report_unresolved<'a>(
    config: &Config,
    unresolved: &'a [UnresolvedLink],
) -> &'a [UnresolvedLink] {
    if config.diagnostics.suppresses(WarningCode::W001) {
        &[]
    } else {
        unresolved
    }
}

#[derive(Serialize)]
struct ListItem<'a> {
    tier: &'a str,
    path: &'a str,
    title: &'a str,
}

fn list_command(args: ListArgs, verbosity: Verbosity) -> Result<u8, ConfigError> {
    let config = load_config(&args.input, &args.config, None)?;
    let tiers = select_tiers(&config, &args.tiers)?;
    log::debug!("list: input={}, tiers={:?}", args.input, tiers);
    let (sources, diagnostics) = discover::discover(&config, &tiers, &args.input);
    let report = Report::new(&diagnostics, &[], Stats::default());
    if diagnostics.has_errors() {
        let _ = report::write_text(&mut std::io::stderr(), &report, &[], true);
        return Ok(EXIT_CONTENT);
    }
    let items: Vec<ListItem> = sources
        .iter()
        .flat_map(|t| {
            t.pages.iter().map(move |p| ListItem {
                tier: &t.tier,
                path: &p.rel_path,
                title: p.frontmatter.title.as_deref().unwrap_or(""),
            })
        })
        .collect();
    match args.format {
        ReportFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(&items).expect("list serialises")
        ),
        ReportFormat::Text if verbosity.includes(Verbosity::Info) => {
            for i in &items {
                println!("{}\t{}\t{}", i.tier, i.path, i.title);
            }
        }
        ReportFormat::Text => {}
    }
    let _ = report::write_text(&mut std::io::stderr(), &report, &[], false);
    Ok(EXIT_OK)
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;

    #[test]
    fn test_backend_from_cli() {
        let cfg = Config::from_toml(
            "tiers=[\"t\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            camino::Utf8Path::new("."),
        )
        .unwrap();
        assert_eq!(
            backend_from_cli(&cfg, Some(DiagramBackend::Sekien)),
            DiagramBackendConfig::Sekien
        );
        assert_eq!(
            backend_from_cli(&cfg, Some(DiagramBackend::Merman)),
            DiagramBackendConfig::Merman
        );
        assert_eq!(
            backend_from_cli(&cfg, Some(DiagramBackend::External)),
            DiagramBackendConfig::External
        );
        assert_eq!(
            backend_from_cli(&cfg, Some(DiagramBackend::MermaidRs)),
            DiagramBackendConfig::MermaidRs
        );
        assert_eq!(
            backend_from_cli(&cfg, Some(DiagramBackend::Off)),
            DiagramBackendConfig::Off
        );
        assert_eq!(backend_from_cli(&cfg, None), cfg.diagrams.backend);
    }

    #[test]
    fn test_validate_jobs() {
        assert!(validate_jobs(Some(0)).is_err());
        assert!(validate_jobs(Some(1)).is_ok());
        assert!(validate_jobs(None).is_ok());
    }

    #[test]
    fn test_init_command_creates_and_replaces_config() {
        let directory = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(directory.path().join("hideo.toml")).unwrap();
        let args = InitArgs {
            output: path.clone(),
            force: false,
        };
        assert_eq!(
            init_command(args.clone(), Verbosity::Info).unwrap(),
            EXIT_OK
        );
        assert_eq!(std::fs::read(&path).unwrap(), crate::init::DEFAULT_CONFIG);

        std::fs::write(&path, b"custom").unwrap();
        assert!(init_command(args, Verbosity::Error).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"custom");

        assert_eq!(
            init_command(
                InitArgs {
                    output: path.clone(),
                    force: true,
                },
                Verbosity::Error,
            )
            .unwrap(),
            EXIT_OK
        );
        assert_eq!(std::fs::read(&path).unwrap(), crate::init::DEFAULT_CONFIG);
    }

    #[test]
    fn test_run_dispatches_init_errors_as_usage_errors() {
        let directory = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(directory.path().join("hideo.toml")).unwrap();
        std::fs::write(&path, b"custom").unwrap();
        let cli = Cli {
            verbosity: None,
            quiet: false,
            verbose: false,
            command: Command::Init(InitArgs {
                output: path,
                force: false,
            }),
        };
        assert_eq!(run(cli), ExitCode::from(EXIT_USAGE));
    }

    #[test]
    fn test_select_tiers() {
        let cfg = Config::from_toml(
            "tiers=[\"a\", \"b\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            camino::Utf8Path::new("."),
        )
        .unwrap();
        assert_eq!(select_tiers(&cfg, &[]).unwrap(), vec!["a", "b"]);
        assert_eq!(select_tiers(&cfg, &["a".into()]).unwrap(), vec!["a"]);
        assert!(select_tiers(&cfg, &["c".into()]).is_err());
    }

    #[test]
    fn test_load_config() {
        let input = Utf8PathBuf::from("tests/fixtures/minimal");
        assert!(load_config(&input, &None, None).is_ok());
        let bad = Utf8PathBuf::from("does/not/exist");
        assert!(load_config(&bad, &None, None).is_err());
    }

    #[test]
    fn test_build_verbose_and_run() {
        let out_dir = tempfile::tempdir().unwrap();
        let args = BuildArgs {
            input: Utf8PathBuf::from("tests/fixtures/minimal"),
            output: Utf8PathBuf::from_path_buf(out_dir.path().to_path_buf()).unwrap(),
            config: None,
            tiers: vec!["required".into()],
            deny_unresolved: false,
            keep_typst: None,
            jobs: Some(1),
            diagrams: Some(DiagramBackend::Off),
            diagram_command: None,
        };
        let code = build_command(args, Verbosity::Debug).unwrap();
        assert_eq!(code, EXIT_OK);

        // Test run wrapper
        let cli = Cli {
            verbosity: None,
            quiet: false,
            verbose: true,
            command: Command::List(ListArgs {
                input: Utf8PathBuf::from("tests/fixtures/minimal"),
                config: None,
                tiers: vec![],
                format: ReportFormat::Text,
            }),
        };
        assert_eq!(resolve_verbosity(&cli), Verbosity::Debug);
        assert_eq!(run(cli), ExitCode::from(EXIT_OK));

        let cli_err = Cli {
            verbosity: None,
            quiet: true,
            verbose: false,
            command: Command::Build(BuildArgs {
                input: Utf8PathBuf::from("nonexistent"),
                output: Utf8PathBuf::from("out"),
                config: None,
                tiers: vec![],
                deny_unresolved: false,
                keep_typst: None,
                jobs: None,
                diagrams: None,
                diagram_command: None,
            }),
        };
        assert_eq!(resolve_verbosity(&cli_err), Verbosity::Error);
        assert_eq!(run(cli_err), ExitCode::from(EXIT_USAGE));
    }

    #[test]
    fn build_with_denied_unresolved_link_returns_content_error() {
        let input = tempfile::tempdir().unwrap();
        let tier = input.path().join("required");
        std::fs::create_dir_all(&tier).unwrap();
        std::fs::write(
            input.path().join("hideo.toml"),
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
        )
        .unwrap();
        std::fs::copy(
            "tests/fixtures/minimal/images/hero.png",
            tier.join("hero.png"),
        )
        .unwrap();
        std::fs::write(
            tier.join("page.md"),
            "---\ntitle: Page\nhero: hero.png\n---\n[Missing](missing.md)\n",
        )
        .unwrap();
        let output = tempfile::tempdir().unwrap();
        let args = BuildArgs {
            input: Utf8PathBuf::from_path_buf(input.path().to_path_buf()).unwrap(),
            output: Utf8PathBuf::from_path_buf(output.path().to_path_buf()).unwrap(),
            config: None,
            tiers: vec![],
            deny_unresolved: true,
            keep_typst: None,
            jobs: Some(1),
            diagrams: Some(DiagramBackend::Off),
            diagram_command: None,
        };
        assert_eq!(build_command(args, Verbosity::Error).unwrap(), EXIT_CONTENT);
        assert!(output.path().join("required.pdf").is_file());
    }

    #[test]
    fn test_empty_external_command_override_is_rejected() {
        let output = tempfile::tempdir().unwrap();
        let args = BuildArgs {
            input: Utf8PathBuf::from("tests/fixtures/minimal"),
            output: Utf8PathBuf::from_path_buf(output.path().to_path_buf()).unwrap(),
            config: None,
            tiers: vec![],
            deny_unresolved: false,
            keep_typst: None,
            jobs: None,
            diagrams: Some(DiagramBackend::External),
            diagram_command: Some("  ".into()),
        };
        let error = build_command(args, Verbosity::Error).unwrap_err();
        assert!(error.0.contains("--diagram-command must not be empty"));
    }

    #[test]
    fn test_list_command_formats_and_error_handling() {
        let args_text = ListArgs {
            input: Utf8PathBuf::from("tests/fixtures/minimal"),
            config: None,
            tiers: vec![],
            format: ReportFormat::Text,
        };
        assert_eq!(list_command(args_text, Verbosity::Info).unwrap(), EXIT_OK);

        let args_json = ListArgs {
            input: Utf8PathBuf::from("tests/fixtures/minimal"),
            config: None,
            tiers: vec![],
            format: ReportFormat::Json,
        };
        assert_eq!(list_command(args_json, Verbosity::Info).unwrap(), EXIT_OK);

        // Test list command with content error
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("hideo.toml");
        std::fs::write(
            &cfg_path,
            "tiers=[\"t\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
        )
        .unwrap();
        let t_dir = dir.path().join("t");
        std::fs::create_dir_all(&t_dir).unwrap();
        std::fs::write(t_dir.join("p.md"), "---\nhero: h\n---\nx").unwrap(); // missing title
        let args_bad = ListArgs {
            input: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap(),
            config: None,
            tiers: vec![],
            format: ReportFormat::Text,
        };
        assert_eq!(
            list_command(args_bad, Verbosity::Info).unwrap(),
            EXIT_CONTENT
        );
    }

    #[test]
    fn test_check_command() {
        let args = CheckArgs {
            input: Utf8PathBuf::from("tests/fixtures/minimal"),
            config: None,
            tiers: vec![],
            format: ReportFormat::Text,
        };
        assert_eq!(check_command(args, Verbosity::Info).unwrap(), EXIT_OK);

        let args_json = CheckArgs {
            input: Utf8PathBuf::from("tests/fixtures/minimal"),
            config: None,
            tiers: vec![],
            format: ReportFormat::Json,
        };
        assert_eq!(check_command(args_json, Verbosity::Info).unwrap(), EXIT_OK);
    }
}
