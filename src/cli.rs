use std::path::PathBuf;

use clap::Parser;

pub const BANNER: &str = concat!(
    "                      ██
            ██        ██
████████          ██████    ████
██  ██  ██  ██  ██    ██  ██    ██
██  ██  ██  ██  ██    ██  ██    ██
██  ██  ██  ██    ██████    ████  v",
    env!("CARGO_PKG_VERSION")
);

#[derive(Parser, Debug)]
#[command(
    name = "mido",
    version,
    disable_version_flag = true,
    before_help = BANNER,
    about = "Markdown In, Document Out. A terminal Markdown reader."
)]
pub struct Cli {
    /// Markdown file or folder to read, - for stdin, docs for the bundled documentation, themes to list the themes, new to create a file, completions to print shell completions, or self update to install the newest release
    pub path: Option<PathBuf>,

    /// With docs, the page to open, such as cli or themes. With new, the Markdown file to create and open in the editor. With completions, the shell: bash, zsh, fish, elvish or powershell. With self, update
    #[arg(value_name = "FILE")]
    pub file: Option<PathBuf>,

    /// Print styled text to stdout instead of opening the viewer
    #[arg(short, long)]
    pub print: bool,

    /// Cap the content width in columns (default: the full terminal width)
    #[arg(short, long, value_name = "COLS")]
    pub width: Option<usize>,

    /// Theme by name or path to a theme file, or auto to follow the terminal background
    #[arg(short, long, value_name = "NAME")]
    pub theme: Option<String>,

    /// Read this config file instead of the one in the config folder
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Draw without color, the same as setting NO_COLOR
    #[arg(long)]
    pub no_color: bool,

    /// Download remote images, cached in the user cache dir with a 10 MB cap
    #[arg(long)]
    pub remote_images: bool,

    /// Print the man page as roff to stdout
    #[arg(long)]
    pub man: bool,

    /// Print version, and say when a newer one is out
    #[arg(short = 'V', long)]
    pub version: bool,
}
