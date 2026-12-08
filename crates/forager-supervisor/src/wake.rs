use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use forager_core::ipc::IpcStream;
use forager_core::python::{apply_runtime_env, resolve_python};
use forager_core::sandbox::{Plan, Sandbox};
use serde_json::{Value, json};

const TURN_MODULE: &str = "forager_runtime.turn";
const PROBE: &str = r#"
import json, os, socket
home = os.environ["FORAGER_HOME"]
def readable(path):
    try:
        with open(path, "rb") as handle:
            handle.read(1)
        return True
    except OSError:
        return False
def network():
    try:
        socket.create_connection(("1.1.1.1", 443), timeout=3).close()
        return True
    except OSError:
        return False
def reachable(path):
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        client.connect(path)
        return True
    except OSError:
        return False
    finally:
        client.close()
def writable(folder):
    try:
        with open(os.path.join(folder, ".sandbox-check"), "w") as handle:
            handle.write("ok")
        return True
    except OSError:
        return False
print(json.dumps({
    "model_keys_visible": os.path.exists(os.path.join(home, "auth")),
    "spend_ledger_readable": readable(os.path.join(home, "spend_ledger.jsonl")),
    "home_folder_entries": sorted(os.listdir(os.path.dirname(home))),
    "network_reachable": network(),
    "main_socket_reachable": reachable(os.path.join(home, "sock", "supervisor.sock")),
    "own_channel_reachable": reachable(os.environ.get("FORAGER_SUPERVISOR_SOCKET", "")),
    "playbook_writable": writable(os.path.join(home, "playbook")),
    "views_writable": writable(os.path.join(home, "views")),
    "run_writable": writable(os.path.join(home, "run")),
    "own_folder_writable": writable(os.environ["HOME"]),
}))
"#;
const AGENTS: [&str; 3] = ["lead", "signals", "views"];

struct Wake {
    agent: String,
    effects: String,
    reason: String,
}

/// Runs one wake of an agent: inside the sandbox when it can start here, else directly, as the settings allow.
pub(crate) fn run(home: &Path, args: &[String]) -> ExitCode {
    let wake = match parse(args) {
        Ok(wake) => wake,
        Err(message) => {
            eprintln!("forager-supervisor wake: {message}");
            return ExitCode::from(2);
        }
    };
    let (opener, channel) = match open_channel(home, &wake.agent) {
        Ok(opened) => opened,
        Err(message) => {
            eprintln!("forager-supervisor wake: {message}");
            return ExitCode::from(1);
        }
    };
    let python = resolve_python();
    let program = vec![
        python.clone(),
        "-m".to_owned(),
        TURN_MODULE.to_owned(),
        "--agent".to_owned(),
        wake.agent.clone(),
        "--effects".to_owned(),
        wake.effects.clone(),
        "--wake".to_owned(),
        wake.reason.clone(),
    ];
    let command = match Sandbox::find() {
        Ok(sandbox) => {
            eprintln!("forager-supervisor wake: sandbox on");
            match plan(home, &wake.agent, &python, Some(&channel)) {
                Ok(plan) => sandbox.command(&plan, &program),
                Err(error) => {
                    eprintln!(
                        "forager-supervisor wake: the agent's folders cannot be prepared: {error}"
                    );
                    return ExitCode::from(1);
                }
            }
        }
        Err(reason) => {
            eprintln!("forager-supervisor wake: sandbox off ({reason}); self-editing stays off");
            direct(&program, &wake.agent, &channel)
        }
    };
    let exit = finish(command);
    drop(opener);
    exit
}

/// Asks the supervisor for this wake's own socket and keeps the asking connection open for the wake's life: the socket closes with it.
fn open_channel(home: &Path, agent: &str) -> Result<(IpcStream, PathBuf), String> {
    let main = forager_core::supervisor::socket_in(home);
    let unanswered = |error: std::io::Error| {
        format!(
            "the supervisor does not answer at {}, so the wake cannot start: {error}",
            main.display()
        )
    };
    let mut stream = IpcStream::connect(&main).map_err(unanswered)?;
    let call = json!({"id": 1, "call": "wake.open", "args": {"agent": agent}});
    writeln!(stream, "{call}").map_err(unanswered)?;
    stream.flush().map_err(unanswered)?;
    let mut line = String::new();
    BufReader::new(stream.try_clone().map_err(unanswered)?)
        .read_line(&mut line)
        .map_err(unanswered)?;
    let reply: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
    let socket = reply["value"]["socket"].as_str().ok_or_else(|| {
        format!(
            "the supervisor did not open a channel for {agent}: {}",
            line.trim()
        )
    })?;
    Ok((stream, PathBuf::from(socket)))
}

