//! Persistent voice bar (offline-only voice rework, Dec 2026).
//!
//! The old Chat panel was cloud-only — it shelled out to
//! `opensolarpi-voice --cloud --no-tts --text`, needed a
//! bring-your-own API key, and showed a CLOUD chip. All of that is
//! gone with the cloud brain. Voice now lives in a top strip on
//! every screen (see `App::voice_bar` in main.rs): a mic button for
//! push-to-talk, a one-line last exchange, and a typed-question box
//! — all local, all through the same read-only tools as voice.
//!
//! - Typed: `opensolarpi-voice --no-tts --text "<question>"`.
//! - Mic: `arecord` (ALSA, standard on Pi OS) captures 16 kHz mono
//!   WAV, then `opensolarpi-voice --no-tts --wav <file> --audio-out
//!   <reply.wav>`; the Piper reply is played back with `aplay` when
//!   a voice model is installed, and the turn still succeeds as text
//!   only when it is not.
//! - The always-on "hey Jarvis" listener is the Pi-side
//!   `opensolarpi-voice` listen process, not this app: the bar polls
//!   the daemon's `GET /api/v1/voice/status` (see `Msg::VoiceStatus`)
//!   to show whether it is running. The browser cannot cheaply run
//!   openWakeWord continuously, and neither can this app — the
//!   wake-word detector lives where the microphone lives.
//!
//! Everything that blocks runs on a worker thread (see `Msg::Voice`
//! in main.rs), never on the UI thread — a TinyASR + Needle turn
//! takes seconds and must not freeze the frame.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The voice binary: installed layout first (version dir is not on
/// PATH), then bare name for dev installs. A function, not a const,
/// so the check happens at call time.
pub fn voice_binary() -> String {
    if let Ok(b) = std::env::var("OPENSOLAR_VOICE_BINARY") {
        if !b.is_empty() {
            return b;
        }
    }
    let installed = "/opt/opensolar/versions/current/opensolarpi-voice";
    if std::path::Path::new(installed).exists() {
        return installed.to_string();
    }
    "opensolarpi-voice".to_string()
}

/// `--config /etc/opensolarpi/voice.toml` when it exists, so egui
/// turns use the same config as the systemd listener.
fn config_args() -> Vec<String> {
    let path = std::env::var("OPENSOLAR_VOICE_CONFIG")
        .unwrap_or_else(|_| "/etc/opensolarpi/voice.toml".to_string());
    if std::path::Path::new(&path).exists() {
        vec!["--config".to_string(), path]
    } else {
        Vec::new()
    }
}

/// How often the bar re-polls the daemon's voice status.
const STATUS_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(20);

/// Whether the Pi-side always-on wake-word listener is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ListenerState {
    #[default]
    Unknown,
    Listening,
    Off,
    Unavailable,
}

/// State for the persistent voice bar, kept on the `App` struct.
pub struct VoiceBarState {
    pub input: String,
    /// A turn (typed or voice) is running on a worker thread.
    pub busy: bool,
    /// `arecord` is capturing right now.
    pub recording: bool,
    /// Last exchange, one line: `“<transcript>” — <reply>`.
    pub last_line: String,
    /// Setup hint / last error, shown under the bar when non-empty.
    pub notice: String,
    pub listener: ListenerState,
    pub status_at: Option<Instant>,
    /// A status poll thread is in flight.
    pub polling: bool,
}

impl VoiceBarState {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            busy: false,
            recording: false,
            last_line: "Voice is offline-only — tap TALK or type a question.".to_string(),
            notice: String::new(),
            listener: ListenerState::Unknown,
            status_at: None,
            polling: false,
        }
    }

    /// True when the listener status is stale enough to re-poll and
    /// no poll is already running.
    pub fn poll_due(&self) -> bool {
        !self.polling
            && self
                .status_at
                .map(|t| t.elapsed() > STATUS_POLL_INTERVAL)
                .unwrap_or(true)
    }
}

impl Default for VoiceBarState {
    fn default() -> Self {
        Self::new()
    }
}

