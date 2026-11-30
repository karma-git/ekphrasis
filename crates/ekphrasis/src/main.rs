//! `ekphrasis`: one binary for the CLI and the MCP server.

use ekphrasis::app;
mod cli;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let args = cli::Cli::parse();
    cli::run(args)
}
