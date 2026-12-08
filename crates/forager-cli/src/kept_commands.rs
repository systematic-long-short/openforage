use std::process::{Command, Stdio};

use clap::Args;
use forager_core::python::{apply_runtime_env, resolve_python};

#[derive(Args)]
pub struct KeptArgs {
    /// Arguments passed verbatim to the openforage library CLI.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<String>,
}

/// Runs one of the five kept library commands (`init`, `register`, `callbacks`, `serve`, `local`)
/// directly through `python -m openforage.cli` and returns its exact exit code.
pub fn run(command: &str, args: &[String]) -> i32 {
    let python = resolve_python();
    let mut cmd = Command::new(&python);
    apply_runtime_env(&mut cmd);
    cmd.args(["-m", "openforage.cli", command])
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    match cmd.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!(
                "forager: could not start {python} for `forager {command}` ({error}); set FORAGER_PYTHON or run `forager update`"
            );
            3
        }
    }
}
