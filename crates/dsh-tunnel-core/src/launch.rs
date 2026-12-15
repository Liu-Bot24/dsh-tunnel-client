use crate::{Error, Result, process};
use std::{
    collections::HashSet,
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{process::Command, sync::OnceCell};
pub const DEFAULT: &str = "npx --yes @deepseek-ai/dsh";
pub fn parse(input: &str) -> Result<Vec<String>> {
    let s = input.trim();
    if s.encode_utf16().count() > 2048 {
        return Err(Error::Long);
    }
    if s.contains(['\r', '\n', '\0']) {
        return Err(Error::Line);
    }
    let mut chars = s.chars().peekable();
    let mut args = vec![];
    let mut current = String::new();
    let mut quote = None;
    let mut started = false;
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if q == c {
                quote = None
            } else if q == '"' && c == '\\' && chars.peek() == Some(&'"') {
                current.push(chars.next().unwrap())
            } else {
                current.push(c)
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            started = true
        } else if c.is_whitespace() {
            if started {
                args.push(std::mem::take(&mut current));
                started = false
            }
        } else {
            started = true;
            current.push(c)
        }
    }
    if quote.is_some() {
        return Err(Error::Quote);
    }
    if started {
        args.push(current)
    }
    if args.first().is_none_or(String::is_empty) {
        return Err(Error::Empty);
    }
    Ok(args)
}
pub fn supports(s: &str) -> Option<bool> {
    let v = semver::Version::parse(s.trim()).ok()?;
    if !v.build.is_empty()
        || (!v.pre.is_empty()
            && v.pre
                .as_str()
                .strip_prefix("rc.")
                .and_then(|s| s.parse::<u64>().ok())
                .is_none())
    {
        return None;
    }
    Some(v >= semver::Version::parse("0.1.0-rc.8").unwrap())
}
pub fn infer(parts: &[String]) -> Option<bool> {
    let ver = parts.iter().find_map(|s| {
        s.trim_start_matches("--package=")
            .strip_prefix("@deepseek-ai/dsh@")
    })?;
    match ver {
        "next" | "latest" => Some(true),
        _ => supports(ver),
    }
}
#[derive(Clone)]
pub struct Layout {
    pub resources: PathBuf,
    pub home: PathBuf,
    pub dsh_home: PathBuf,
    pub isolated: bool,
}
#[derive(Clone)]
pub struct Runtime {
    pub layout: Layout,
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub path: OsString,
    no_open: Arc<OnceCell<bool>>,
}
fn paths() -> Vec<PathBuf> {
    let mut dirs = vec![];
    if cfg!(windows) {
        for (key, sub) in [
            ("NVM_SYMLINK", ""),
            ("ProgramFiles", "nodejs"),
            ("APPDATA", "npm"),
        ] {
            if let Some(s) = env::var_os(key) {
                dirs.push(PathBuf::from(s).join(sub))
            }
        }
    } else {
        dirs.extend([PathBuf::from("/opt/homebrew/bin"), "/usr/local/bin".into()])
    }
    dirs.extend(
        env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|d| !d.as_os_str().is_empty()),
    );
    dirs
}
pub fn resolve(command: &str, dirs: &[PathBuf], windows: bool) -> PathBuf {
    let p = Path::new(command);
    if p.is_absolute() || command.contains(['/', '\\']) {
        return std::path::absolute(p).unwrap_or(p.into());
    }
    let suffixes: &[&str] = if windows && p.extension().is_none() {
        &[".cmd", ".exe", ".bat", ""]
    } else {
        &[""]
    };
    for dir in dirs {
        for suffix in suffixes {
            let path = dir.join(format!("{command}{suffix}"));
            if path.is_file() {
                return path;
            }
        }
    }
    p.into()
}
impl Runtime {
    pub fn new(layout: Layout, command: &str) -> Result<Self> {
        let mut dirs = paths();
        let parts = parse(command)?;
        let (executable, args, known) = if command.trim() == DEFAULT {
            (
                layout.resources.join(if cfg!(windows) {
                    "dsh-runner/dsh.cmd"
                } else {
                    "dsh-runner/dsh"
                }),
                vec![],
                None,
            )
        } else {
            (
                resolve(&parts[0], &dirs, cfg!(windows)),
                parts[1..].to_vec(),
                infer(&parts),
            )
        };
        if executable.is_absolute()
            && let Some(d) = executable.parent()
        {
            dirs.insert(0, d.into())
        }
        dirs.insert(0, layout.resources.join("plugin-tools"));
        let mut seen = HashSet::new();
        dirs.retain(|s| seen.insert(s.clone()));
        Ok(Self {
            executable,
            args,
            path: env::join_paths(dirs).map_err(|_| Error::Start)?,
            layout,
            no_open: Arc::new(OnceCell::new_with(known)),
        })
    }
    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.executable);
        c.args(&self.args)
            .env_clear()
            .envs(env::vars_os().filter(|(k, _)| !k.eq_ignore_ascii_case("path")))
            .env("PATH", &self.path)
            .env("DSH_HOME", &self.layout.dsh_home)
            .env("DSH_TUNNEL_PNPM_PATH", {
                let installed = self.layout.resources.join("pnpm/bin/pnpm.cjs");
                let source = self
                    .layout
                    .resources
                    .join("../node_modules/pnpm/bin/pnpm.cjs");
                if !installed.exists() && source.is_file() {
                    source
                } else {
                    installed
                }
            })
            .current_dir(&self.layout.home);
        if self.layout.isolated {
            c.env("DSH_TELEMETRY_DISABLED", "1")
                .env("HOME", &self.layout.home)
                .env("USERPROFILE", &self.layout.home)
                .env("npm_config_cache", self.layout.home.join(".npm"));
        }
        c
    }
    pub async fn supports_no_open(&self) -> bool {
        *self
            .no_open
            .get_or_try_init(|| async {
                let o = process::run(
                    self.command().arg("--version"),
                    None,
                    Duration::from_secs(5),
                    8192,
                )
                .await
                .map_err(|_| ())?;
                if !o.status.success() {
                    return Err(());
                }
                supports(&String::from_utf8_lossy(&o.stdout)).ok_or(())
            })
            .await
            .unwrap_or(&false)
    }
    pub async fn web(&self, p: u16) -> Command {
        let mut c = self.command();
        c.args(["web", "--port", &p.to_string()]);
        if self.supports_no_open().await {
            c.arg("--no-open");
        }
        c
    }
}
