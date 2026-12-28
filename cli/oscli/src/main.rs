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
    /// Post-quantum OTA release signing (ML-DSA-87, FIPS 204) — keygen, manifest signing, verification
    Ota {
        #[command(subcommand)]
        action: OtaAction,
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
    Validate { file: PathBuf },
}

#[derive(Subcommand, Debug)]
enum OtaAction {
    /// Generate a fresh ML-DSA-87 release-signing keypair (prints the public
    /// key hex; writes the 32-byte seed hex to --seed-out with mode 0600).
    /// The seed is the private key: store it as the OTA_MLDSA87_SIGNING_KEY
    /// repo secret, then delete the file.
    Keygen {
        /// File to write the 32-byte seed hex to (created with mode 0600)
        #[arg(long)]
        seed_out: PathBuf,
    },
    /// Print the ML-DSA-87 public key hex (5,184 chars) for a seed, on stdout
    /// only — useful for baking the key into the Pi image and for checking
    /// which public key a seed maps to before rotating. The seed comes from
    /// --seed-file, --seed-hex, or the OTA_MLDSA87_SIGNING_KEY env var.
    Pubkey {
        /// 32-byte seed hex (64 chars)
        #[arg(long, env = "OTA_MLDSA87_SIGNING_KEY")]
        seed_hex: Option<String>,
        /// File containing the 32-byte seed hex (takes precedence over --seed-hex/env)
        #[arg(long)]
        seed_file: Option<PathBuf>,
    },
    /// Build + sign an OTA manifest.json for a release tarball, and a
    /// detached base64 .sig of the tarball. The seed comes from --seed-file,
    /// --seed-hex, or the OTA_MLDSA87_SIGNING_KEY env var (in that order).
    SignManifest {
        /// Release tarball to sign
        #[arg(long)]
        tarball: PathBuf,
        /// Release version (SemVer, no leading v)
        #[arg(long)]
        version: String,
        /// Release channel
        #[arg(long, default_value = "stable")]
        channel: String,
        /// URL the daemon will download the tarball from (GitHub release asset URL)
        #[arg(long)]
        artifact_url: String,
        /// Target architecture of the tarball (e.g. aarch64) — explicit,
        /// never the signing host's arch (audit 1.10: cross-signing an
        /// ARM64 tarball on x86_64 embedded the wrong arch).
        #[arg(long)]
        arch: String,
        /// 32-byte seed hex (64 chars)
        #[arg(long, env = "OTA_MLDSA87_SIGNING_KEY")]
        seed_hex: Option<String>,
        /// File containing the 32-byte seed hex (takes precedence over --seed-hex/env)
        #[arg(long)]
        seed_file: Option<PathBuf>,
        /// Where to write manifest.json
        #[arg(long)]
        out: PathBuf,
        /// Where to write the detached base64 .sig of the tarball (optional)
        #[arg(long)]
        detached_sig_out: Option<PathBuf>,
    },
    /// Verify a signed OTA manifest against an ML-DSA-87 public key (hex)
    VerifyManifest {
        /// Signed manifest.json to verify
        #[arg(long)]
        manifest: PathBuf,
        /// ML-DSA-87 public key hex (5,184 chars)
        #[arg(long)]
        public_key_hex: String,
    },
    /// Verify a detached ML-DSA-87 .sig over a file against a public key (hex)
    VerifyFile {
        /// File the signature covers
        #[arg(long)]
        file: PathBuf,
        /// Detached base64 .sig file
        #[arg(long)]
        sig: PathBuf,
        /// ML-DSA-87 public key hex (5,184 chars)
        #[arg(long)]
        public_key_hex: String,
    },
}

#[derive(Deserialize)]
struct SettingsApiResponse {
    read_only_mode: bool,
    settings: Vec<DeviceSettingState>,
}

