use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use futures_util::StreamExt;
use opensolar_core::{RegisterSpace, TransportConfig};
use opensolar_hal::scan_registers;
use tokio_tungstenite::connect_async;

#[derive(Parser, Debug)]
#[command(
    name = "oscli",
    about = "OpenSolarPi CLI — Live metrics, WebSocket stream, and Modbus register scanner"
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

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Metrics { filter } => {
            let endpoint = format!(
                "{}/api/v1/metrics/topics?filter={}",
                cli.url.trim_end_matches('/'),
                filter
            );
            let map: serde_json::Map<String, serde_json::Value> =
                reqwest::get(&endpoint).await?.error_for_status()?.json().await?;
            for (k, v) in map {
                println!("{k:<38} {v}");
            }
        }
        Commands::Watch { filter } => {
            let ws_base = cli
                .url
                .trim_end_matches('/')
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
            println!("{:<10} {:<10} {:<10} {:<10}", "ADDR(DEC)", "ADDR(HEX)", "U16", "I16");
            for (addr, val) in res.registers {
                println!("{:<10} 0x{:04X}     {:<10} {:<10}", addr, addr, val, val as i16);
            }
        }
    }

    Ok(())
}
