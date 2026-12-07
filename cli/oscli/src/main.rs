use anyhow::{bail, Result};
use clap::{Parser, Subcommand, ValueEnum};
use futures_util::StreamExt;
use opensolar_core::{
    DeviceSettingState, ForecastReport, RegisterSpace, TransportConfig, WriteRequest, WriteResult,
    WriteSource,
};
use opensolar_hal::scan_registers;
use serde::Deserialize;
use std::path::PathBuf;
use tokio_tungstenite::connect_async;

#[derive(Parser, Debug)]
#[command(
    name = "oscli",
    about = "OpenSolarPi CLI — Live metrics, verified control, backup restore & Modbus scanner (local Pi over LAN / tailnet)"
)]
struct Cli {
    /// Local OpenSolarPi Pi URL (used for direct LAN / tailnet commands)
    #[arg(long, global = true, default_value = "http://127.0.0.1:8080")]
    url: String,

    /// Local Edge API Bearer token (defaults to reading ./data/keys/admin.token or /var/lib/opensolarpi/keys/admin.token)
    #[arg(long, global = true, env = "OPENSOLAR_API_TOKEN")]
    api_token: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SpaceArg {
    Holding,
    Input,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Fetch current metric snapshot over REST (local Pi)
    Metrics {
        #[arg(short = 't', long, default_value = "*")]
        filter: String,
    },
    /// Stream live metrics continuously over WebSocket (local Pi)
    Watch {
        #[arg(short = 't', long, default_value = "total/*")]
        filter: String,
    },
    /// List writable inverter settings, current values, and EEPROM guard status (local Pi)
    Settings,
    /// Write a verified inverter setting via the Phase 2 EEPROM-guarded pipeline (local Pi)
    Set {
        device_id: String,
        key: String,
        value: f64,
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Display per-MPPT solar PV production forecast (local Pi)
    Forecast,
    /// Scan raw Modbus holding/input registers (RUiXU RX-12K / EG4 12000XP verification)
    ModbusScan {
        #[arg(long)]
        host: Option<String>,
        #[arg(long, default_value_t = 502)]
        port: u16,
        #[arg(long)]
        serial: Option<String>,
        #[arg(long, default_value_t = 9600)]
        baud: u32,
        #[arg(long, default_value_t = 1)]
        unit: u8,
        #[arg(long, value_enum, default_value_t = SpaceArg::Holding)]
        space: SpaceArg,
        #[arg(long)]
        start: u16,
        #[arg(long, default_value_t = 32)]
        count: u16,
    },
    /// Offline encrypted disaster-recovery backup commands (`oscli backup restore ...`)
    Backup {
        #[command(subcommand)]
        action: BackupAction,
    },
    /// Validate a community YAML Modbus device profile offline (`oscli profile validate <file.yaml>`)
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
}

#[derive(Subcommand, Debug)]
enum BackupAction {
    /// Decrypt, verify HMAC-SHA256, and restore an `.ospbak` snapshot onto a fresh SD card
    Restore {
        /// Path to the `.ospbak` encrypted backup file
        file: PathBuf,
        #[arg(long)]
        passphrase: String,
        #[arg(long, default_value = "./data")]
        target_dir: PathBuf,
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ProfileAction {
    /// Validate a YAML inverter/BMS/meter profile against OpenSolarPi's schema and read_block coverage
    Validate {
        file: PathBuf,
    },
}

#[derive(Deserialize)]
struct SettingsApiResponse {
    read_only_mode: bool,
    settings: Vec<DeviceSettingState>,
}

fn resolve_local_api_token(cli: &Cli) -> Option<String> {
    if let Some(tok) = cli.api_token.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return Some(tok.to_string());
    }
    for candidate in ["./data/keys/admin.token", "/var/lib/opensolarpi/keys/admin.token"] {
        if let Ok(raw) = std::fs::read_to_string(candidate) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let local_base = cli.url.trim_end_matches('/').to_string();

    match &cli.command {
        Commands::Metrics { filter } => {
            run_metrics(&local_base, filter, None).await?;
        }
        Commands::Watch { filter } => {
            let local_tok = resolve_local_api_token(&cli);
            run_watch(&local_base, filter, local_tok.as_deref(), false).await?;
        }
        Commands::Settings => {
            let local_tok = resolve_local_api_token(&cli);
            run_settings(&local_base, local_tok.as_deref()).await?;
        }
        Commands::Set {
            device_id,
            key,
            value,
            dry_run,
        } => {
            let local_tok = resolve_local_api_token(&cli);
            run_set(&local_base, device_id, key, *value, *dry_run, local_tok.as_deref()).await?;
        }
        Commands::Forecast => {
            let fc: ForecastReport = reqwest::get(format!("{local_base}/api/v1/forecast"))
                .await?
                .error_for_status()?
                .json()
                .await?;
            println!(
                "PV Forecast ({}) — {:.1} kWp array @ {:.3}, {:.3}",
                fc.provider_used, fc.total_array_kwp, fc.latitude, fc.longitude
            );
            println!(
                "  Today Total: {:.2} kWh  |  Remaining Today: {:.2} kWh  |  Peak: {:.2} kW  |  Tomorrow: {:.2} kWh",
                fc.today_total_kwh, fc.remaining_today_kwh, fc.peak_kw_today, fc.tomorrow_total_kwh
            );
            if let Some(note) = fc.note {
                println!("  Note: {note}");
            }
        }
        Commands::ModbusScan {
            host,
            port,
            serial,
            baud,
            unit,
            space,
            start,
            count,
        } => {
            let transport = if let Some(dev) = serial {
                TransportConfig::ModbusRtu {
                    port: dev.clone(),
                    baud_rate: *baud,
                    unit_id: *unit,
                }
            } else {
                TransportConfig::ModbusTcp {
                    host: host.clone().unwrap_or_else(|| "127.0.0.1".into()),
                    port: *port,
                    unit_id: *unit,
                }
            };
            let reg_space = match space {
                SpaceArg::Holding => RegisterSpace::Holding,
                SpaceArg::Input => RegisterSpace::Input,
            };
            let res = scan_registers(&transport, reg_space, *start, *count, 1500).await?;
            println!(
                "Scanned {} {:?} registers starting at {} (0x{:04X}) in {} ms",
                res.count, res.space, res.start, res.start, res.latency_ms
            );
            println!("RAW HEX: {}\n", res.raw_hex);
            println!(
                "{:<10} {:<10} {:<10} {:<10}",
                "ADDR(DEC)", "ADDR(HEX)", "U16", "I16"
            );
            for (addr, val) in res.registers {
                println!(
                    "{:<10} 0x{:04X}     {:<10} {:<10}",
                    addr, addr, val, val as i16
                );
            }
        }
        Commands::Backup { action } => match action {
            BackupAction::Restore {
                file,
                passphrase,
                target_dir,
                dry_run,
            } => {
                let res = opensolar_offgrid::restore_encrypted_backup(
                    file,
                    passphrase,
                    target_dir,
                    *dry_run,
                )?;
                println!("{}", res.message);
                println!("SHA-256: {}", res.sha256_hex);
                println!("Files:   {}", res.files_included.join(", "));
            }
        },
        Commands::Profile { action } => match action {
            ProfileAction::Validate { file } => {
                let raw = std::fs::read_to_string(file)?;
                let prof = opensolar_drivers::ProfileRegistry::validate_profile_yaml(&raw)?;
                println!(
                    "VALID profile `{}` ({} {}) — {} read_blocks, {} metrics, {} writable settings",
                    prof.id,
                    prof.vendor,
                    prof.model,
                    prof.read_blocks.len(),
                    prof.metrics.len(),
                    prof.settings.len()
                );
            }
        },
    }

    Ok(())
}

async fn run_metrics(base: &str, filter: &str, bearer: Option<&str>) -> Result<()> {
    let client = reqwest::Client::new();
    let mut req = client.get(format!("{base}/api/v1/metrics/topics?filter={filter}"));
    if let Some(tok) = bearer {
        req = req.bearer_auth(tok);
    }
    let map: serde_json::Map<String, serde_json::Value> =
        req.send().await?.error_for_status()?.json().await?;
    for (k, v) in map {
        println!("{k:<38} {v}");
    }
    Ok(())
}

async fn run_watch(
    base: &str,
    filter: &str,
    bearer: Option<&str>,
    use_query_token: bool,
) -> Result<()> {
    use std::io::Write;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::{header, HeaderValue};

    let ws_base = base
        .replacen("https://", "wss://", 1)
        .replacen("http://", "ws://", 1);
    let mut ws_url = format!("{ws_base}/api/v1/ws/stream?topics={filter}");
    if use_query_token {
        if let Some(tok) = bearer {
            ws_url.push_str(&format!("&token={tok}"));
        }
    }
    eprintln!("Connecting to {ws_base}/api/v1/ws/stream?topics={filter} ...");
    let mut req = ws_url.into_client_request()?;
    if !use_query_token {
        if let Some(tok) = bearer {
            req.headers_mut().insert(
                header::AUTHORIZATION,
                HeaderValue::from_str(&format!("Bearer {tok}"))?,
            );
        }
    }
    let (mut ws, _) = connect_async(req).await?;
    let mut stdout = std::io::stdout();
    while let Some(msg) = ws.next().await {
        let msg = msg?;
        if msg.is_text() {
            if writeln!(stdout, "{}", msg.into_text()?).is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    }
    Ok(())
}

async fn run_settings(base: &str, bearer: Option<&str>) -> Result<()> {
    let client = reqwest::Client::new();
    let mut req = client.get(format!("{base}/api/v1/settings"));
    if let Some(tok) = bearer {
        req = req.bearer_auth(tok);
    }
    let resp: SettingsApiResponse = req.send().await?.error_for_status()?.json().await?;
    println!(
        "Control Mode: {}\n",
        if resp.read_only_mode {
            "READ-ONLY SAFETY MODE (writes blocked)"
        } else {
            "VERIFIED BIDIRECTIONAL CONTROL ACTIVE"
        }
    );
    println!(
        "{:<12} {:<26} {:<16} {:<10} {:<10}",
        "DEVICE", "SETTING KEY", "CURRENT", "REG", "WRITES/DAY"
    );
    for s in resp.settings {
        let val_str = match (&s.current_value, &s.current_label) {
            (Some(v), Some(lbl)) => format!("{v} ({lbl})"),
            (Some(v), None) => format!("{v}{}", s.unit.as_deref().unwrap_or("")),
            (None, _) => "—".into(),
        };
        println!(
            "{:<12} {:<26} {:<16} 0x{:04X}     {}/{}",
            s.device_id, s.key, val_str, s.address, s.writes_today, s.daily_write_limit
        );
    }
    Ok(())
}

async fn run_set(
    base: &str,
    device_id: &str,
    key: &str,
    value: f64,
    dry_run: bool,
    bearer: Option<&str>,
) -> Result<()> {
    let client = reqwest::Client::new();
    let req_body = WriteRequest {
        device_id: device_id.to_string(),
        setting_key: key.to_string(),
        value,
        source: WriteSource::Cli,
        dry_run,
        reason: Some("oscli set".into()),
    };
    let mut rb = client
        .post(format!("{base}/api/v1/settings/write"))
        .json(&req_body);
    if let Some(tok) = bearer {
        rb = rb.bearer_auth(tok);
    }
    let resp = rb.send().await?;
    let status = resp.status();
    let raw: serde_json::Value = resp.json().await?;
    if let Ok(res) = serde_json::from_value::<WriteResult>(raw.clone()) {
        println!(
            "[{}] {}.{} (reg 0x{:04X}) prev={:?} req={} verified={:?} ({} ms)\n  {}",
            res.status.as_str(),
            res.device_id,
            res.setting_key,
            res.address,
            res.previous_value,
            res.requested_value,
            res.verified_value,
            res.latency_ms,
            res.message
        );
    } else {
        bail!("HTTP {status}: {}", raw);
    }
    Ok(())
}
