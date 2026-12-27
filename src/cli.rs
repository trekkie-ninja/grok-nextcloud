use std::io::{self, IsTerminal};

use clap::{Parser, Subcommand};

use crate::config::{
    load_config, load_or_create_mcp_token, prompt_line, save_file_config, token_file_path,
    ConfigOverrides,
};
use crate::error::{AppError, Result};
use crate::mcp::{serve, AppState};
use crate::nextcloud::NextcloudClient;

#[derive(Debug, Parser)]
#[command(
    name = "grok-nextcloud",
    version,
    about = "Streamable HTTP MCP server for Nextcloud"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the Streamable HTTP MCP server
    Serve {
        #[arg(long)]
        bind: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        #[arg(long)]
        read_only: bool,
        #[arg(long = "allow-path")]
        allow_path: Vec<String>,
    },
    /// Write Nextcloud connection settings to the config directory
    Init {
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        username: Option<String>,
        #[arg(long)]
        app_password: Option<String>,
        #[arg(long)]
        read_only: bool,
    },
    /// Print the MCP bearer token and config paths
    Token,
    /// Test the Nextcloud connection
    Check,
}

pub async fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Serve {
        bind: None,
        port: None,
        read_only: false,
        allow_path: Vec::new(),
    }) {
        Command::Serve {
            bind,
            port,
            read_only,
            allow_path,
        } => {
            let overrides = ConfigOverrides {
                bind,
                port,
                read_only: if read_only { Some(true) } else { None },
                allow_paths: allow_path,
                ..ConfigOverrides::default()
            };
            let config = load_config(&overrides)?;
            let token = load_or_create_mcp_token()?;
            let client = NextcloudClient::new(&config)?;
            tracing::info!(
                bind = %config.bind,
                port = config.port,
                read_only = config.read_only,
                "MCP endpoint ready"
            );
            serve(AppState::new(config, token, client)).await
        }
        Command::Init {
            url,
            username,
            app_password,
            read_only,
        } => init(url, username, app_password, read_only).await,
        Command::Token => {
            let token = load_or_create_mcp_token()?;
            let config_path = crate::config::config_file_path()?;
            let token_path = token_file_path()?;
            println!("MCP bearer token: {token}");
            println!("Config file: {}", config_path.display());
            println!("Token file: {}", token_path.display());
            println!("Send this token as `Authorization: Bearer <token>` to /mcp.");
            Ok(())
        }
        Command::Check => {
            let config = load_config(&ConfigOverrides::default())?;
            let client = NextcloudClient::new(&config)?;
            let status = client.server_status().await?;
            println!("Connected to Nextcloud {}", status.version_string);
            println!("User: {} ({})", status.display_name, status.user_id);
            if let Some(used) = status.quota.used {
                print!("Quota used: {used} bytes");
                if let Some(total) = status.quota.total {
                    print!(" / {total} bytes");
                }
                println!();
            }
            Ok(())
        }
    }
}

async fn init(
    url: Option<String>,
    username: Option<String>,
    app_password: Option<String>,
    read_only: bool,
) -> Result<()> {
    let env_url = std::env::var("NEXTCLOUD_URL").ok();
    let env_user = std::env::var("NEXTCLOUD_USERNAME").ok();
    let env_pass = std::env::var("NEXTCLOUD_APP_PASSWORD").ok();

    let interactive = io::stdin().is_terminal();
    let url = url.or(env_url).or_else(|| {
        if interactive {
            prompt_line("Nextcloud URL", Some("https://cloud.example.com")).ok()
        } else {
            None
        }
    });
    let username = username.or(env_user).or_else(|| {
        if interactive {
            prompt_line("Nextcloud username", None).ok()
        } else {
            None
        }
    });
    let app_password = app_password.or(env_pass).or_else(|| {
        if interactive {
            prompt_line("Nextcloud app password", None).ok()
        } else {
            None
        }
    });

    let url = url
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::Config("Nextcloud URL is required for init".into()))?;
    let username = username
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::Config("Nextcloud username is required for init".into()))?;
    let app_password = app_password
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::Config("Nextcloud app password is required for init".into()))?;

    let path = save_file_config(&url, &username, &app_password, read_only)?;
    let token = load_or_create_mcp_token()?;
    println!("Wrote {}", path.display());
    println!("MCP bearer token stored (use `grok-nextcloud token` to print it).");
    let _ = token;
    Ok(())
}
