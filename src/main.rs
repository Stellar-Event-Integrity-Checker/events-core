//! `events-core` command-line tool: a thin wrapper around the library.
//!
//! ```text
//! events-core check --rpc <URL> --contract <C...> --from <LEDGER> --to <LEDGER>
//! ```
//!
//! Exit codes: 0 = sources agree, 1 = the check could not run, 2 = findings.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use events_core::check;
use events_core::report::Report;
use events_core::rpc::RpcClient;

/// Audit Stellar/Soroban contract event completeness.
#[derive(Debug, Parser)]
#[command(name = "events-core", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Compare getEvents with transaction metadata for one contract.
    Check(CheckArgs),
}

#[derive(Debug, clap::Args)]
struct CheckArgs {
    /// Soroban RPC URL, e.g. https://soroban-testnet.stellar.org
    #[arg(long)]
    rpc: String,
    /// Contract ID (StrKey starting with C).
    #[arg(long)]
    contract: String,
    /// First ledger to check.
    #[arg(long)]
    from: u32,
    /// Last ledger to check (inclusive).
    #[arg(long)]
    to: u32,
    /// Also write the full report to a file in this format.
    #[arg(long, value_enum)]
    format: Option<Format>,
    /// Where to write the report (default: events-report.json / .md).
    #[arg(long, requires = "format")]
    output: Option<PathBuf>,
}

/// Report file formats.
#[derive(Debug, Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    Json,
    Md,
}

impl Format {
    /// The report rendered in this format.
    fn render(self, report: &Report) -> String {
        match self {
            Format::Json => report.to_json(),
            Format::Md => report.to_markdown(),
        }
    }

    /// File name used when `--output` is not given.
    fn default_path(self) -> PathBuf {
        match self {
            Format::Json => PathBuf::from("events-report.json"),
            Format::Md => PathBuf::from("events-report.md"),
        }
    }
}

/// Run the check and print the summary. Returns the process exit code.
async fn run_check(args: CheckArgs) -> ExitCode {
    let client = match RpcClient::new(&args.rpc) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(1);
        }
    };
    let report = match check(&client, &args.contract, args.from, args.to).await {
        Ok(report) => report,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(1);
        }
    };
    print!("{}", report.to_text());
    if let Some(format) = args.format {
        let path = args.output.unwrap_or_else(|| format.default_path());
        if let Err(error) = std::fs::write(&path, format.render(&report)) {
            eprintln!("error: cannot write {}: {error}", path.display());
            return ExitCode::from(1);
        }
        println!("\nreport written to {}", path.display());
    }
    if report.is_clean() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Check(args) => run_check(args).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_check_command() {
        let cli = Cli::try_parse_from([
            "events-core",
            "check",
            "--rpc",
            "https://soroban-testnet.stellar.org",
            "--contract",
            "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG",
            "--from",
            "100",
            "--to",
            "200",
        ])
        .unwrap();
        let Command::Check(args) = cli.command;
        assert_eq!(args.rpc, "https://soroban-testnet.stellar.org");
        assert_eq!((args.from, args.to), (100, 200));
    }

    #[test]
    fn parses_format_and_output() {
        let cli = Cli::try_parse_from([
            "events-core",
            "check",
            "--rpc",
            "https://x",
            "--contract",
            "C",
            "--from",
            "1",
            "--to",
            "2",
            "--format",
            "md",
            "--output",
            "out.md",
        ])
        .unwrap();
        let Command::Check(args) = cli.command;
        assert_eq!(args.format, Some(Format::Md));
        assert_eq!(args.output, Some(PathBuf::from("out.md")));
    }

    #[test]
    fn output_requires_format_and_format_must_be_known() {
        let base = [
            "events-core",
            "check",
            "--rpc",
            "https://x",
            "--contract",
            "C",
            "--from",
            "1",
            "--to",
            "2",
        ];
        assert!(Cli::try_parse_from(base.iter().copied().chain(["--output", "x.md"])).is_err());
        assert!(Cli::try_parse_from(base.iter().copied().chain(["--format", "pdf"])).is_err());
    }

    #[test]
    fn default_paths_follow_the_format() {
        assert_eq!(
            Format::Json.default_path(),
            PathBuf::from("events-report.json")
        );
        assert_eq!(Format::Md.default_path(), PathBuf::from("events-report.md"));
    }

    #[test]
    fn missing_arguments_are_rejected() {
        assert!(Cli::try_parse_from(["events-core", "check", "--rpc", "https://x"]).is_err());
        assert!(Cli::try_parse_from([
            "events-core",
            "check",
            "--rpc",
            "https://x",
            "--contract",
            "C",
            "--from",
            "ten",
            "--to",
            "1"
        ])
        .is_err());
    }
}
