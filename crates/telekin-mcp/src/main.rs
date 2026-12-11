use clap::Parser;
use telekin_host::{
    agent_hub::AgentControlHub,
    capture::{enable_dpi_awareness, enumerate_monitors},
};
use telekin_mcp::{McpHostTransport, TelekinMcpServer};
use telekin_protocol::DEFAULT_WINDOWS_IPC_PIPE;

#[derive(Parser)]
#[command(version, about = "Telekin desktop control over MCP stdio")]
struct Args {
    /// Local named pipe used to connect to the running Telekin host.
    #[arg(long, default_value = DEFAULT_WINDOWS_IPC_PIPE)]
    ipc_pipe: String,
    /// Default actor name shown in the desktop task report.
    #[arg(long, default_value = "MCP Agent")]
    actor_name: String,
    /// Run with a separate in-process host for testing.
    #[arg(long)]
    standalone: bool,
    /// Use a synthetic display and UI tree in standalone mode.
    #[arg(long, requires = "standalone")]
    test_pattern: bool,
    /// Disable input injection in standalone mode.
    #[arg(long, requires = "standalone")]
    disable_input: bool,
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    match run(args).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("telekin-mcp: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), String> {
    let transport = if args.standalone {
        enable_dpi_awareness();
        let monitors = enumerate_monitors(args.test_pattern);
        let monitor = monitors.first().cloned().ok_or("No monitor available")?;
        let hub = AgentControlHub::new(
            monitor,
            monitors,
            args.disable_input,
            true,
            args.test_pattern,
        );
        McpHostTransport::Standalone(hub)
    } else {
        connect_host(&args.ipc_pipe).await?
    };
    TelekinMcpServer::new(transport, args.actor_name)
        .run_stdio(
            tokio::io::BufReader::new(tokio::io::stdin()),
            tokio::io::stdout(),
        )
        .await
}

#[cfg(windows)]
async fn connect_host(pipe_name: &str) -> Result<McpHostTransport, String> {
    telekin_host::ipc_server::HostIpcClient::connect_pipe(pipe_name)
        .await
        .map(McpHostTransport::Ipc)
}

#[cfg(not(windows))]
async fn connect_host(_pipe_name: &str) -> Result<McpHostTransport, String> {
    Err("Live IPC requires Windows. Use --standalone for an in-process host.".into())
}
