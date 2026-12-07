//! Headless CLI and MCP stdio entry point, enabled by the `mcp` feature.

#[path = "fusion/cli.rs"]
mod cli;
#[path = "fusion/demo.rs"]
mod demo;
#[path = "fusion/mcp.rs"]
mod mcp;

fn main() -> std::process::ExitCode {
    cli::run()
}
