mod algorithms_command;
mod campaign_command;
mod commands_manifest;
mod connect;
mod dashboard;
mod earnings;
mod experiments_command;
mod kept_commands;
mod library;
mod mcp;
mod pipelines_command;
mod playbook;
mod rules;
mod sessions_command;
mod supervisor_command;
mod tray_keeper;
mod update_command;
mod wallet;
mod why;

use clap::{Args, CommandFactory as _, Parser, Subcommand};
use forager_app_core::cli_path;
use forager_app_core::ipc_client::AppClient;
use forager_core::{daemon, supervisor};
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

const NO_TERMINAL: &str = "The terminal UI needs a terminal. Run `forager start --headless` to mine and `forager status` to follow it.";

#[derive(Parser)]
#[command(name = "forager", version, about = "OpenForage's own agent")]
struct Cli {
    /// Browse saved sessions or resume one directly (agent id or export file).
    #[arg(long, num_args = 0..=1, default_missing_value = "")]
    resume: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    Start(StartArgs),
    Stop(StopArgs),
    Status(StatusArgs),
    #[command(subcommand)]
    Tools(ToolsCommand),
    Mcp,
    #[command(subcommand)]
    Threads(ThreadsCommand),
    #[command(subcommand)]
    Playbook(playbook::PlaybookCommand),
    Connect(ConnectArgs),
    Settings(SettingsArgs),
    Doctor(DoctorArgs),
    Shutdown(ShutdownArgs),
    Earnings(JsonFlag),
    Why(why::WhyArgs),
    Rules(rules::RulesArgs),
    #[command(subcommand)]
    Wallet(wallet::WalletCommand),
    Dashboard(JsonFlag),
    #[command(subcommand)]
    Library(library::LibraryCommand),
    Supervisor(supervisor_command::SupervisorArgs),
    Experiments(experiments_command::ExperimentsArgs),
    Algorithms(algorithms_command::AlgorithmsArgs),
    Pipelines(pipelines_command::PipelinesArgs),
    Campaign(campaign_command::CampaignArgs),
    Update(update_command::UpdateArgs),
    /// Inspect or install the version-locked `forager` CLI onto user PATH.
    #[command(name = "cli-path")]
    CliPath(CliPathArgs),
    /// Run the native low-RAM system tray keeper while Desktop hibernates.
    TrayKeeper(tray_keeper::TrayKeeperArgs),
    Agents(sessions_command::AgentsArgs),
    Attach(sessions_command::AttachArgs),
    Schedule(sessions_command::ScheduleArgs),
    /// Kept library command: write settings.yaml and prepare the data directory.
    Init(kept_commands::KeptArgs),
    /// Kept library command: register this machine's wallet with the server.
    Register(kept_commands::KeptArgs),
    /// Kept library command: register, list, emit or remove event callbacks.
    Callbacks(kept_commands::KeptArgs),
    /// Kept library command: serve the local inspection workbench on loopback.
    Serve(kept_commands::KeptArgs),
    /// Kept library command: install, start, stop or inspect the OS service wrapper.
    Local(kept_commands::KeptArgs),
    #[command(name = "commands-json", hide = true)]
    CommandsJson(commands_manifest::CommandsJsonArgs),
}

