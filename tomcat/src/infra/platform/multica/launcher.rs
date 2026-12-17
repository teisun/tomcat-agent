//! Standalone Windows entry point, compiled by build.rs. No shell, model or ACP logic.
use std::{env, io, process};

fn main() -> io::Result<()> {
    // Resolve from our own location, never from Multica's task cwd, PATH or HOME.
    // <home>/.tomcat/integrations/multica/kiro-acp-<hash>.exe
    let exe = env::current_exe()?;
    let home = exe.ancestors().nth(4).ok_or(io::ErrorKind::InvalidInput)?;
    let status = process::Command::new(home.join(".local").join("bin").join("tomcat.exe"))
        // Windows may pass hidden per-drive state (=C:). It is not a valid ACP env key.
        .env_clear()
        .envs(env::vars_os().filter(|(key, _)| !key.as_encoded_bytes().starts_with(b"=")))
        .args(["compat", "kiro"])
        .args(env::args_os().skip(1))
        .status()?;
    process::exit(status.code().unwrap_or(1));
}
