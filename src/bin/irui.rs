//! Headless CLI and MCP stdio entry point, enabled by the `mcp` feature.

#[path = "irui/cli.rs"]
mod cli;
#[path = "irui/demo.rs"]
mod demo;
#[path = "irui/image_output.rs"]
mod image_output;
#[path = "irui/mcp.rs"]
mod mcp;
#[path = "irui/replay.rs"]
mod replay;

fn main() -> std::process::ExitCode {
    cli::run()
}
