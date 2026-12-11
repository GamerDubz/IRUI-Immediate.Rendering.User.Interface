//! Headless CLI and MCP stdio entry point, enabled by the `mcp` feature.

#[path = "irui/cli.rs"]
mod cli;
#[path = "irui/doctor.rs"]
mod doctor;
#[path = "irui/mcp.rs"]
mod mcp;
#[path = "irui/remote.rs"]
mod remote;
#[path = "irui/replay.rs"]
mod replay;
#[path = "irui/scaffold.rs"]
mod scaffold;

fn main() -> std::process::ExitCode {
    cli::run()
}
