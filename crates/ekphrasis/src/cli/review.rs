use std::path::Path;

use ek_core::{store::Root, Error, Result};
use ek_imaging::{
    export::{encode, Format},
    review::{analyze_photo, contact_sheet, Frame},
};
use serde_json::json;

use super::{tools::write_new, McpClient, Out};

pub fn analyze(root: &Root, out: &Out, id: &str, version: Option<u32>) -> Result<()> {
    let report = analyze_photo(root, id, version)?;
    out.print(|| format!("{report:#}"), || report.clone());
    Ok(())
}

pub fn sheet(
    root: &Root,
    out: &Out,
    frames: &[String],
    columns: Option<u32>,
    output: &Path,
) -> Result<()> {
    let frames = frames
        .iter()
        .map(|arg| {
            let (id, version) = match arg.split_once('@') {
                Some((id, v)) => (
                    id,
                    Some(
                        v.parse()
                            .map_err(|_| Error::BadInput(format!("bad version in {arg}")))?,
                    ),
                ),
                None => (arg.as_str(), None),
            };
            Ok(Frame {
                id: id.into(),
                version,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let sheet = contact_sheet(root, &frames, columns)?;
    let path = write_new(root, output, &encode(&sheet.image, Format::Jpeg, 85, None)?)?;
    out.print(
        || path.display().to_string(),
        || json!({"path":path, "frames":sheet.frames, "mime":"image/jpeg"}),
    );
    Ok(())
}

pub fn config(root: &Root, out: &Out, client: McpClient) -> Result<()> {
    let exe = std::env::current_exe()?;
    let utf8 = |p: &Path| {
        p.to_str()
            .map(String::from)
            .ok_or_else(|| Error::BadInput("MCP configuration needs UTF-8 paths".into()))
    };
    let mut server = json!({"command":utf8(&exe)?,"args":["--root",utf8(root.base())?,"mcp"]});
    match client {
        McpClient::Codex => {
            // JSON-quoted paths and string arrays are also TOML basic strings and arrays.
            out.print(
                || {
                    format!(
                        "[mcp_servers.ekphrasis]\ncommand = {}\nargs = {}",
                        server["command"], server["args"]
                    )
                },
                || json!({"mcp_servers":{"ekphrasis":server}}),
            );
        }
        McpClient::ClaudeCode | McpClient::Cursor | McpClient::Antigravity => {
            if matches!(client, McpClient::Antigravity) {
                server["disabled"] = json!(false);
            }
            let config = json!({"mcpServers":{"ekphrasis":server}});
            out.print(|| format!("{config:#}"), || config.clone());
        }
    }
    Ok(())
}
