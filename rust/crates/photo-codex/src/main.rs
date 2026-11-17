//! `photo-codex`: one binary for the web UI, the CLI and the MCP server.

use photo_codex::app;
mod cli;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let args = cli::Cli::parse();
    cli::run(args)
}