/// Fresh per-turn temp dir (single-user app, one turn at a time).
pub fn temp_turn_dir() -> PathBuf {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("osp_egui_voice_{}_{}", std::process::id(), ms));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The transcript the voice binary logs on stderr in `--wav` mode
/// (`voice: transcribed: …`).
pub fn parse_transcript(stderr: &str) -> String {
    stderr
        .lines()
        .find_map(|l| l.strip_prefix("voice: transcribed: "))
        .unwrap_or("")
        .to_string()
}

/// Ask the voice service one typed question (`--text` mode: no mic,
/// no wake word, no STT) and return the reply (stdout). `binary` is
/// a parameter so tests can point at a missing binary / a stub.
pub fn run_voice_text(binary: &str, question: &str) -> Result<String, String> {
    let mut args = config_args();
    args.extend(["--no-tts".to_string(), "--text".to_string(), question.to_string()]);
    let output = Command::new(binary)
        .args(&args)
        .output()
        .map_err(|e| {
            format!(
                "`{binary}` not found ({e}) — install the voice service next to this app or on PATH."
            )
        })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let last = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("voice service failed")
            .trim()
            .to_string();
        return Err(last);
    }
    let reply = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if reply.is_empty() {
        return Err("voice service answered with an empty reply".to_string());
    }
    Ok(reply)
}

/// One push-to-talk turn from a recorded WAV: transcribe + answer,
/// writing the Piper reply to `out_wav` when a voice model is
/// installed. Returns `(transcript, reply, audio_written)`. The
/// voice binary treats reply audio as best-effort, so a Piper
/// failure still returns the text answer and the turn runs once.
pub fn run_voice_wav(
    binary: &str,
    wav: &PathBuf,
    out_wav: &PathBuf,
) -> Result<(String, String, bool), String> {
    let mut with_audio = config_args();
    with_audio.extend([
        "--no-tts".to_string(),
        "--wav".to_string(),
        wav.to_string_lossy().into_owned(),
        "--audio-out".to_string(),
        out_wav.to_string_lossy().into_owned(),
    ]);
    let (transcript, reply) = run_voice_wav_once(binary, &with_audio)?;
    Ok((transcript, reply, out_wav.exists()))
}

fn run_voice_wav_once(binary: &str, args: &[String]) -> Result<(String, String), String> {
    let output = Command::new(binary).args(args).output().map_err(|e| {
        format!(
            "`{binary}` not found ({e}) — install the voice service next to this app or on PATH."
        )
    })?;
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("voice service failed")
            .trim()
            .to_string();
        return Err(last);
    }
    let reply = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if reply.is_empty() {
        return Err("voice service answered with an empty reply".to_string());
    }
    Ok((parse_transcript(&stderr), reply))
}

/// True when `arecord` (ALSA) is on PATH — the mic capture path.
/// False on machines without ALSA (e.g. a desktop without it): the
/// bar then says so plainly instead of failing silently.
pub fn arecord_available() -> bool {
    // Cached: this runs on the UI thread at TALK tap; probing PATH
    // with a fork+exec every tap is wasteful.
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        Command::new("arecord")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    })
}

