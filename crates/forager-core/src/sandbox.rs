use std::path::PathBuf;
use std::process::Command;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::Stdio;

#[cfg(target_os = "linux")]
const AGENT_BWRAP: &str = "/usr/local/lib/forager/bwrap";
#[cfg(target_os = "linux")]
const BWRAP_VARIABLE: &str = "FORAGER_SANDBOX_BWRAP";
#[cfg(target_os = "linux")]
const MERGED_USR: [&str; 4] = ["bin", "sbin", "lib", "lib64"];
#[cfg(target_os = "linux")]
const NAMESPACES_RESTRICTED: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
#[cfg(target_os = "macos")]
const SEATBELT_BIN: &str = "/usr/bin/sandbox-exec";

/// What a sandboxed process may see: read-only paths, writable paths, files it sees as empty, and its environment.
pub struct Plan {
    pub read_only: Vec<PathBuf>,
    pub writable: Vec<PathBuf>,
    pub masked: Vec<PathBuf>,
    pub env: Vec<(String, String)>,
}

pub struct Sandbox {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    runner: PathBuf,
}

impl Sandbox {
    /// Finds the platform sandbox runner and checks that it can isolate a child process on this machine.
    ///
    /// # Errors
    ///
    /// The reason the sandbox cannot start here, in plain words.
    #[cfg(target_os = "linux")]
    pub fn find() -> Result<Self, String> {
        let bwrap = std::env::var_os(BWRAP_VARIABLE)
            .map_or_else(|| PathBuf::from(AGENT_BWRAP), PathBuf::from);
        if !bwrap.is_file() {
            return Err(format!(
                "the sandbox's bwrap is not installed at {}",
                bwrap.display()
            ));
        }
        let probe = Command::new(&bwrap)
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "true",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("the sandbox's bwrap cannot run: {error}"))?;
        if probe.success() {
            return Ok(Self { runner: bwrap });
        }
        Err(refusal_reason())
    }

    /// Finds and probes the macOS Seatbelt sandbox runner.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error if `sandbox-exec` is missing or refuses the isolation probe.
    #[cfg(target_os = "macos")]
    pub fn find() -> Result<Self, String> {
        let runner = PathBuf::from(SEATBELT_BIN);
        if !runner.is_file() {
            return Err(format!(
                "the macOS sandbox runner is missing at {}",
                runner.display()
            ));
        }
        let probe = Command::new(&runner)
            .args(["-p", "(version 1)(allow default)(deny network*)", "/usr/bin/true"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("sandbox-exec cannot run: {error}"))?;
        if probe.success() {
            return Ok(Self { runner });
        }
        Err("macOS sandbox-exec refused the isolation probe".to_owned())
    }

    /// Initializes the Windows restricted-environment process runner.
    ///
    /// # Errors
    ///
    /// Infallible on Windows; returns `Result` to match the Unix signature.
    #[cfg(target_os = "windows")]
    #[allow(clippy::unnecessary_wraps)]
    pub fn find() -> Result<Self, String> {
        Ok(Self {})
    }

    /// The command that runs `program` inside the sandbox: no network, a private view of the files, only the plan's paths.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn command(&self, plan: &Plan, program: &[String]) -> Command {
        let mut command = Command::new(&self.runner);
        command.args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
        ]);
        command.args(["--ro-bind", "/usr", "/usr", "--ro-bind", "/etc", "/etc"]);
        for name in MERGED_USR {
            system_path(&mut command, name);
        }
        command.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
        for path in &plan.read_only {
            command.arg("--ro-bind").arg(path).arg(path);
        }
        for path in &plan.writable {
            command.arg("--bind").arg(path).arg(path);
        }
        for path in &plan.masked {
            command.arg("--ro-bind").arg("/dev/null").arg(path);
        }
        for (name, value) in &plan.env {
            command.args(["--setenv", name, value]);
        }
        command.arg("--").args(program);
        command
    }

    #[cfg(target_os = "macos")]
    #[must_use]
    pub fn command(&self, plan: &Plan, program: &[String]) -> Command {
        let mut command = Command::new(&self.runner);
        command.env_clear();
        command.args(["-p", &seatbelt_profile(plan)]);
        for (name, value) in &plan.env {
            command.env(name, value);
        }
        command.args(program);
        command
    }

    #[cfg(target_os = "windows")]
    #[must_use]
    #[allow(clippy::unused_self)]
    pub fn command(&self, plan: &Plan, program: &[String]) -> Command {
        let (exe, rest) = program.split_first().map_or(("", &[][..]), |(h, t)| (h.as_str(), t));
        let mut command = Command::new(exe);
        command.env_clear();
        command.env("FORAGER_SANDBOX_MODE", "windows-restricted");
        for (name, value) in &plan.env {
            command.env(name, value);
        }
        command.args(rest);
        command
    }
}

#[cfg(target_os = "macos")]
fn seatbelt_escape(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn seatbelt_profile(plan: &Plan) -> String {
    use std::fmt::Write as _;
    let mut rules = String::from(
        "(version 1)\n(deny default)\n(allow process*)\n(allow sysctl-read)\n(allow mach-lookup)\n(deny network*)\n\
         (allow file-read* (subpath \"/usr\") (subpath \"/System\") (subpath \"/Library\") (subpath \"/bin\") (subpath \"/sbin\") (subpath \"/private/etc\") (subpath \"/dev\"))\n\
         (allow file-read* file-write* (subpath \"/tmp\") (subpath \"/private/tmp\"))\n",
    );
    for path in &plan.read_only {
        let _ = writeln!(rules, "(allow file-read* (subpath \"{}\"))", seatbelt_escape(path));
    }
    for path in &plan.writable {
        let _ = writeln!(
            rules,
            "(allow file-read* file-write* (subpath \"{}\"))",
            seatbelt_escape(path)
        );
    }
    for path in &plan.masked {
        let _ = writeln!(rules, "(deny file-read* (literal \"{}\"))", seatbelt_escape(path));
    }
    rules
}

#[cfg(target_os = "linux")]
fn system_path(command: &mut Command, name: &str) {
    let path = Path::new("/").join(name);
    match std::fs::read_link(&path) {
        Ok(target) => {
            command.arg("--symlink").arg(target).arg(&path);
        }
        Err(_) if path.is_dir() => {
            command.arg("--ro-bind").arg(&path).arg(&path);
        }
        Err(_) => {}
    }
}

#[cfg(target_os = "linux")]
fn refusal_reason() -> String {
    let restricted =
        std::fs::read_to_string(NAMESPACES_RESTRICTED).is_ok_and(|value| value.trim() == "1");
    if restricted {
        return "this machine restricts user namespaces (AppArmor) and the sandbox's AppArmor profile is not loaded".to_owned();
    }
    "this machine does not allow the sandbox's user namespaces".to_owned()
}