#[derive(Args)]
struct CliPathArgs {
    /// Action: `status` (default) or `install`.
    action: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ShutdownArgs {
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct DoctorArgs {
    #[arg(long)]
    fix: bool,
    #[arg(long = "data-dir")]
    data_dir: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct SettingsArgs {
    action: Option<String>,
    pairs: Vec<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ConnectArgs {
    provider: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum ThreadsCommand {
    List(JsonFlag),
    Start(ThreadsStartArgs),
    Stop(ThreadArg),
    Scale(ThreadsScaleArgs),
    Pause(RequiredThreadArg),
    Resume(RequiredThreadArg),
    Inspect(RequiredThreadArg),
}

#[derive(Args)]
struct ThreadsScaleArgs {
    threads: Option<u32>,
    #[arg(long = "set")]
    set: Vec<String>,
    #[arg(long)]
    hypothesis: Option<String>,
    #[arg(long)]
    direct: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct JsonFlag {
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ThreadsStartArgs {
    #[arg(long)]
    threads: Option<u32>,
    #[arg(long)]
    template: Option<String>,
    #[arg(long)]
    hypothesis: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ThreadArg {
    id: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct RequiredThreadArg {
    id: String,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum ToolsCommand {
    List(ToolsListArgs),
    Call(ToolsCallArgs),
}

#[derive(Args)]
struct ToolsListArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ToolsCallArgs {
    tool: String,
    args: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct StartArgs {
    #[arg(long)]
    headless: bool,
    #[arg(long, value_delimiter = ',')]
    miners: Vec<String>,
    #[arg(long)]
    budget: Option<f64>,
    #[arg(long = "model")]
    models: Vec<String>,
    #[arg(long)]
    cpu: Option<u32>,
    #[arg(long)]
    memory: Option<f64>,
    #[arg(long)]
    split: Option<String>,
    #[arg(long = "accept-terms")]
    accept_terms: bool,
    #[arg(long)]
    rules: Option<String>,
    #[arg(long = "data-dir")]
    data_dir: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct StopArgs {
    #[arg(long, value_delimiter = ',')]
    miners: Vec<String>,
    #[arg(long = "data-dir")]
    data_dir: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct StatusArgs {
    #[arg(long = "data-dir")]
    data_dir: Option<String>,
    #[arg(long)]
    json: bool,
    #[arg(long)]
    follow: bool,
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Some(Command::Init(args)) => kept_commands::run("init", &args.args),
        Some(Command::Register(args)) => kept_commands::run("register", &args.args),
        Some(Command::Callbacks(args)) => kept_commands::run("callbacks", &args.args),
        Some(Command::Serve(args)) => kept_commands::run("serve", &args.args),
        Some(Command::Local(args)) => kept_commands::run("local", &args.args),
        None if cli.resume.is_some() => sessions_command::run_resume(cli.resume.as_deref()).code(),
        other => run(other).code(),
    };
    std::process::exit(code);
}

fn run(command: Option<Command>) -> Exit {
    match command {
        None => terminal_ui(),
        Some(Command::Start(args)) => start(&args),
        Some(Command::Stop(args)) => stop(&args),
        Some(Command::Status(args)) if args.follow => follow(&args),
        Some(Command::Status(args)) => invoke(
            "status",
            json!({"data_dir": args.data_dir}),
            args.json,
            status_line,
        ),
        Some(Command::Tools(ToolsCommand::List(args))) => tools_list(args.json),
        Some(Command::Tools(ToolsCommand::Call(args))) => tools_call(&args),
        Some(Command::Mcp) => mcp::serve(),
        Some(Command::Threads(command)) => threads(command),
        Some(Command::Playbook(command)) => playbook::run(command),
        Some(Command::Settings(args)) => settings(&args),
        Some(Command::Doctor(args)) => doctor(&args),
        Some(Command::Shutdown(args)) => shutdown(args.force),
        Some(Command::Earnings(args)) => earnings::run(args.json),
        Some(Command::Why(args)) => why::run(&args),
        Some(Command::Rules(args)) => rules::run(&args),
        Some(Command::Wallet(command)) => wallet::run(command),
        Some(Command::Dashboard(args)) => dashboard::run(args.json),
        Some(Command::Library(command)) => library::run(&command),
        Some(Command::Supervisor(args)) => supervisor_command::run(&args),
        Some(Command::Experiments(args)) => experiments_command::run(&args),
        Some(Command::Algorithms(args)) => algorithms_command::run(&args),
        Some(Command::Pipelines(args)) => pipelines_command::run(&args),
        Some(Command::Campaign(args)) => campaign_command::run(&args),
        Some(Command::Update(args)) => update_command::run(&args),
        Some(Command::CliPath(args)) => cli_path_command(&args),
        Some(Command::TrayKeeper(args)) => tray_keeper::run(&args),
        Some(Command::Agents(args)) => sessions_command::run_agents(&args),
        Some(Command::Attach(args)) => sessions_command::run_attach(&args),
        Some(Command::Schedule(args)) => sessions_command::run_schedule(&args),
        Some(Command::CommandsJson(args)) => commands_manifest::run(&Cli::command(), &args),
        Some(
            Command::Init(_)
            | Command::Register(_)
            | Command::Callbacks(_)
            | Command::Serve(_)
            | Command::Local(_),
        ) => unreachable!("kept library commands dispatch in main"),
        Some(Command::Connect(args)) => match connect::connect(args.provider.as_deref()) {
            Ok(value) => {
                println!("{value}");
                Exit::Done
            }
            Err(failure) => fail(&failure, args.json),
        },
    }
}

fn attached() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn terminal_ui() -> Exit {
    if attached() {
        return forager_tui::run();
    }
    eprintln!("{NO_TERMINAL}");
    Exit::NeedsAction
}

fn shutdown(force: bool) -> Exit {
    let tray_keeper_stopped = tray_keeper::stop_if_running(force);
    let library_stopped = AppClient::call_one_shot("forager.stop", json!({}))
        .is_ok_and(|res| res.is_ok());
    let daemon = match daemon::stop(force) {
        Ok(stopped) => stopped,
        Err(error @ daemon::DaemonError::Waking) => {
            return fail(&Failure::new("needs_action", &error.to_string()), false);
        }
        Err(error) => return fail(&Failure::new("failed", &error.to_string()), false),
    };
    match supervisor::stop() {
        Ok(supervisor) => {
            println!(
                "{}",
                json!({
                    "status": "shut down",
                    "library_stopped": library_stopped,
                    "daemon_stopped": daemon,
                    "supervisor_stopped": supervisor,
                    "tray_keeper_stopped": tray_keeper_stopped
                })
            );
            Exit::Done
        }
        Err(error) => fail(&Failure::new("failed", &error.to_string()), false),
    }
}

fn doctor(args: &DoctorArgs) -> Exit {
    let report = match AppClient::call_one_shot(
        "doctor.run",
        json!({"data_dir": args.data_dir, "fix": args.fix}),
    ) {
        Err(error) => return fail(&Failure::new("needs_action", &error.to_string()), args.json),
        Ok(Err(failure)) => return fail(&failure, args.json),
        Ok(Ok(report)) => report,
    };
    if args.json {
        println!("{report}");
    } else {
        println!("{}", doctor_text(&report));
    }
    doctor_exit(&report)
}

fn doctor_exit(report: &Value) -> Exit {
    let failed = |name: &str| {
        report["checks"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|check| check["name"] == name && check["status"] != "ok")
    };
    if failed("server") {
        return Exit::ServerUnavailable;
    }
    if report["problems"].as_u64().unwrap_or(0) > 0 {
        return Exit::NeedsAction;
    }
    Exit::Done
}

fn doctor_text(report: &Value) -> String {
    let mut lines: Vec<String> = report["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|check| {
            let action = check["reason"]["action"]
                .as_str()
                .map_or_else(Default::default, |action| format!(" ({action})"));
            format!(
                "{:<6} {:<9} {}{}",
                text(check, &["status"]),
                text(check, &["name"]),
                text(check, &["detail"]),
                action
            )
        })
        .collect();
    match report["problems"].as_u64().unwrap_or(0) {
        0 => lines.push("Every check passes.".to_owned()),
        1 => lines.push("1 problem; it needs you.".to_owned()),
        count => lines.push(format!("{count} problems; they need you.")),
    }
    lines.join("\n")
}

fn settings(args: &SettingsArgs) -> Exit {
    match args.action.as_deref().unwrap_or("show") {
        "show" => invoke("settings.read", json!({}), args.json, pretty),
        "defaults" => invoke("settings.defaults", json!({}), args.json, pretty),
        "set" => settings_set(args),
        other => fail(
            &Failure::new(
                "bad_input",
                &format!("forager settings takes show, set or defaults, not {other}"),
            ),
            args.json,
        ),
    }
}

fn settings_set(args: &SettingsArgs) -> Exit {
    let mut pairs = serde_json::Map::new();
    for pair in &args.pairs {
        let Some((key, value)) = pair.split_once('=') else {
            return fail(
                &Failure::new("bad_input", &format!("{pair} is not key=value")),
                args.json,
            );
        };
        pairs.insert(key.to_owned(), Value::String(value.to_owned()));
    }
    if pairs.is_empty() {
        return fail(
            &Failure::new(
                "bad_input",
                "forager settings set takes one or more key=value",
            ),
            args.json,
        );
    }
    let confirmed = pairs
        .get("budget.owner_cap_usd")
        .and_then(Value::as_str)
        .is_some_and(confirm_owner_cap)
        || pairs
            .get("sharing")
            .and_then(Value::as_str)
            .filter(|val| matches!(val.to_ascii_lowercase().as_str(), "on" | "true"))
            .is_some_and(|_| confirm_sharing());
    invoke(
        "settings.set",
        json!({"pairs": pairs, "confirmed": confirmed}),
        args.json,
        pretty,
    )
}

fn confirm_sharing() -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("Turn consented contributor data sharing back on? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok()
        && matches!(answer.trim(), "y" | "Y" | "yes")
}

fn confirm_owner_cap(amount: &str) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!(
        "Set the owner cap, the most all agents may spend on models in a day, to ${amount}? [y/N] "
    );
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok()
        && matches!(answer.trim(), "y" | "Y" | "yes")
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

fn threads(command: ThreadsCommand) -> Exit {
    match command {
        ThreadsCommand::List(args) => invoke("threads.list", json!({}), args.json, threads_table),
        ThreadsCommand::Start(args) => invoke(
            "threads.start",
            json!({"threads": args.threads.unwrap_or(1), "template": args.template.as_deref().unwrap_or("genetic"), "hypothesis": args.hypothesis}),
            args.json,
            Value::to_string,
        ),
        ThreadsCommand::Stop(args) => invoke(
            "threads.stop",
            json!({"id": args.id}),
            args.json,
            Value::to_string,
        ),
        ThreadsCommand::Scale(args) => threads_scale(&args),
        ThreadsCommand::Pause(args) => invoke(
            "threads.pause",
            json!({"id": args.id}),
            args.json,
            Value::to_string,
        ),
        ThreadsCommand::Resume(args) => invoke(
            "threads.resume",
            json!({"id": args.id}),
            args.json,
            Value::to_string,
        ),
        ThreadsCommand::Inspect(args) => invoke(
            "threads.inspect",
            json!({"id": args.id}),
            args.json,
            pretty,
        ),
    }
}

fn threads_scale(args: &ThreadsScaleArgs) -> Exit {
    let mut cfg = serde_json::Map::new();
    for pair in &args.set {
        let Some((key, raw)) = pair.split_once('=') else {
            return fail(
                &Failure::new("bad_input", &format!("{pair} is not key=value")),
                args.json,
            );
        };
        let parsed = serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.to_owned()));
        cfg.insert(key.to_owned(), parsed);
    }
    let settings = if cfg.is_empty() {
        Value::Null
    } else {
        Value::Object(cfg)
    };
    invoke(
        "threads.scale",
        json!({
            "threads": args.threads,
            "settings": settings,
            "hypothesis": args.hypothesis,
            "direct": args.direct,
        }),
        args.json,
        pretty,
    )
}

fn threads_table(value: &Value) -> String {
    let rows: Vec<String> = value["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|thread| {
            format!(
                "{:<4} {:<8} tried {:<8} evaluated {:<8} last {}",
                text(thread, &["id"]),
                text(thread, &["state"]),
                thread["tried"],
                thread["evaluated"],
                text(thread, &["last_activity"])
            )
        })
        .collect();
    if rows.is_empty() {
        return "no search threads are running".to_owned();
    }
    rows.join("\n")
}

fn follow(args: &StatusArgs) -> Exit {
    if args.json {
        return fail(
            &Failure::new(
                "bad_input",
                "--follow is a live view and cannot be combined with --json",
            ),
            true,
        );
    }
    let client = AppClient::person_local();
    loop {
        match client.call_tool("status", json!({"data_dir": args.data_dir})) {
            Ok(Ok(value)) => println!("{}", status_line(&value)),
            Ok(Err(failure)) => return fail(&failure, false),
            Err(error) => return fail(&Failure::new("needs_action", &error.to_string()), false),
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn tools_call(args: &ToolsCallArgs) -> Exit {
    let parsed = serde_json::from_str::<Value>(args.args.as_deref().unwrap_or("{}"));
    match parsed {
        Ok(value) if value.is_object() => invoke(
            "tools.call",
            json!({"tool": args.tool, "args": value}),
            true,
            |_| String::new(),
        ),
        _ => fail(
            &Failure::new(
                "bad_input",
                "the tool's arguments must be one JSON object, for example '{}'",
            ),
            true,
        ),
    }
}

fn tools_list(as_json: bool) -> Exit {
    if std::env::var("FORAGER_NO_TOOLS_CACHE").as_deref() != Ok("1")
        && let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let cached = dir.join("tools.json");
        if let Ok(raw) = std::fs::read_to_string(&cached) {
            if as_json {
                print!("{raw}");
                if !raw.ends_with('\n') {
                    println!();
                }
                return Exit::Done;
            }
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                println!("{}", tools_table(&val));
                return Exit::Done;
            }
        }
    }
    invoke("tools.list", json!({}), as_json, tools_table)
}

fn tools_table(value: &Value) -> String {
    let tools = value.as_array().map_or(&[][..], Vec::as_slice);
    let width = tools
        .iter()
        .map(|tool| text(tool, &["name"]).chars().count())
        .max()
        .unwrap_or_default();
    tools
        .iter()
        .map(|tool| {
            format!(
                "{:<width$} {:<6} {}",
                text(tool, &["name"]),
                text(tool, &["effect"]),
                text(tool, &["description"])
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn start(args: &StartArgs) -> Exit {
    if std::env::var("FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE").as_deref() != Ok("1") {
        match forager_core::pypi_upgrade::ensure_current(None, false, true) {
            Ok(val) if val["status"] == "upgraded" && !args.json => {
                eprintln!(
                    "forager: upgraded openforage {} -> {}",
                    val["from"].as_str().unwrap_or("none"),
                    val["to"].as_str().unwrap_or("?")
                );
            }
            Ok(val) if val["status"] == "rolled_back" && !args.json => {
                eprintln!(
                    "forager: openforage {} failed health probe; rolled back to {}",
                    val["attempted"].as_str().unwrap_or("?"),
                    val["restored"].as_str().unwrap_or("?")
                );
            }
            _ => {}
        }
    }
    if let Err(error) = supervisor::ensure() {
        return fail(&Failure::new("needs_action", &error.to_string()), args.json);
    }
    if let Err(error) = daemon::ensure() {
        return fail(&Failure::new("needs_action", &error.to_string()), args.json);
    }
    let started = invoke(
        "forager.start",
        json!({
            "miners": args.miners,
            "budget": args.budget,
            "models": args.models,
            "cpu": args.cpu,
            "memory": args.memory,
            "split": args.split,
            "accept_terms": args.accept_terms,
            "rules_dir": args.rules,
            "data_dir": args.data_dir,
        }),
        args.json,
        start_line,
    );
    if started == Exit::Done && !(args.headless || args.json) && attached() {
        return forager_tui::run();
    }
    started
}

fn stop(args: &StopArgs) -> Exit {
    invoke(
        "forager.stop",
        json!({"miners": args.miners, "data_dir": args.data_dir}),
        args.json,
        stop_line,
    )
}

fn invoke(name: &str, args: Value, as_json: bool, line: fn(&Value) -> String) -> Exit {
    finish(
        AppClient::call_one_shot(name, args),
        as_json,
        line,
    )
}

fn finish(
    outcome: Result<Result<Value, Failure>, forager_core::KernelError>,
    as_json: bool,
    line: fn(&Value) -> String,
) -> Exit {
    match outcome {
        Err(error) => fail(&Failure::new("needs_action", &error.to_string()), as_json),
        Ok(Err(failure)) => fail(&failure, as_json),
        Ok(Ok(value)) => {
            if as_json {
                println!("{value}");
            } else {
                println!("{}", line(&value));
            }
            Exit::Done
        }
    }
}

fn fail(failure: &Failure, as_json: bool) -> Exit {
    if as_json {
        println!(
            "{}",
            json!({"status": "error", "kind": failure.kind, "reason": failure.message})
        );
    } else {
        eprintln!("forager: {}", failure.message);
    }
    Exit::from_kind(&failure.kind)
}

fn text<'a>(value: &'a Value, path: &[&str]) -> &'a str {
    path.iter()
        .try_fold(value, |node, key| node.get(key))
        .and_then(Value::as_str)
        .unwrap_or("—")
}

fn start_line(value: &Value) -> String {
    let hardware = &value["hardware"];
    let mut lines = vec![
        format!(
            "✓ wallet {} (~/.openforage/data/wallet.key)",
            text(value, &["wallet"])
        ),
        "✓ register done · no invite code needed".to_owned(),
        if value["sharing"]["on"].as_bool() == Some(false) {
            "✓ terms accepted · contributor stats sharing off (opt-out)".to_owned()
        } else {
            "✓ terms accepted · contributor stats sharing on (opt out any time in settings)".to_owned()
        },
    ];
    if let Some(done) = value["data_download_progress"]["completed_bytes"].as_f64() {
        let total = value["data_download_progress"]["total_bytes"]
            .as_f64()
            .unwrap_or(0.0);
        lines.push(format!(
            "… data {:.1} of {:.1} GB · resumes after a crash",
            done / 1e9,
            total / 1e9
        ));
    }
    lines.push(format!(
        "✓ signals {} · {} search threads · set for this machine: {} of {} cores, {} of {} GB",
        text(value, &["miners", "signals", "state"]),
        value["miners"]["signals"]["threads"].as_u64().unwrap_or(0),
        hardware["cpu_cores"].as_u64().unwrap_or(0),
        hardware["cpu_cores_total"].as_u64().unwrap_or(0),
        hardware["memory_gb"].as_u64().unwrap_or(0),
        hardware["memory_gb_total"].as_u64().unwrap_or(0),
    ));
    lines.push("– views coming soon".to_owned());
    lines.push(model_line(value));
    lines.push("Mining in the background. Check with: forager status --json".to_owned());
    lines.join("\n")
}

fn model_line(value: &Value) -> String {
    let no_key = value["warnings"].as_array().is_some_and(|found| {
        found
            .iter()
            .any(|warning| warning["cause"] == "no_model_key")
    });
    if no_key {
        return "! model no model key: no agent steers the search yet (set OPENROUTER_API_KEY, then run start again)".to_owned();
    }
    let named = value["providers"]
        .as_array()
        .and_then(|names| names.first())
        .and_then(Value::as_str)
        .unwrap_or("connected");
    format!("✓ model {named}")
}

fn status_line(value: &Value) -> String {
    let running = value.get("running").and_then(Value::as_bool) == Some(true);
    let mut lines = vec![format!(
        "forager {} · wallet {} · signals {} · views {}",
        if running { "running" } else { "stopped" },
        text(value, &["wallet"]),
        text(value, &["miners", "signals", "state"]),
        text(value, &["miners", "views", "state"]),
    )];
    lines.extend(
        value["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .map(warning_line),
    );
    lines.join("\n")
}

fn warning_line(warning: &Value) -> String {
    let mark = match warning["level"].as_str() {
        Some("error") => "✕",
        Some("warning") => "!",
        _ => "○",
    };
    format!("{mark} {}", warning["text"].as_str().unwrap_or_default())
}

fn stop_line(value: &Value) -> String {
    format!("forager {}", text(value, &["status"]))
}

fn cli_path_command(args: &CliPathArgs) -> Exit {
    let action = args.action.as_deref().unwrap_or("status");
    let outcome = match action {
        "status" => Ok(cli_path::status()),
        "install" => cli_path::install().map_err(|msg| Failure::new("needs_action", &msg)),
        other => Err(Failure::new(
            "bad_input",
            &format!("unknown cli-path action `{other}`; expected `status` or `install`"),
        )),
    };
    match outcome {
        Ok(st) => {
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string(&st).unwrap_or_else(|_| "{}".to_owned())
                );
            } else {
                println!(
                    "forager cli-path: state={} link={} ready={} on_path={} version={}",
                    st.state,
                    st.link_path,
                    st.ready,
                    st.dir_on_path,
                    st.installed_version.as_deref().unwrap_or("not installed")
                );
                if !st.dir_on_path {
                    println!("hint: {}", st.shell_hint);
                }
            }
            Exit::Done
        }
        Err(failure) => fail(&failure, args.json),
    }
}
