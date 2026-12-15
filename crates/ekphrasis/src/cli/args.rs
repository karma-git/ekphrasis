//! Command-line arguments (requirements R3, design §8).

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Exit codes shared by every command.
pub mod exit {
    pub const OK: u8 = 0;
    pub const ERROR: u8 = 1;
    // 2 = bad arguments: clap exits with it before any command runs.
    pub const BUSY: u8 = 3;
    pub const INTERRUPTED: u8 = 130;
}

#[derive(Parser, Debug)]
#[command(name = "ekphrasis", version, about = "Ekphrasis: CLI and MCP server")]
pub struct Cli {
    /// Project root with data/, styles/, models/ and presets.yaml.
    #[arg(long, global = true, env = "EKPHRASIS_ROOT")]
    pub root: Option<PathBuf>,
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run the MCP server over stdio.
    Mcp {
        #[command(subcommand)]
        command: Option<McpCmd>,
    },
    /// Report local image diagnostics as JSON.
    #[command(aliases = ["analyze", "analyze_photo"])]
    AnalyzePhoto {
        id: String,
        #[arg(long)]
        version: Option<u32>,
    },
    /// Create a labeled JPEG grid. Specify each frame as PHOTO_ID or PHOTO_ID@VERSION.
    #[command(alias = "contact_sheet")]
    ContactSheet {
        #[arg(required = true)]
        frames: Vec<String>,
        #[arg(long)]
        columns: Option<u32>,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Check AI providers, models and write access to data/.
    Doctor,
    /// Gallery operations.
    #[command(subcommand)]
    Photos(PhotosCmd),
    /// Edit a photo with the selected provider.
    Edit {
        id: String,
        prompt: String,
        #[arg(long = "from")]
        from: Option<u32>,
        #[arg(long)]
        model: Option<String>,
    },
    /// Manual tools that never call Codex.
    #[command(subcommand)]
    Tools(ToolsCmd),
    /// Erase the area under a mask.
    Erase {
        id: String,
        #[arg(long)]
        mask: PathBuf,
        #[arg(long, value_enum, default_value_t = Engine::Lama)]
        engine: Engine,
        #[arg(long, default_value = "")]
        hint: String,
        #[arg(long = "from")]
        from: Option<u32>,
    },
    /// Remove, recolor or blur the background.
    Background {
        id: String,
        #[arg(long, value_enum)]
        mode: BgMode,
        #[arg(long, default_value = "#ffffff")]
        color: String,
        #[arg(long, default_value_t = 50)]
        blur: u32,
        #[arg(long = "from")]
        from: Option<u32>,
    },
    /// Export a version to a file without changing the version tree.
    Export(ExportArgs),
    /// Styles and batches.
    #[command(subcommand)]
    Styles(StylesCmd),
    /// Render a recipe (`ops` JSON) on one image; Codex uses it for styles and precise edits.
    #[command(hide = true)]
    StyleRender {
        recipe: PathBuf,
        input: PathBuf,
        output: PathBuf,
        /// Print the mean absolute difference to this reference image.
        #[arg(long)]
        compare: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum McpCmd {
    /// Print a client configuration using this executable and the resolved library.
    Config {
        #[arg(value_enum)]
        client: McpClient,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug)]
pub enum McpClient {
    ClaudeCode,
    Cursor,
    Codex,
    Antigravity,
}

#[derive(Subcommand, Debug)]
pub enum PhotosCmd {
    List,
    Import {
        /// Keep originals in place and verify them by SHA-256 on read.
        #[arg(long)]
        reference: bool,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Point a referenced photo to its moved, byte-identical original.
    Relink {
        id: String,
        path: PathBuf,
    },
    Show {
        id: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum ToolsCmd {
    /// Render a saved recipe from its parent, optionally replacing its operation stack.
    Rerender {
        id: String,
        #[arg(long)]
        version: u32,
        /// Replacement recipe JSON, including the ops array.
        #[arg(long)]
        ops: Option<String>,
    },
    /// Apply manual controls or a recipe JSON object with an ops array.
    Apply {
        id: String,
        #[arg(long)]
        ops: String,
        #[arg(long = "from")]
        from: Option<u32>,
    },
    Auto {
        id: String,
        #[arg(long = "from")]
        from: Option<u32>,
    },
    Smartcrop {
        id: String,
        /// Aspect as W:H, e.g. 4:5.
        #[arg(long)]
        aspect: String,
        #[arg(long = "from")]
        from: Option<u32>,
    },
}

#[derive(Args, Debug)]
pub struct ExportArgs {
    pub id: String,
    #[arg(long)]
    pub version: Option<u32>,
    #[arg(long, value_enum)]
    pub format: Format,
    #[arg(long, default_value_t = 92)]
    pub quality: u8,
    #[arg(long)]
    pub max_side: Option<u32>,
    /// Remove EXIF (including GPS and camera data). Keep the sRGB profile.
    #[arg(long)]
    pub strip_metadata: bool,
    #[arg(short = 'o', long = "output")]
    pub output: PathBuf,
}

#[derive(Subcommand, Debug)]
pub enum StylesCmd {
    /// Import a standalone 3D .cube LUT as a ready local style.
    ImportLut {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    List,
    Show {
        sid: String,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long = "from-photo", conflicts_with = "text")]
        from_photo: Option<String>,
        /// File with one style step per line.
        #[arg(long)]
        text: Option<PathBuf>,
    },
    Compile {
        sid: String,
    },
    Apply {
        sid: String,
        ids: Vec<String>,
        #[arg(long)]
        from_original: bool,
    },
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Lama,
    Codex,
    /// Use the configured image provider.
    Provider,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BgMode {
    Transparent,
    Color,
    Blur,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Webp,
    Png,
}
