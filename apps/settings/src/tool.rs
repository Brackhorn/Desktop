//! Asking the programs that do a page's work.

use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Without a window, whatever happens: a program too old to know the question can't open one instead of answering.
pub fn quiet(program: &str, args: &[&str], seconds: u32) -> Command {
    let mut c = Command::new("timeout");
    c.arg(seconds.to_string()).arg(program).args(args).env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// The last line that's JSON.
pub fn answer(mut c: Command, error: &str) -> Value {
    let said = c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    said.lines().rev().find_map(|l| serde_json::from_str::<Value>(l.trim()).ok().filter(Value::is_object)).unwrap_or_else(|| json!({ "error": error }))
}
