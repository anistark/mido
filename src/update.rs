//! The check for a newer release, and `mido self update`.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// Set to anything, this stops `--version` from looking for a release.
pub const OFF: &str = "MIDO_NO_UPDATE_CHECK";

const INDEX: &str = "https://index.crates.io/mi/do/mido";
const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;
const FRESH_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u64, u64, u64);

impl Version {
    pub fn current() -> Self {
        let release = env!("CARGO_PKG_VERSION")
            .split(['-', '+'])
            .next()
            .unwrap_or_default();
        Self::parse(release).unwrap_or(Self(0, 0, 0))
    }

    /// A release such as `1.2.3`. A pre-release is not one.
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Deserialize)]
struct Release {
    vers: String,
    #[serde(default)]
    yanked: bool,
}

/// The newest release in a crates.io index file, one JSON object a line.
fn newest(index: &str) -> Option<Version> {
    index
        .lines()
        .filter_map(|line| serde_json::from_str::<Release>(line).ok())
        .filter(|release| !release.yanked)
        .filter_map(|release| Version::parse(&release.vers))
        .max()
}

fn fetch() -> Result<Version> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent(concat!("mido/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let mut response = agent.get(INDEX).call()?;
    let index = response
        .body_mut()
        .with_config()
        .limit(MAX_INDEX_BYTES)
        .read_to_string()?;
    newest(&index).context("crates.io lists no release of mido")
}

fn cache_path() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "mido")?;
    Some(dirs.cache_dir().join("update"))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn remembered(cache: &Path, now: u64) -> Option<Version> {
    let text = fs::read_to_string(cache).ok()?;
    let (at, version) = text.trim().split_once('\t')?;
    let age = now.checked_sub(at.parse().ok()?)?;
    (age < FRESH_SECS)
        .then(|| Version::parse(version))
        .flatten()
}

fn remember(cache: &Path, now: u64, version: Version) {
    if let Some(dir) = cache.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(cache, format!("{now}\t{version}\n"));
}

/// The newest release, asked for at most once a day.
fn latest(
    cache: Option<&Path>,
    now: u64,
    fetch: impl FnOnce() -> Result<Version>,
) -> Result<Version> {
    if let Some(version) = cache.and_then(|cache| remembered(cache, now)) {
        return Ok(version);
    }
    let version = fetch()?;
    if let Some(cache) = cache {
        remember(cache, now, version);
    }
    Ok(version)
}

fn line(current: Version, latest: Version) -> Option<String> {
    (latest > current).then(|| format!("{latest} is out. Run mido self update to get it."))
}

/// The line `--version` adds when a newer release is out. Offline, or with
/// [`OFF`] set, there is none.
pub fn notice() -> Option<String> {
    if std::env::var_os(OFF).is_some_and(|value| !value.is_empty()) {
        return None;
    }
    let latest = latest(cache_path().as_deref(), now(), fetch).ok()?;
    line(Version::current(), latest)
}

/// How the running mido got onto this machine, read from where it sits.
#[derive(Debug, PartialEq, Eq)]
pub enum Install {
    /// `cargo install`, from crates.io unless `git` names a repository.
    /// `root` is set when it is not the folder cargo installs to by default.
    Cargo {
        git: Option<Git>,
        root: Option<PathBuf>,
    },
    /// Built from the checkout at this path.
    Checkout(PathBuf),
    /// A Homebrew formula of this name.
    Brew(String),
    Nix,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Git {
    url: String,
    branch: Option<String>,
}

impl Install {
    pub fn detect() -> Self {
        match running() {
            Some(exe) => Self::of(&exe, cargo_root().as_deref()),
            None => Self::Unknown,
        }
    }

    /// `exe` is the binary with its symlinks resolved, and `cargo_root` the
    /// folder a plain `cargo install` writes to.
    fn of(exe: &Path, cargo_root: Option<&Path>) -> Self {
        if exe.starts_with("/nix/store") {
            return Self::Nix;
        }
        if let Some(formula) = after(exe, "Cellar") {
            return Self::Brew(formula);
        }
        if let Some(root) = exe.parent().and_then(Path::parent)
            && let Some(source) = recorded(root)
        {
            let root = (Some(root) != cargo_root).then(|| root.to_path_buf());
            return Self::from_source(&source, root);
        }
        match checkout(exe) {
            Some(path) => Self::Checkout(path),
            None => Self::Unknown,
        }
    }

    /// `source` is what cargo records for an install, such as
    /// `registry+https://github.com/rust-lang/crates.io-index`.
    fn from_source(source: &str, root: Option<PathBuf>) -> Self {
        if let Some(path) = source.strip_prefix("path+file://") {
            return Self::Checkout(PathBuf::from(path));
        }
        if let Some(git) = source.strip_prefix("git+") {
            let git = git.split('#').next().unwrap_or_default();
            let (url, query) = git.split_once('?').unwrap_or((git, ""));
            let branch = query
                .split('&')
                .find_map(|pair| pair.strip_prefix("branch="))
                .map(str::to_string);
            let git = Some(Git {
                url: url.to_string(),
                branch,
            });
            return Self::Cargo { git, root };
        }
        let registry = source.starts_with("registry+") || source.starts_with("sparse+");
        if registry && source.contains("crates.io") {
            return Self::Cargo { git: None, root };
        }
        Self::Unknown
    }

