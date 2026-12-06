//! Headless CLI and MCP stdio entry point, enabled by the `mcp` feature.

#[path = "unui/cli.rs"]
mod cli;
#[path = "unui/demo.rs"]
mod demo;
#[path = "unui/mcp.rs"]
mod mcp;

fn main() -> std::process::ExitCode {
    cli::run()
}