/// Runs a fixed probe inside the sandbox an agent's wake gets, and prints what it can and cannot reach.
pub(crate) fn check(home: &Path) -> ExitCode {
    let sandbox = match Sandbox::find() {
        Ok(sandbox) => sandbox,
        Err(reason) => {
            eprintln!("forager-supervisor sandbox-check: sandbox off ({reason})");
            return ExitCode::from(3);
        }
    };
    let (opener, channel) = match open_channel(home, "signals") {
        Ok(opened) => opened,
        Err(message) => {
            eprintln!("forager-supervisor sandbox-check: {message}");
            return ExitCode::from(1);
        }
    };
    let python = resolve_python();
    match plan(home, "signals", &python, Some(&channel)) {
        Ok(plan) => {
            let exit = finish(sandbox.command(&plan, &[python, "-c".to_owned(), PROBE.to_owned()]));
            drop(opener);
            exit
        }
        Err(error) => {
            eprintln!(
                "forager-supervisor sandbox-check: the agent's folders cannot be prepared: {error}"
            );
            ExitCode::from(1)
        }
    }
}

fn finish(mut command: Command) -> ExitCode {
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => ExitCode::from(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1)),
        Err(error) => {
            eprintln!("forager-supervisor wake: the wake could not start: {error}");
            ExitCode::from(1)
        }
    }
}

fn direct(program: &[String], agent: &str, channel: &Path) -> Command {
    let mut command = Command::new(&program[0]);
    apply_runtime_env(&mut command);
    command
        .args(&program[1..])
        .env("FORAGER_AGENT", agent)
        .env("FORAGER_SUPERVISOR_SOCKET", channel);
    command
}

fn plan(home: &Path, agent: &str, python: &str, channel: Option<&Path>) -> std::io::Result<Plan> {
    let own = home.join("agents").join(agent);
    let sessions = home.join("sessions").join(agent);
    let messages = home.join("messages");
    let playbook = home.join("playbook");
    let views = home.join("views");
    for folder in [&own, &sessions, &messages, &playbook, &views] {
        std::fs::create_dir_all(folder)?;
    }
    let mut read_only = vec![home.join("settings.toml"), playbook];
    read_only.extend(python_root(python));
    read_only.extend(python_paths());
    read_only.retain(|path| path.exists());
    let mut env = vec![
        ("HOME".to_owned(), own.display().to_string()),
        ("FORAGER_HOME".to_owned(), home.display().to_string()),
        ("FORAGER_AGENT".to_owned(), agent.to_owned()),
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("LANG".to_owned(), "C.UTF-8".to_owned()),
        (
            "PYTHONPATH".to_owned(),
            std::env::var("PYTHONPATH").unwrap_or_default(),
        ),
    ];
    read_only.push(home.join("run"));
    read_only.extend(["AGENTS.md", "rules", "skills"].map(|name| home.join(name)));
    read_only.retain(|path| path.exists());
    let mut writable = vec![own, sessions, messages];
    if agent == "views" {
        writable.push(views);
    } else {
        read_only.push(views);
    }
    if let Some(channel) = channel {
        env.push((
            "FORAGER_SUPERVISOR_SOCKET".to_owned(),
            channel.display().to_string(),
        ));
        writable.extend(channel.parent().map(Path::to_path_buf));
    }
    Ok(Plan {
        read_only,
        writable,
        masked: Vec::new(),
        env,
    })
}

pub(crate) fn python_root(python: &str) -> Option<PathBuf> {
    let path = Path::new(python);
    let root = path.parent()?.parent()?;
    root.join("pyvenv.cfg")
        .is_file()
        .then(|| root.to_path_buf())
}

pub(crate) fn python_paths() -> Vec<PathBuf> {
    std::env::var_os("PYTHONPATH")
        .map_or_else(Default::default, |value| std::env::split_paths(&value).collect())
}

fn parse(args: &[String]) -> Result<Wake, String> {
    let mut wake = Wake {
        agent: "signals".to_owned(),
        effects: "read".to_owned(),
        reason: "heartbeat".to_owned(),
    };
    let mut pairs = args.chunks(2);
    while let Some([flag, value]) = pairs.next() {
        match flag.as_str() {
            "--agent" => wake.agent.clone_from(value),
            "--effects" => wake.effects.clone_from(value),
            "--wake" => wake.reason.clone_from(value),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    if args.len() % 2 == 1 {
        return Err("every flag takes one value".to_owned());
    }
    if !AGENTS.contains(&wake.agent.as_str()) {
        return Err("--agent is lead, signals or views".to_owned());
    }
    Ok(wake)
}