fn resolve_local_api_token(cli: &Cli) -> Option<String> {
    if let Some(tok) = cli
        .api_token
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return Some(tok.to_string());
    }
    for candidate in [
        "./data/keys/admin.token",
        "/var/lib/opensolarpi/keys/admin.token",
    ] {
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
            run_set(
                &local_base,
                device_id,
                key,
                *value,
                *dry_run,
                local_tok.as_deref(),
            )
            .await?;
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
                    file, passphrase, target_dir, *dry_run,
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
        Commands::Ota { action } => match action {
            OtaAction::Keygen { seed_out } => run_ota_keygen(seed_out)?,
            OtaAction::Pubkey {
                seed_hex,
                seed_file,
            } => {
                let sk = resolve_ota_seed(seed_hex.as_deref(), seed_file.as_deref())?;
                println!("{}", opensolar_sys::mldsa87_public_key_hex(&sk));
            }
            OtaAction::SignManifest {
                tarball,
                version,
                channel,
                artifact_url,
                arch,
                seed_hex,
                seed_file,
                out,
                detached_sig_out,
            } => run_ota_sign_manifest(
                tarball,
                version,
                channel,
                artifact_url,
                arch,
                seed_hex.as_deref(),
                seed_file.as_deref(),
                out,
                detached_sig_out.as_deref(),
            )?,
            OtaAction::VerifyManifest {
                manifest,
                public_key_hex,
            } => run_ota_verify_manifest(manifest, public_key_hex)?,
            OtaAction::VerifyFile {
                file,
                sig,
                public_key_hex,
            } => run_ota_verify_file(file, sig, public_key_hex)?,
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

/// --- OTA release signing (ML-DSA-87, FIPS 204) -------------------------------------
/// The release signing key is an ML-DSA-87 keypair whose 32-byte seed is the
/// private key material. The seed lives ONLY as the `OTA_MLDSA87_SIGNING_KEY`
/// GitHub repo secret (set once from `oscli ota keygen` output); the public
/// key is public and baked into release builds from
/// `deploy/ota-mldsa87-public-key.hex`.
fn resolve_ota_seed(
    seed_hex: Option<&str>,
    seed_file: Option<&std::path::Path>,
) -> Result<opensolar_sys::OtaSigningKey> {
    let hex = if let Some(f) = seed_file {
        std::fs::read_to_string(f)?.trim().to_string()
    } else if let Some(h) = seed_hex {
        h.trim().to_string()
    } else {
        bail!("No ML-DSA-87 signing seed: pass --seed-file, --seed-hex, or set OTA_MLDSA87_SIGNING_KEY");
    };
    opensolar_sys::mldsa87_signing_key_from_seed_hex(&hex)
}

fn run_ota_keygen(seed_out: &std::path::Path) -> Result<()> {
    use std::io::Write;
    let (sk, pub_hex) = opensolar_sys::generate_mldsa87_keypair();
    let seed_hex = opensolar_sys::hex_encode(sk.to_seed().as_slice());
    {
        // Mode 0600 is Unix-only: std::os::unix is cfg'd out on Windows, so
        // OpenOptionsExt::mode does not exist there (this broke the Windows
        // release build). Gate it; on Windows the file gets default ACLs.
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut f = opts.open(seed_out)?;
        writeln!(f, "{seed_hex}")?;
    }
    println!("ML-DSA-87 public key (hex, safe to share):\n{pub_hex}");
    println!(
        "Seed written to {} (mode 0600 on Unix) — store it as the OTA_MLDSA87_SIGNING_KEY repo secret, then delete this file.",
        seed_out.display()
    );
    Ok(())
}

fn validate_ota_arch(arch: &str) -> Result<String> {
    let arch = arch.trim();
    if arch.is_empty()
        || !arch
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        bail!("--arch must be a plain architecture name (e.g. aarch64), got {arch:?}");
    }
    Ok(arch.to_string())
}

#[allow(clippy::too_many_arguments)]
fn run_ota_sign_manifest(
    tarball: &std::path::Path,
    version: &str,
    channel: &str,
    artifact_url: &str,
    arch: &str,
    seed_hex: Option<&str>,
    seed_file: Option<&std::path::Path>,
    out: &std::path::Path,
    detached_sig_out: Option<&std::path::Path>,
) -> Result<()> {
    let sk = resolve_ota_seed(seed_hex, seed_file)?;
    let tarball_bytes = std::fs::read(tarball)?;
    let mut manifest = opensolar_sys::OtaReleaseManifest {
        version: version.trim().to_string(),
        channel: channel.trim().to_string(),
        artifact_url: artifact_url.trim().to_string(),
        sha256_hex: opensolar_sys::sha256_hex(&tarball_bytes),
        released_at: chrono::Utc::now().to_rfc3339(),
        release_notes: format!("OpenSolarPi {}", version.trim()),
        signature_b64: String::new(),
        arch: validate_ota_arch(arch)?,
    };
    opensolar_sys::sign_ota_manifest(&mut manifest, &sk);
    // Self-check before writing anything: the manifest must verify against
    // its own public key, or the release would ship an unverifiable update.
    let pub_hex = opensolar_sys::mldsa87_public_key_hex(&sk);
    opensolar_sys::verify_ota_manifest_signature(&manifest, &pub_hex)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(out, serde_json::to_string_pretty(&manifest)?)?;
    println!(
        "Wrote signed manifest {} (ML-DSA-87, key {}...)",
        out.display(),
        &pub_hex[..8]
    );
    if let Some(sig_path) = detached_sig_out {
        let sig = opensolar_sys::sign_bytes_detached(&sk, &tarball_bytes);
        std::fs::write(sig_path, format!("{sig}\n"))?;
        opensolar_sys::verify_bytes_detached(&pub_hex, &tarball_bytes, &sig)?;
        println!("Wrote detached signature {}", sig_path.display());
    }
    Ok(())
}

fn run_ota_verify_manifest(manifest: &std::path::Path, public_key_hex: &str) -> Result<()> {
    let raw = std::fs::read_to_string(manifest)?;
    let m: opensolar_sys::OtaReleaseManifest = serde_json::from_str(&raw)?;
    opensolar_sys::verify_ota_manifest_signature(&m, public_key_hex)?;
    println!(
        "OK: manifest {} verifies (ML-DSA-87, version {})",
        manifest.display(),
        m.version
    );
    Ok(())
}

fn run_ota_verify_file(
    file: &std::path::Path,
    sig: &std::path::Path,
    public_key_hex: &str,
) -> Result<()> {
    let bytes = std::fs::read(file)?;
    let sig_b64 = std::fs::read_to_string(sig)?;
    opensolar_sys::verify_bytes_detached(public_key_hex, &bytes, sig_b64.trim())?;
    println!(
        "OK: {} verifies against detached signature {}",
        file.display(),
        sig.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn ota_arch_is_explicit_and_validated() {
        assert_eq!(validate_ota_arch("aarch64").unwrap(), "aarch64");
        assert_eq!(validate_ota_arch(" x86_64 ").unwrap(), "x86_64");
        assert!(validate_ota_arch("").is_err());
        assert!(validate_ota_arch("../aarch64").is_err());
        // --arch is required: signing without naming the target fails.
        let missing = Cli::try_parse_from([
            "oscli",
            "ota",
            "sign-manifest",
            "--tarball",
            "t.tgz",
            "--version",
            "0.1.4",
            "--artifact-url",
            "https://example.invalid/t.tgz",
            "--out",
            "manifest.json",
        ]);
        assert!(missing.is_err(), "sign-manifest without --arch must fail");
        let ok = Cli::try_parse_from([
            "oscli",
            "ota",
            "sign-manifest",
            "--tarball",
            "t.tgz",
            "--version",
            "0.1.4",
            "--artifact-url",
            "https://example.invalid/t.tgz",
            "--arch",
            "aarch64",
            "--out",
            "manifest.json",
        ]);
        assert!(ok.is_ok());
    }

    #[test]
    fn cli_defaults_and_subcommand_parsing() {
        // Bare metrics: loopback daemon URL, wildcard filter.
        let cli = Cli::try_parse_from(["oscli", "metrics"]).unwrap();
        assert_eq!(cli.url, "http://127.0.0.1:8080");
        assert!(matches!(cli.command, Commands::Metrics { ref filter } if filter == "*"));

        // Global --url/--api-token are accepted before the subcommand;
        // the token is trimmed when resolved.
        let cli = Cli::try_parse_from([
            "oscli",
            "--url",
            "http://100.64.0.2:8080",
            "--api-token",
            "  tok123  ",
            "watch",
        ])
        .unwrap();
        assert_eq!(cli.url, "http://100.64.0.2:8080");
        assert_eq!(resolve_local_api_token(&cli).as_deref(), Some("tok123"));
        assert!(matches!(cli.command, Commands::Watch { ref filter } if filter == "total/*"));

        // Set: positional device/key/value, dry-run off by default.
        let cli = Cli::try_parse_from(["oscli", "set", "rx12k", "work_mode", "1"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set { ref device_id, ref key, value, dry_run }
                if device_id == "rx12k" && key == "work_mode" && value == 1.0 && !dry_run
        ));
        let cli =
            Cli::try_parse_from(["oscli", "set", "rx12k", "work_mode", "1", "--dry-run"]).unwrap();
        assert!(matches!(cli.command, Commands::Set { dry_run: true, .. }));

        // Modbus scan defaults: TCP 502, unit 1, holding, 32 registers.
        let cli = Cli::try_parse_from(["oscli", "modbus-scan", "--start", "16384"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::ModbusScan {
                port: 502,
                unit: 1,
                start: 16384,
                count: 32,
                ..
            }
        ));
        // --start is required; unknown subcommands/flags fail closed.
        assert!(Cli::try_parse_from(["oscli", "modbus-scan"]).is_err());
        assert!(Cli::try_parse_from(["oscli", "nonsense"]).is_err());
        assert!(Cli::try_parse_from(["oscli", "metrics", "--bogus"]).is_err());

        // Profile validate and backup restore shapes.
        let cli = Cli::try_parse_from(["oscli", "profile", "validate", "dev.yaml"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Profile {
                action: ProfileAction::Validate { .. }
            }
        ));
        let cli = Cli::try_parse_from([
            "oscli",
            "backup",
            "restore",
            "b.ospbak",
            "--passphrase",
            "x",
            "--dry-run",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Backup {
                action: BackupAction::Restore { dry_run: true, .. }
            }
        ));
    }
}
