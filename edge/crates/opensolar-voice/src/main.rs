//! `opensolarpi-voice` — on-device voice service (voice AI Phase D).
//!
//! Modes:
//! * `listen` (default): mic → wake word → capture → TinyASR → hybrid
//!   brain (classifier first, local Needle for novel phrasing) →
//!   read-only MCP tools → spoken reply (local Piper), on repeat.
//! * `--text "..."`: handle one transcript with no audio at all (proof /
//!   debugging path — no mic, no wake word, no STT).
//! * `--wav <file>`: transcribe one .wav file, then handle it.
//! * `--check`: preflight — report which runtimes/models are present.
//! * `--wyoming-serve <addr>`: serve STT + TTS over the Wyoming
//!   protocol on a TCP address instead of listening on the mic.
//!
//! Offline-only (Dec 2026): no cloud brain, no cloud TTS, no network
//! egress. The only data source is the Phase A read-only MCP server
//! over stdio, talking to the daemon on loopback.
//!
//! `--audio-out <path>` (with `--text` / `--wav`): instead of playing
//! the reply on the Pi speaker, synthesize it with Piper and write the
//! .wav there — so the daemon's voice-turn endpoint can hand the spoken
//! reply back to the browser's title-bar listener.

use anyhow::{anyhow, Result};
use clap::Parser;
use opensolar_voice::audio::{CommandAudioSource, WavFileSource};
use opensolar_voice::brain::{ensure_needle_tools, ClassifierBrain, HybridBrain, NeedleBrain};
use opensolar_voice::config::VoiceConfig;
use opensolar_voice::mcp::McpClient;
use opensolar_voice::pipeline::{CheckReport, VoiceService};
use opensolar_voice::stt::{make_stt, StubStt};
use opensolar_voice::tts::{LogTts, PiperEngine, TtsEngine, WavSynth};
use opensolar_voice::wake::{ImmediateDetector, OpenWakeWordDetector, WakeWordDetector};
use opensolar_voice::wyoming::WyomingServer;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(about = "On-device voice service for OpenSolarPi (voice AI Phase B3)")]
struct Args {
    /// Voice config file (default: none — built-ins + env apply).
    #[arg(long, env = "OPENSOLAR_VOICE_CONFIG")]
    config: Option<PathBuf>,

    /// Wake word (also OPENSOLAR_VOICE_WAKE_WORD).
    #[arg(long)]
    wake_word: Option<String>,

    /// STT model file (also OPENSOLAR_VOICE_STT_MODEL).
    #[arg(long)]
    stt_model: Option<PathBuf>,

    /// Daemon base URL passed to the MCP server (also OPENSOLAR_DAEMON_URL).
    #[arg(long)]
    daemon_url: Option<String>,

    // No --daemon-token flag: argv leaks via ps (audit 1.10). The
    // token comes from OPENSOLAR_DAEMON_TOKEN /
    // OPENSOLAR_VOICE_DAEMON_TOKEN env or the config file.
    /// MCP server binary (default: opensolarpi-mcp-server on PATH).
    #[arg(long)]
    mcp_server: Option<String>,

    /// Brain engine: hybrid (default), classifier, or needle
    /// (also OPENSOLAR_VOICE_BRAIN_ENGINE).
    #[arg(long)]
    brain: Option<String>,

    /// Needle CLI binary (also OPENSOLAR_VOICE_NEEDLE_BIN).
    #[arg(long)]
    needle_binary: Option<String>,

    /// Needle confidence threshold: below this a Needle call is a
    /// refusal, not a guess (default 0.7).
    #[arg(long)]
    needle_confidence: Option<f64>,

    /// With `--text` / `--wav`: write the spoken reply as a .wav file
    /// here (Piper) instead of playing it on the Pi speaker. Used by
    /// the daemon's voice-turn endpoint so the browser listener can
    /// play the reply. (Cloud flags used to live here — removed Dec
    /// 2026, voice is offline-only; a `--cloud` flag is now an error.)
    #[arg(long)]
    audio_out: Option<PathBuf>,

