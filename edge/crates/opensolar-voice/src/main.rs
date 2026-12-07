//! `opensolarpi-voice` — on-device voice service (voice AI Phase D).
//!
//! Modes:
//! * `listen` (default): mic → wake word → capture → Whisper → hybrid
//!   brain (classifier first; cloud LLM when online, Needle when
//!   offline, for novel phrasing) → read-only MCP tools → spoken
//!   reply (cloud TTS when online, Piper when offline), on repeat.
//! * `--text "..."`: handle one transcript with no audio at all (proof /
//!   debugging path — no mic, no wake word, no STT).
//! * `--wav <file>`: transcribe one .wav file, then handle it.
//! * `--check`: preflight — report which runtimes/models are present.
//! * `--wyoming-serve <addr>`: serve STT + TTS over the Wyoming
//!   protocol on a TCP address instead of listening on the mic.
//!
//! Nothing here writes to the system. The only data source is the Phase A
//! read-only MCP server over stdio. The opt-in cloud path (off by
//! default) sends only the transcript (brain) or the reply text (TTS)
//! to the configured provider — never audio.

use anyhow::{anyhow, Result};
use clap::Parser;
use opensolar_voice::audio::{CommandAudioSource, WavFileSource};
use opensolar_voice::brain::{ensure_needle_tools, ClassifierBrain, HybridBrain, NeedleBrain};
use opensolar_voice::cloud::{cloud_provider, cloud_tts_provider, CloudBrain, ConnectivityMonitor};
use opensolar_voice::config::{SecretString, VoiceConfig};
use opensolar_voice::mcp::McpClient;
use opensolar_voice::pipeline::{CheckReport, VoiceService};
use opensolar_voice::stt::{SttEngine, StubStt, WhisperCppEngine};
use opensolar_voice::tts::{CloudTts, LogTts, PiperEngine, TtsEngine, WavSynth};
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

    /// Enable the cloud brain + cloud TTS (also
    /// OPENSOLAR_VOICE_CLOUD_ENABLED). Off by default.
    #[arg(long)]
    cloud: bool,

    /// Cloud LLM provider preset: openai, grok, gemini, mistral,
    /// deepseek, openrouter, ollama (also OPENSOLAR_VOICE_CLOUD_PROVIDER).
    #[arg(long)]
    cloud_provider: Option<String>,

    /// Cloud LLM model override (also OPENSOLAR_VOICE_CLOUD_MODEL).
    #[arg(long)]
    cloud_model: Option<String>,

    /// Cloud TTS provider: elevenlabs, openai, google, speechify,
    /// grok (also OPENSOLAR_VOICE_CLOUD_TTS_PROVIDER).
    #[arg(long)]
    cloud_tts: Option<String>,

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
    if let Some(t) = &args.daemon_token {
        config.daemon_token = Some(t.clone());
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
    if args.cloud {
        config.cloud_enabled = true;
    }
    if let Some(p) = &args.cloud_provider {
        config.cloud_provider = p.clone();
    }
    if let Some(m) = &args.cloud_model {
        config.cloud_model = Some(m.clone());
    }
    if let Some(t) = &args.cloud_tts {
        config.cloud_tts_provider = Some(t.clone());
    }

    if args.print_config {
        println!("{config:#?}");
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
        let stt = WhisperCppEngine::new(&config.stt_binary, &config.resolved_stt_model());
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
        WyomingServer::new(Arc::new(stt), synth).serve_on(listener)?;
        return Ok(());
    }

    // Connectivity monitor (Phase B3): one shared check serves the
    // cloud brain and cloud TTS. Built whenever either is configured.
    let monitor: Option<ConnectivityMonitor> = if config.cloud_enabled
        || config.cloud_tts_provider.is_some()
    {
        let check_url = if config.cloud_enabled {
            let preset = cloud_provider(&config.cloud_provider).ok_or_else(|| {
                anyhow!(
                    "unknown cloud provider {:?} (want openai, grok, gemini, mistral, deepseek, openrouter, or ollama)",
                    config.cloud_provider
                )
            })?;
            config
                .cloud_base_url
                .clone()
                .unwrap_or_else(|| preset.base_url.to_string())
        } else if let Some(name) = &config.cloud_tts_provider {
            let preset = cloud_tts_provider(name).ok_or_else(|| {
                anyhow!(
                    "unknown cloud TTS provider {name:?} (want elevenlabs, openai, google, speechify, or grok)"
                )
            })?;
            config
                .cloud_tts_base_url
                .clone()
                .unwrap_or_else(|| preset.base_url.to_string())
        } else {
            unreachable!()
        };
        Some(ConnectivityMonitor::new(
            check_url,
            config.cloud_check_interval_secs,
        ))
    } else {
        None
    };

    // TTS: Piper when a voice model is configured, else log-and-print.
    // A configured cloud TTS provider wraps it: cloud voice when
    // online, Piper when offline or the call fails. The voice is the
    // explicit model, or the installed default voice (Phase D:
    // en_US-lessac-medium, provisional until Kiel picks after hearing
    // samples) — a missing default file stays text-only, as before.
    let mut tts_box: Box<dyn TtsEngine> = if args.no_tts {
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
    if let Some(tts_name) = &config.cloud_tts_provider {
        let preset = cloud_tts_provider(tts_name).ok_or_else(|| {
            anyhow!(
                "unknown cloud TTS provider {tts_name:?} (want elevenlabs, openai, google, speechify, or grok)"
            )
        })?;
        let voice = config
            .cloud_tts_voice
            .clone()
            .or_else(|| preset.default_voice.map(str::to_string));
        match voice {
            Some(voice) => {
                let base = config
                    .cloud_tts_base_url
                    .clone()
                    .unwrap_or_else(|| preset.base_url.to_string());
                tts_box = Box::new(CloudTts::new(
                    preset,
                    base,
                    voice,
                    config.resolved_cloud_tts_api_key().cloned(),
                    config.cloud_llm_timeout_secs,
                    monitor
                        .clone()
                        .expect("monitor built when cloud TTS is configured"),
                    tts_box,
                    config.tts_player.clone(),
                ));
            }
            None => {
                eprintln!(
                    "voice: cloud TTS provider {tts_name} needs a voice — set cloud.tts_voice; using local TTS"
                );
            }
        }
    }
    let tts: &dyn TtsEngine = tts_box.as_ref();

    let mcp = McpClient::spawn(
        &config.mcp_server_binary,
        &config.daemon_url,
        config.daemon_token.as_deref(),
    )
    .await?;

    // Brain (Phase B2 + B3): hybrid by default — the classifier first,
    // then the LLM step. The LLM step is the cloud model when online
    // (and enabled), local Needle when offline or the call fails.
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
            if config.cloud_enabled {
                let preset = cloud_provider(&config.cloud_provider).ok_or_else(|| {
                    anyhow!(
                        "unknown cloud provider {:?} (want openai, grok, gemini, mistral, deepseek, openrouter, or ollama)",
                        config.cloud_provider
                    )
                })?;
                let base = config
                    .cloud_base_url
                    .clone()
                    .unwrap_or_else(|| preset.base_url.to_string());
                let model = config
                    .cloud_model
                    .clone()
                    .unwrap_or_else(|| preset.default_model.to_string());
                let api_key = config.cloud_api_key.clone().or_else(|| {
                    if preset.key_env.is_empty() {
                        None
                    } else {
                        std::env::var(preset.key_env)
                            .ok()
                            .filter(|v| !v.is_empty())
                            .map(SecretString::new)
                    }
                });
                let cloud = CloudBrain::new(
                    &config.cloud_provider,
                    &base,
                    &model,
                    api_key,
                    config.cloud_llm_timeout_secs,
                );
                Box::new(HybridBrain::with_cloud(
                    needle_opt,
                    Box::new(cloud),
                    monitor
                        .clone()
                        .expect("monitor built when cloud is enabled"),
                ))
            } else {
                Box::new(HybridBrain::new(needle_opt))
            }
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
        eprintln!(
            "voice: [{}] brain {}",
            if outcome.cloud { "CLOUD" } else { "LOCAL" },
            outcome.brain
        );
        println!("{}", outcome.reply);
        return Ok(());
    }

    // --wav mode: transcribe one file, then handle it.
    if let Some(wav) = &args.wav {
        let pcm = WavFileSource::read_all(wav)?;
        let stt = WhisperCppEngine::new(&config.stt_binary, &config.resolved_stt_model());
        let transcript = stt.transcribe(&pcm)?;
        eprintln!("voice: transcribed: {transcript}");
        let mut svc = VoiceService::new(&config, mcp, brain.as_ref(), &stt, tts);
        let outcome = svc.handle_text(&transcript).await?;
        println!("{}", outcome.reply);
        return Ok(());
    }

    // listen mode: the real loop.
    let stt = WhisperCppEngine::new(&config.stt_binary, &config.resolved_stt_model());
    let mut svc = VoiceService::new(&config, mcp, brain.as_ref(), &stt, tts);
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