    /// The command that updates this install, program first.
    fn command(&self) -> Option<Vec<String>> {
        let words = |words: &[&str]| words.iter().map(|word| word.to_string()).collect();
        match self {
            Self::Cargo { git, root } => {
                let mut command: Vec<String> = words(&["cargo", "install"]);
                if let Some(git) = git {
                    command.extend(["--git".to_string(), git.url.clone()]);
                    if let Some(branch) = &git.branch {
                        command.extend(["--branch".to_string(), branch.clone()]);
                    }
                }
                if let Some(root) = root {
                    command.extend(["--root".to_string(), root.display().to_string()]);
                }
                command.push("mido".to_string());
                Some(command)
            }
            Self::Brew(formula) => Some(words(&["brew", "upgrade", formula])),
            Self::Checkout(_) | Self::Nix | Self::Unknown => None,
        }
    }

    /// Whether a new release on crates.io is what this install waits for.
    fn follows_releases(&self) -> bool {
        matches!(self, Self::Cargo { git: None, .. })
    }
}

fn running() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(fs::canonicalize(&exe).unwrap_or(exe))
}

fn cargo_root() -> Option<PathBuf> {
    let root = ["CARGO_INSTALL_ROOT", "CARGO_HOME"]
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
        .or_else(|| Some(directories::BaseDirs::new()?.home_dir().join(".cargo")))?;
    Some(fs::canonicalize(&root).unwrap_or(root))
}

/// The part of `path` that follows the folder called `name`.
fn after(path: &Path, name: &str) -> Option<String> {
    let mut parts = path.components().map(|part| part.as_os_str());
    parts.find(|part| *part == name)?;
    Some(parts.next()?.to_str()?.to_string())
}

/// Where cargo says the mido under `root` came from, out of the
/// `.crates.toml` it keeps there.
fn recorded(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join(".crates.toml")).ok()?;
    let table: toml::Table = text.parse().ok()?;
    table.get("v1")?.as_table()?.keys().find_map(|key| {
        let (name, rest) = key.split_once(' ')?;
        let (_, source) = rest.split_once(' ')?;
        let source = source.strip_prefix('(')?.strip_suffix(')')?;
        (name == "mido").then(|| source.to_string())
    })
}

/// The checkout whose `target` folder holds `exe`.
fn checkout(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .filter(|dir| dir.file_name().is_some_and(|name| name == "target"))
        .filter_map(Path::parent)
        .find(|dir| dir.join("Cargo.toml").is_file())
        .map(Path::to_path_buf)
}

fn shown(command: &[String]) -> String {
    let quoted: Vec<String> = command
        .iter()
        .map(|word| match word.contains(char::is_whitespace) {
            true => format!("\"{word}\""),
            false => word.clone(),
        })
        .collect();
    quoted.join(" ")
}

/// Why `install` cannot update itself, and what to do about it.
fn advice(install: &Install) -> String {
    match install {
        Install::Checkout(path) => format!(
            "this mido was built from the checkout at {}. Pull it and build it again",
            path.display()
        ),
        Install::Nix => "this mido comes from the Nix store. Update it with Nix".to_string(),
        _ => {
            let exe = running().unwrap_or_default();
            format!(
                "cannot tell how {} was installed. Update it the way it was installed, or run cargo install mido",
                exe.display()
            )
        }
    }
}

