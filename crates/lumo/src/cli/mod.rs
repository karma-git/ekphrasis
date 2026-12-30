//! Command dispatch, output and exit codes (requirements R3, design §8).

mod args;
mod doctor;
mod edit;
mod masks;
mod photos;
mod review;
mod styles;
mod tools;

use std::process::ExitCode;

pub use args::*;
use lumo_core::store::Root;
use lumo_core::Error;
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
    let root = cli
        .root
        .or_else(|| lumo::environment::var_os("LUMO_ROOT").map(Into::into));
    // The standalone renderer only uses the root for mask model lookup.
    let result = if let Command::StyleRender {
        recipe,
        input,
        output,
        compare,
    } = cli.command
    {
        styles::render(&out, root, &recipe, &input, &output, compare.as_deref()).map(|_| exit::OK)
    } else if let Command::Mcp {
        command: Some(McpCmd::Config { client }),
    } = cli.command
    {
        Root::resolve(root)
            .and_then(|root| review::config(&root, &out, client))
            .map(|_| exit::OK)
    } else {
        Root::resolve(root)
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

fn dispatch(app: &App, out: &Out, command: Command) -> lumo_core::Result<u8> {
    match command {
        Command::Mcp { command: Some(_) } => unreachable!("handled before opening the library"),
        Command::AnalyzePhoto { id, version } => {
            review::analyze(&app.root, out, &id, version).map(|_| exit::OK)
        }
        Command::ContactSheet {
            frames,
            columns,
            output,
        } => review::sheet(&app.root, out, &frames, columns, &output).map(|_| exit::OK),
        Command::Mcp { command: None } => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(lumo::mcp::serve(app.clone()))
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
