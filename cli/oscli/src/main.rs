use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use futures_util::StreamExt;
use opensolar_core::{
    DeviceSettingState, ForecastReport, RegisterSpace, TransportConfig, WriteRequest, WriteResult,
    WriteSource,
};
use opensolar_hal::scan_registers;
use serde::Deserialize;
use tokio_tungstenite::connect_async;

#[derive(Parser, Debug)]
#[command(
    name = "oscli",
    about = "OpenSolarPi CLI — Live metrics, verified inverter control, forecast, and Modbus scanner"
)]
struct Cli {
    /// OpenSolarPi base URL (local Raspberry Pi or Remote Relay URL)
    #[arg(long, global = true, default_value = "http://127.0.0.1:8080")]
    url: String,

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
    /// Fetch current metric snapshot over REST
    Metrics {
        /// Optional wildcard topic filter (e.g. "total/*" or "*battery*")
        #[arg(short = 't', long, default_value = "*")]
        filter: String,
    },
    /// Stream live metrics continuously over WebSocket
    Watch {
        #[arg(short = 't', long, default_value = "total/*")]
        filter: String,
    },
    /// List writable inverter settings, current values, and EEPROM guard status
    Settings,
    /// Write a verified inverter setting via the Phase 2 EEPROM-guarded pipeline
    Set {
        /// Device ID (e.g. inverter_1, inverter_2)
        device_id: String,
        /// Setting key (e.g. work_mode, max_grid_charge_current_a, smart_load_enable)
        key: String,
        /// Numeric value (or enum code) to write
        value: f64,
        /// Validate and diff against hardware without writing EEPROM
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Display per-MPPT solar PV production forecast (today remaining + tomorrow)
    Forecast,
    /// Scan raw Modbus holding/input registers (useful for verifying RUiXU RX-12K / EG4 12000XP maps)
    ModbusScan {
        /// TCP host (Waveshare gateway or simulator). Omit if using --serial.
        #[arg(long)]
        host: Option<String>,
        #[arg(long, default_value_t = 502)]
        port: u16,
        /// Serial device path (e.g. /dev/serial/by-id/usb-FTDI...)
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
}

#[derive(Deserialize)]
struct SettingsApiResponse {
    read_only_mode: bool,
    settings: Vec<DeviceSettingState>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let base = cli.url.trim_end_matches('/');

    match cli.command {
        Commands::Metrics { filter } => {
            let endpoint = format!("{base}/api/v1/metrics/topics?filter={filter}");
            let map: serde_json::Map<String, serde_json::Value> =
                reqwest::get(&endpoint).await?.error_for_status()?.json().await?;
            for (k, v) in map {
                println!("{k:<38} {v}");
            }
        }
        Commands::Watch { filter } => {
            let ws_base = base
                .replacen("https://", "wss://", 1)
                .replacen("http://", "ws://", 1);
            let ws_url = format!("{ws_base}/api/v1/ws/stream?topics={filter}");
            println!("Connecting to {ws_url} ...");
            let (mut ws, _) = connect_async(&ws_url).await?;
            while let Some(msg) = ws.next().await {
                let msg = msg?;
                if msg.is_text() {
                    println!("{}", msg.into_text()?);
                }
            }
        }
        Commands::Settings => {
            let resp: SettingsApiResponse = reqwest::get(format!("{base}/api/v1/settings"))
                .await?
                .error_for_status()?
                .json()
                .await?;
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
        }
        Commands::Set {
            device_id,
            key,
            value,
            dry_run,
        } => {
            let client = reqwest::Client::new();
            let req = WriteRequest {
                device_id,
                setting_key: key,
                value,
                source: WriteSource::Cli,
                dry_run,
                reason: Some("oscli set".into()),
            };
            let resp = client
                .post(format!("{base}/api/v1/settings/write"))
                .json(&req)
                .send()
                .await?;
            let res: WriteResult = resp.json().await?;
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
        }
        Commands::Forecast => {
            let fc: ForecastReport = reqwest::get(format!("{base}/api/v1/forecast"))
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
                    port: dev,
                    baud_rate: baud,
                    unit_id: unit,
                }
            } else {
                TransportConfig::ModbusTcp {
                    host: host.unwrap_or_else(|| "127.0.0.1".into()),
                    port,
                    unit_id: unit,
                }
            };
            let reg_space = match space {
                SpaceArg::Holding => RegisterSpace::Holding,
                SpaceArg::Input => RegisterSpace::Input,
            };
            let res = scan_registers(&transport, reg_space, start, count, 1500).await?;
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
    }

    Ok(())
}