/// `mido self update`: runs the command that installed this mido again.
pub fn self_update() -> Result<()> {
    let install = Install::detect();
    let Some(command) = install.command() else {
        bail!(advice(&install));
    };
    let shown = shown(&command);
    if install.follows_releases() {
        let current = Version::current();
        let latest = fetch().context("cannot ask crates.io for the newest release")?;
        if let Some(cache) = cache_path() {
            remember(&cache, now(), latest);
        }
        if latest <= current {
            println!("mido {current} is the newest release");
            return Ok(());
        }
        println!("Updating mido {current} to {latest}: {shown}");
    } else {
        println!("Updating mido: {shown}");
    }
    if cfg!(windows) && matches!(install, Install::Cargo { .. }) {
        bail!("Windows cannot replace mido while it runs. Run this yourself: {shown}");
    }
    let status = Command::new(&command[0])
        .args(&command[1..])
        .status()
        .with_context(|| format!("cannot run {}", command[0]))?;
    if !status.success() {
        bail!("{shown} did not finish");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn cargo_install(root: &Path, source: &str) -> PathBuf {
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(
            root.join(".crates.toml"),
            format!("[v1]\n\"bat 0.24.0 ({REGISTRY})\" = [\"bat\"]\n\"mido 0.5.0 ({source})\" = [\"mido\"]\n"),
        )
        .unwrap();
        bin.join("mido")
    }

    #[test]
    fn the_newest_release_skips_yanked_and_pre_release_versions() {
        let index = concat!(
            "{\"name\":\"mido\",\"vers\":\"0.9.0\",\"deps\":[],\"yanked\":false}\n",
            "{\"name\":\"mido\",\"vers\":\"0.10.1\",\"deps\":[],\"yanked\":false}\n",
            "{\"name\":\"mido\",\"vers\":\"0.11.0\",\"deps\":[],\"yanked\":true}\n",
            "{\"name\":\"mido\",\"vers\":\"1.0.0-rc.1\",\"deps\":[],\"yanked\":false}\n",
            "not json\n",
        );
        assert_eq!(newest(index), Some(Version(0, 10, 1)));
        assert_eq!(newest(""), None);
    }

    #[test]
    fn only_a_newer_release_is_worth_a_line() {
        let current = Version(0, 8, 0);
        let said = line(current, Version(0, 9, 0)).unwrap();
        assert!(said.contains("0.9.0") && said.contains("mido self update"));
        assert_eq!(line(current, current), None);
        assert_eq!(line(current, Version(0, 7, 4)), None);
    }

    #[test]
    fn the_newest_release_is_asked_for_once_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache").join("update");
        let day = FRESH_SECS;
        let first = latest(Some(&cache), day, || Ok(Version(0, 9, 0))).unwrap();
        assert_eq!(first, Version(0, 9, 0));
        let again = latest(Some(&cache), 2 * day - 1, || bail!("asked again")).unwrap();
        assert_eq!(again, Version(0, 9, 0));
        let later = latest(Some(&cache), 2 * day, || Ok(Version(1, 0, 0))).unwrap();
        assert_eq!(later, Version(1, 0, 0));
    }

    #[test]
    fn a_failed_check_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("update");
        assert!(latest(Some(&cache), 10, || bail!("offline")).is_err());
        assert!(!cache.exists());
        fs::write(&cache, "soon\tnonsense\n").unwrap();
        assert_eq!(
            latest(Some(&cache), 10, || Ok(Version(0, 9, 0))).unwrap(),
            Version(0, 9, 0)
        );
    }

    #[test]
    fn a_cargo_install_is_read_from_the_record_beside_its_bin_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let exe = cargo_install(root, REGISTRY);
        let install = Install::of(&exe, Some(root));
        assert_eq!(
            install,
            Install::Cargo {
                git: None,
                root: None
            }
        );
        assert_eq!(shown(&install.command().unwrap()), "cargo install mido");
        assert!(install.follows_releases());
    }

    #[test]
    fn an_install_outside_cargo_home_goes_back_to_its_own_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("my tools");
        let exe = cargo_install(&root, REGISTRY);
        let install = Install::of(&exe, Some(&dir.path().join(".cargo")));
        assert_eq!(
            shown(&install.command().unwrap()),
            format!("cargo install --root \"{}\" mido", root.display())
        );
    }

    #[test]
    fn a_git_install_updates_from_its_repository_and_branch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let exe = cargo_install(root, "git+https://github.com/anistark/mido#0a1b2c3");
        let install = Install::of(&exe, Some(root));
        assert_eq!(
            shown(&install.command().unwrap()),
            "cargo install --git https://github.com/anistark/mido mido"
        );
        assert!(!install.follows_releases());

        let exe = cargo_install(root, "git+https://example.com/fork?branch=next#0a1b2c3");
        assert_eq!(
            shown(&Install::of(&exe, Some(root)).command().unwrap()),
            "cargo install --git https://example.com/fork --branch next mido"
        );
    }

    #[test]
    fn a_build_from_a_checkout_is_left_to_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let exe = cargo_install(root, "path+file:///work/mido");
        let install = Install::of(&exe, Some(root));
        assert_eq!(install, Install::Checkout(PathBuf::from("/work/mido")));
        assert_eq!(install.command(), None);

        let repo = root.join("repo");
        fs::create_dir_all(repo.join("target/release")).unwrap();
        fs::write(repo.join("Cargo.toml"), "").unwrap();
        let exe = repo.join("target/release/mido");
        assert_eq!(Install::of(&exe, None), Install::Checkout(repo.clone()));
        assert!(advice(&Install::Checkout(repo)).contains("build it again"));
    }

    #[test]
    fn homebrew_and_nix_are_read_from_the_path() {
        let brew = Install::of(Path::new("/opt/homebrew/Cellar/mido/0.8.0/bin/mido"), None);
        assert_eq!(brew, Install::Brew("mido".to_string()));
        assert_eq!(shown(&brew.command().unwrap()), "brew upgrade mido");
        assert!(!brew.follows_releases());

        let nix = Install::of(Path::new("/nix/store/abc-mido-0.8.0/bin/mido"), None);
        assert_eq!(nix, Install::Nix);
        assert_eq!(nix.command(), None);
        assert!(advice(&nix).contains("Nix"));
    }

    #[test]
    fn a_binary_dropped_anywhere_else_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("bin").join("mido");
        assert_eq!(Install::of(&exe, None), Install::Unknown);
        assert_eq!(Install::Unknown.command(), None);
        assert!(advice(&Install::Unknown).contains("cargo install mido"));

        let other = cargo_install(dir.path(), "registry+https://registry.example.com/index");
        assert_eq!(Install::of(&other, None), Install::Unknown);
    }
}
