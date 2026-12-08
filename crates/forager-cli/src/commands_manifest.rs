use std::fs;
use std::path::PathBuf;

use clap::{Args, Command};
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

#[derive(Args)]
pub struct CommandsJsonArgs {
    /// Write commands.json to this path instead of stdout.
    #[arg(long)]
    out: Option<PathBuf>,
}

pub fn run(root: &Command, args: &CommandsJsonArgs) -> Exit {
    let mut commands = Vec::new();
    collect(root, "", &mut commands);
    let doc = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "commands": commands,
    });
    let text = match serde_json::to_string_pretty(&doc) {
        Ok(s) => format!("{s}\n"),
        Err(error) => return crate::fail(&Failure::new("failed", &error.to_string()), true),
    };
    if let Some(path) = &args.out {
        if let Err(error) = fs::write(path, &text) {
            return crate::fail(
                &Failure::new("needs_action", &format!("{}: {error}", path.display())),
                false,
            );
        }
    } else {
        print!("{text}");
    }
    Exit::Done
}

fn collect(cmd: &Command, prefix: &str, out: &mut Vec<Value>) {
    for sub in cmd.get_subcommands() {
        let name = sub.get_name();
        if name == "help" || name == "commands-json" {
            continue;
        }
        let verb = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix} {name}")
        };
        let flags: Vec<String> = sub
            .get_arguments()
            .filter_map(|arg| arg.get_long().map(|long| format!("--{long}")))
            .collect();
        out.push(json!({"verb": verb, "flags": flags}));
        if sub.has_subcommands() {
            collect(sub, &verb, out);
        }
    }
}