    /// Serve STT + TTS over the Wyoming protocol on this TCP address
    /// (e.g. 127.0.0.1:10700) instead of listening on the mic.
    #[arg(long)]
    wyoming_serve: Option<String>,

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
    if let Some(m) = &args.mcp_server {
        config.mcp_server_binary = m.clone();
    }
    if let Some(b) = &args.brain {
        config.brain_engine = b.clone();
    }
    if let Some(n) = &args.needle_binary {
        config.brain_binary = n.clone();
    }
    if let Some(c) = args.needle_confidence {
        config.brain_confidence_threshold = c;
    }
    if args.print_config {
        // Never dump the daemon token to stdout/logs.
        let mut shown = config.clone();
        if shown.daemon_token.is_some() {
            shown.daemon_token = Some("<redacted>".to_string());
        }
        println!("{shown:#?}");
        return Ok(());
    }

    // The Needle tools file comes from the embedded constant: write
    // it before --check so the preflight can verify it landed.
    let tools_path = config.resolved_brain_tools_path();
    let tool_index = config.resolved_brain_tool_index();
    if let Err(e) = ensure_needle_tools(&tools_path) {
        eprintln!(
            "voice: could not write needle tools file {}: {e}",
            tools_path.display()
        );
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

    // Wyoming serve mode (Phase B3): expose STT + TTS over the
    // Wyoming protocol instead of listening on the mic. Needs the
    // MCP server and the brain only for the listen path, so this
    // returns before either is built.
    if let Some(addr) = &args.wyoming_serve {
        let stt = make_stt(&config)?;
        // Wyoming serve needs a real voice: explicit model wins,
        // otherwise the installed default voice (Phase D), else fail
        // plainly instead of serving silent TTS.
        let voice = config.resolved_tts_voice_model().ok_or_else(|| {
            anyhow!(
                "wyoming serve needs a Piper voice model — set tts.voice_model or install the default voice {} (see README)",
                config.default_tts_voice_path().display()
            )
        })?;
        let synth: Arc<dyn WavSynth> = Arc::new(PiperEngine {
            binary: config.tts_binary.clone(),
            voice_model: voice,
            player: config.tts_player.clone(),
        });
        let listener = TcpListener::bind(addr)?;
        eprintln!(
            "voice: wyoming server on {addr} (STT: {}; TTS: piper)",
            stt.describe()
        );
        WyomingServer::new(Arc::from(stt), synth).serve_on(listener)?;
        return Ok(());
    }

    // TTS: Piper when a voice model is configured, else log-and-print.
    // The voice is the
    // explicit model, or the installed default voice (Phase D:
    // en_US-lessac-medium, provisional until Kiel picks after hearing
    // samples) — a missing default file stays text-only, as before.
    // With --audio-out in a one-shot mode the reply goes to the file,
    // not the Pi speaker — so the service logs instead of speaking.
    let one_shot_audio_out =
        args.audio_out.is_some() && (args.text.is_some() || args.wav.is_some());
    let tts_box: Box<dyn TtsEngine> = if args.no_tts || one_shot_audio_out {
        Box::new(LogTts)
    } else if let Some(voice) = config.resolved_tts_voice_model() {
        Box::new(PiperEngine {
            binary: config.tts_binary.clone(),
            voice_model: voice,
            player: config.tts_player.clone(),
        })
    } else {
        eprintln!(
            "voice: no TTS voice model configured — replies stay text-only (install {} to {})",
            opensolar_voice::config::DEFAULT_TTS_VOICE_NAME,
            config.default_tts_voice_path().display()
        );
        Box::new(LogTts)
    };
    let tts: &dyn TtsEngine = tts_box.as_ref();

    let mcp = McpClient::spawn(
        &config.mcp_server_binary,
        &config.daemon_url,
        config.daemon_token.as_deref(),
    )
    .await?;

    // Brain (Phase B2): hybrid by default — the classifier first,
    // then the LLM step, which is always local Needle (offline-only).
    // Pure "needle" fails loudly when the binary is missing (explicit
    // choice); hybrid warns once and runs classifier-only.
    let needle = NeedleBrain::new(
        &config.brain_binary,
        &tools_path,
        Some(tool_index),
        config.brain_confidence_threshold,
    );
    let needle_present = needle.binary_present();
    let brain: Box<dyn opensolar_voice::brain::Brain> = match config.brain_engine.as_str() {
        "classifier" => Box::new(ClassifierBrain),
        "needle" => {
            if !needle_present {
                return Err(anyhow!(
                    "brain engine is 'needle' but `{}` was not found — install the Needle CLI binary or use --brain hybrid",
                    config.brain_binary
                ));
            }
            Box::new(needle)
        }
        "hybrid" => {
            let needle_opt: Option<Box<dyn opensolar_voice::brain::Brain>> = if needle_present {
                Some(Box::new(needle))
            } else {
                eprintln!(
                        "voice: needle `{}` not found — hybrid runs classifier-only until it is installed (see README)",
                        config.brain_binary
                    );
                None
            };
            Box::new(HybridBrain::new(needle_opt))
        }
        other => {
            return Err(anyhow!(
                "unknown brain engine {other:?} (want hybrid, classifier, or needle)"
            ));
        }
    };
    eprintln!("voice: brain: {}", brain.describe());

    // --text mode: no audio, no wake word, no STT.
    if let Some(text) = &args.text {
        let stub = StubStt {
            transcript: text.clone(),
        };
        let mut svc = VoiceService::new(&config, mcp, brain.as_ref(), &stub, tts);
        let outcome = svc.handle_text(text).await?;
        eprintln!("voice: [LOCAL] brain {}", outcome.brain);
        println!("{}", outcome.reply);
        if let Some(path) = &args.audio_out {
            // Audio is best-effort: the text reply already printed,
            // a Piper failure must not turn the turn into an error.
            if let Err(e) = write_reply_wav(&config, &outcome.reply, path) {
                eprintln!("voice: reply audio unavailable: {e}");
            }
        }
        return Ok(());
    }

    // --wav mode: transcribe one file, then handle it.
    if let Some(wav) = &args.wav {
        let pcm = WavFileSource::read_all(wav)?;
        let stt = make_stt(&config)?;
        let transcript = stt.transcribe(&pcm)?;
        eprintln!("voice: transcribed: {transcript}");
        let mut svc = VoiceService::new(&config, mcp, brain.as_ref(), stt.as_ref(), tts);
        let outcome = svc.handle_text(&transcript).await?;
        println!("{}", outcome.reply);
        if let Some(path) = &args.audio_out {
            if let Err(e) = write_reply_wav(&config, &outcome.reply, path) {
                eprintln!("voice: reply audio unavailable: {e}");
            }
        }
        return Ok(());
    }

    // listen mode: the real loop.
    let stt = make_stt(&config)?;
    let mut svc = VoiceService::new(&config, mcp, brain.as_ref(), stt.as_ref(), tts);
    let mut wake = OpenWakeWordDetector {
        command: config.wake_command.clone(),
        args: config.wake_args.clone(),
        model: config.wake_model.clone(),
        wake_word: config.wake_word.clone(),
    };
    if config.wake_word != "hey jarvis" && config.wake_model.is_none() {
        eprintln!(
            "voice: wake word {:?} has no wake.model — the detector's built-in hey_jarvis model will be used; set wake.model to a trained model for a custom word",
            config.wake_word
        );
    }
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

/// Synthesize `reply` with local Piper and write the .wav to `path`
/// (for `--audio-out`). Fails plainly when no Piper voice model is
/// installed — the daemon's voice-turn endpoint then returns the reply
/// as text only.
fn write_reply_wav(config: &VoiceConfig, reply: &str, path: &PathBuf) -> Result<()> {
    let voice = config.resolved_tts_voice_model().ok_or_else(|| {
        anyhow!(
            "no Piper voice model installed — cannot write reply audio (install {} to {})",
            opensolar_voice::config::DEFAULT_TTS_VOICE_NAME,
            config.default_tts_voice_path().display()
        )
    })?;
    let synth = PiperEngine {
        binary: config.tts_binary.clone(),
        voice_model: voice,
        player: config.tts_player.clone(),
    };
    let bytes = synth.synthesize(reply)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}
