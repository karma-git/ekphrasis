//! Command dispatch, output and exit codes (requirements R3, design §8).

mod args;
mod doctor;
mod edit;
mod masks;
mod photos;
mod styles;
mod tools;

use std::process::ExitCode;

pub use args::*;
use pc_core::store::Root;
use pc_core::Error;
use serde_json::Value;

use crate::app::App;

/// Text for people by default, one JSON document with `--json`.
pub struct Out {
    pub json: bool,
}

impl Out {
    pub fn print(&self, human: impl FnOnce() -> String, json: impl FnOnce() -> Value) {
        if self.json {
            println!("{}", json());
        } else {
            let text = human();
            if !text.is_empty() {
                println!("{text}");
            }
        }
    }
}

pub fn exit_code(err: &Error) -> u8 {
    match err {
        Error::Busy => exit::BUSY,
        Error::Cancelled(_) => exit::INTERRUPTED,
        _ => exit::ERROR,
    }
}

pub fn run(cli: Cli) -> ExitCode {
    let out = Out { json: cli.json };
    // Needs no project root: Codex runs it inside a style folder.
    let result = if let Command::StyleRender {
        recipe,
        input,
        output,
        compare,
    } = cli.command
    {
        styles::render(&out, &recipe, &input, &output, compare.as_deref()).map(|_| exit::OK)
    } else {
        Root::resolve(cli.root)
            .and_then(App::new)
            .and_then(|app| dispatch(&app, &out, cli.command))
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            if out.json {
                println!("{}", serde_json::json!({ "error": err.to_string() }));
            }
            eprintln!("✖ {err}");
            ExitCode::from(exit_code(&err))
        }
    }
}

fn dispatch(app: &App, out: &Out, command: Command) -> pc_core::Result<u8> {
    match command {
        Command::Mcp => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(photo_codex::mcp::serve(app.clone()))
            .map(|_| exit::OK),
        Command::Styles(command) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(styles::run(app, out, command))
            .map(|_| exit::OK),
        command @ (Command::Erase { .. } | Command::Background { .. }) => {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(masks::run(app, out, command))
                .map(|_| exit::OK)
        }
        Command::Photos(cmd) => photos::run(app, out, cmd).map(|_| exit::OK),
        Command::Doctor => Ok(doctor::run(app, out)),
        Command::Serve { host, port } => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(photo_codex::web::serve(app.clone(), &host, port))
            .map(|_| exit::OK),
        Command::Tools(cmd) => tools::run(app, out, cmd).map(|_| exit::OK),
        Command::Export(args) => tools::export(app, out, args).map(|_| exit::OK),
        Command::StyleRender { .. } => unreachable!("handled before the project root is resolved"),
        Command::Edit {
            id,
            prompt,
            from,
            model,
        } => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(edit::run(app, out, &id, &prompt, from, model))
            .map(|_| exit::OK),
    }
}
