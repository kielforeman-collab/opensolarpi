//! `opensolarpi-voice` — on-device voice service (voice AI Phase B1).
//!
//! Modes:
//! * `listen` (default): mic → wake word → capture → Whisper → classifier
//!   → read-only MCP tools → Piper reply, on repeat.
//! * `--text "..."`: handle one transcript with no audio at all (proof /
//!   debugging path — no mic, no wake word, no STT).
//! * `--wav <file>`: transcribe one .wav file, then handle it.
//! * `--check`: preflight — report which runtimes/models are present.
//!
//! Nothing here writes to the system. The only data source is the Phase A
//! read-only MCP server over stdio.

use anyhow::{anyhow, Result};
use clap::Parser;
use opensolar_voice::audio::{CommandAudioSource, WavFileSource};
use opensolar_voice::config::VoiceConfig;
use opensolar_voice::mcp::McpClient;
use opensolar_voice::pipeline::{CheckReport, VoiceService};
use opensolar_voice::stt::{SttEngine, StubStt, WhisperCppEngine};
use opensolar_voice::tts::{LogTts, PiperEngine, TtsEngine};
use opensolar_voice::wake::{ImmediateDetector, OpenWakeWordDetector, WakeWordDetector};
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "On-device voice service for OpenSolarPi (voice AI Phase B1)")]
struct Args {
    /// Voice config file (default: none — built-ins + env apply).
    #[arg(long, env = "OPENSOLAR_VOICE_CONFIG")]
    config: Option<PathBuf>,

    /// Wake word (also OPENSOLAR_VOICE_WAKE_WORD).
    #[arg(long)]
    wake_word: Option<String>,

    /// Whisper model file (also OPENSOLAR_VOICE_STT_MODEL).
    #[arg(long)]
    stt_model: Option<PathBuf>,

    /// Daemon base URL passed to the MCP server (also OPENSOLAR_DAEMON_URL).
    #[arg(long)]
    daemon_url: Option<String>,

    /// Edge admin token passed to the MCP server (also OPENSOLAR_DAEMON_TOKEN).
    #[arg(long)]
    daemon_token: Option<String>,

    /// MCP server binary (default: opensolarpi-mcp-server on PATH).
    #[arg(long)]
    mcp_server: Option<String>,

    /// Handle one transcript with no audio, then exit.
    #[arg(long)]
    text: Option<String>,

    /// Transcribe one .wav file, handle it, then exit.
    #[arg(long)]
    wav: Option<PathBuf>,

    /// Don't speak replies — print them instead.
    #[arg(long)]
    no_tts: bool,

    /// Preflight: report which runtimes/models are present, then exit.
    #[arg(long)]
    check: bool,

    /// Print the resolved config, then exit.
    #[arg(long)]
    print_config: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let mut config = VoiceConfig::load(args.config.as_deref())?;
    if let Some(w) = &args.wake_word {
        config.wake_word = w.clone();
    }
    if let Some(m) = &args.stt_model {
        config.stt_model = Some(m.clone());
    }
    if let Some(u) = &args.daemon_url {
        config.daemon_url = u.clone();
    }
    if let Some(t) = &args.daemon_token {
        config.daemon_token = Some(t.clone());
    }
    if let Some(m) = &args.mcp_server {
        config.mcp_server_binary = m.clone();
    }

    if args.print_config {
        println!("{config:#?}");
        return Ok(());
    }

    if args.check {
        let report = CheckReport::run(&config);
        for (name, ok, detail) in &report.lines {
            println!("[{}] {name}: {detail}", if *ok { "ok" } else { "MISSING" });
        }
        if !report.all_ok() {
            return Err(anyhow!(
                "preflight: some voice pieces are missing (see above)"
            ));
        }
        println!("preflight: all voice pieces present");
        return Ok(());
    }

    // TTS: Piper when a voice model is configured, else log-and-print.
    let piper;
    let tts: &dyn TtsEngine = if args.no_tts {
        &LogTts
    } else if let Some(voice) = &config.tts_voice_model {
        piper = PiperEngine {
            binary: config.tts_binary.clone(),
            voice_model: voice.clone(),
            player: config.tts_player.clone(),
        };
        &piper
    } else {
        eprintln!("voice: no TTS voice model configured — replies stay text-only");
        &LogTts
    };

    let mcp = McpClient::spawn(
        &config.mcp_server_binary,
        &config.daemon_url,
        config.daemon_token.as_deref(),
    )
    .await?;

    // --text mode: no audio, no wake word, no STT.
    if let Some(text) = &args.text {
        let stub = StubStt {
            transcript: text.clone(),
        };
        let mut svc = VoiceService::new(&config, mcp, &stub, tts);
        let outcome = svc.handle_text(text).await?;
        println!("{}", outcome.reply);
        return Ok(());
    }

    // --wav mode: transcribe one file, then handle it.
    if let Some(wav) = &args.wav {
        let pcm = WavFileSource::read_all(wav)?;
        let stt = WhisperCppEngine::new(&config.stt_binary, &config.resolved_stt_model());
        let transcript = stt.transcribe(&pcm)?;
        eprintln!("voice: transcribed: {transcript}");
        let mut svc = VoiceService::new(&config, mcp, &stt, tts);
        let outcome = svc.handle_text(&transcript).await?;
        println!("{}", outcome.reply);
        return Ok(());
    }

    // listen mode: the real loop.
    let stt = WhisperCppEngine::new(&config.stt_binary, &config.resolved_stt_model());
    let mut svc = VoiceService::new(&config, mcp, &stt, tts);
    let mut wake = OpenWakeWordDetector {
        command: config.wake_command.clone(),
        args: config.wake_args.clone(),
        model: config.wake_model.clone(),
        wake_word: config.wake_word.clone(),
    };
    eprintln!(
        "voice: listening for {:?} ({}; {})",
        config.wake_word,
        wake.describe(),
        stt.describe()
    );
    let mut audio = CommandAudioSource::spawn(&config.audio_source_command)?;
    svc.run_listen(&mut wake, &mut audio).await?;
    let _ = ImmediateDetector;
    Ok(())
}