/// Start capturing 16 kHz mono WAV to `wav_path`. The caller kills
/// the child to stop (tap TALK again); `arecord` finalizes the WAV
/// header on exit, so the file is a valid WAV afterwards.
pub fn spawn_arecord(wav_path: &PathBuf) -> Result<Child, String> {
    Command::new("arecord")
        .args([
            "-f",
            "S16_LE",
            "-r",
            "16000",
            "-c",
            "1",
            &wav_path.to_string_lossy(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            format!(
                "could not start `arecord` ({e}) — install alsa-utils for microphone capture, or type instead"
            )
        })
}

/// Play a reply WAV with `aplay`. Best-effort: a missing player (or
/// a failed spawn) is silent — the text reply still shows. The
/// child is always reaped on a helper thread (Phase 1.4: the old
/// detached spawn leaked a zombie per voice turn).
pub fn play_wav_file(wav_path: &PathBuf) {
    if let Ok(mut child) = Command::new("aplay")
        .arg("-q")
        .arg(wav_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Play a reply WAV, then remove its temp directory — only after
/// `aplay` has finished reading it. (The caller used to
/// `remove_dir_all` immediately after the detached spawn, racing
/// playback and leaking the zombie.)
pub fn play_wav_file_and_cleanup(wav_path: &PathBuf, dir: &PathBuf) {
    let wav_path = wav_path.clone();
    let dir = dir.clone();
    std::thread::spawn(move || {
        if let Ok(mut child) = Command::new("aplay")
            .arg("-q")
            .arg(&wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_parses_from_stderr() {
        assert_eq!(
            parse_transcript(
                "voice: listening for \"hey jarvis\"\nvoice: transcribed: what is the battery at\n"
            ),
            "what is the battery at"
        );
        assert_eq!(parse_transcript("voice: no speech transcribed\n"), "");
    }

    #[test]
    fn missing_binary_is_a_plain_error() {
        let err = run_voice_text(
            "opensolarpi-voice-definitely-not-here",
            "what's the battery at",
        )
        .unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    #[test]
    fn failing_stub_reports_its_last_stderr_line() {
        // `false` exits 1 with no output — the generic failure line.
        let err = run_voice_text("false", "what's the battery at").unwrap_err();
        assert!(err.contains("voice service failed"), "{err}");
    }

    #[test]
    fn echo_binary_round_trips_as_a_reply() {
        // /bin/echo prints its args: the --text question comes back as
        // the "reply", which proves the success path parses stdout.
        let reply = run_voice_text("/bin/echo", "what's the battery at").unwrap();
        assert!(reply.contains("what's the battery at"), "{reply}");
    }

    #[test]
    fn wav_stub_round_trips_transcript_reply_and_audio() {
        // A stub voice binary: prints a fixed reply on stdout, the
        // transcript marker on stderr, and touches the --audio-out
        // file — the full push-to-talk success path.
        let dir = std::env::temp_dir().join("opensolarpi-voicebar-test-stub");
        let _ = std::fs::create_dir_all(&dir);
        let stub = dir.join("opensolarpi-voice");
        std::fs::write(
            &stub,
            "#!/bin/sh\nprintf 'Battery is at 75 percent.\\n'\nprintf 'voice: transcribed: what is the battery at\\n' >&2\n# Touch every .wav arg: the input (already exists) and the --audio-out file.\nfor a in \"$@\"; do case \"$a\" in *.wav) touch \"$a\";; esac; done\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let in_wav = dir.join("in.wav");
        let out_wav = dir.join("out.wav");
        std::fs::write(&in_wav, b"RIFFfake").unwrap();
        let (transcript, reply, audio) =
            run_voice_wav(stub.to_str().unwrap(), &in_wav, &out_wav).unwrap();
        assert_eq!(transcript, "what is the battery at");
        assert_eq!(reply, "Battery is at 75 percent.");
        assert!(audio);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_stub_without_piper_falls_back_to_text_only() {
        // The voice binary treats reply audio as best-effort: with
        // no Piper voice it still exits 0, prints the reply, and
        // writes no --audio-out file. The turn answers, audio=false,
        // and runs exactly once.
        let dir = std::env::temp_dir().join("opensolarpi-voicebar-test-nopiper");
        let _ = std::fs::create_dir_all(&dir);
        let stub = dir.join("opensolarpi-voice");
        std::fs::write(
            &stub,
            "#!/bin/sh\nprintf 'Battery is at 75 percent.\\n'\nprintf 'voice: transcribed: what is the battery at\\n' >&2\nprintf 'voice: reply audio unavailable\\n' >&2\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let in_wav = dir.join("in.wav");
        let out_wav = dir.join("out.wav");
        let _ = std::fs::remove_file(&out_wav);
        std::fs::write(&in_wav, b"RIFFfake").unwrap();
        let (transcript, reply, audio) =
            run_voice_wav(stub.to_str().unwrap(), &in_wav, &out_wav).unwrap();
        assert_eq!(transcript, "what is the battery at");
        assert_eq!(reply, "Battery is at 75 percent.");
        assert!(!audio);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
