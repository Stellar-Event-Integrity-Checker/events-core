//! `events-core` command-line tool: a thin wrapper around the library.
//!
//! ```text
//! events-core check --rpc <URL> --contract <C...> --from <LEDGER> --to <LEDGER>
//! ```
//!
//! Exit codes: 0 = sources agree, 1 = the check could not run, 2 = findings.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use events_core::check;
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
