//! Chat panel (voice AI Phase C, plan §8).
//!
//! The typed twin of the voice pipeline in the native app: same
//! read-only tools, same one-sentence answers, same refusal outside the
//! list. Cloud ONLY and off by default — the panel shells out to
//! `opensolarpi-voice --cloud --no-tts --text "<question>"`, so the
//! cloud brain, provider, and bring-your-own key live in voice.toml /
//! env exactly as for voice. If the binary is missing or cloud is not
//! configured, the panel shows the error instead of guessing; there is
//! no local fallback in the panel (the local brain answers voice, not
//! this box).
//!
//! The subprocess runs on a worker thread (see `Msg::Chat` in main.rs),
//! never on the UI thread — a cloud call takes seconds and must not
//! freeze the frame.

use std::process::Command;

/// Who said a line in the chat log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChatRole {
    You,
    Assistant,
}

/// One line in the chat log.
#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub from: ChatRole,
    pub text: String,
    /// Always true for assistant lines: the brain is the cloud, never
    /// local, in this panel.
    pub cloud: bool,
}

/// Panel state, kept on the `App` struct in main.rs.
#[derive(Default)]
pub struct ChatState {
    pub messages: Vec<ChatMessage>,
    pub input: String,
    pub busy: bool,
    /// Setup hint / last error, shown under the log.
    pub notice: String,
}

impl ChatState {
    pub fn new() -> Self {
        Self {
            notice: "Chat uses the cloud brain only — add your own API key to voice.toml ([cloud] enabled + api_key) or OPENSOLAR_VOICE_CLOUD_API_KEY, and make sure `opensolarpi-voice` is on PATH. No key, no chat.".to_string(),
            ..Default::default()
        }
    }
}

/// Parse one `--text` run: the reply is stdout (the binary prints
/// exactly the reply there), and the brain is read off the stderr
/// marker the binary logs (`voice: [CLOUD] ...` / `[LOCAL] ...`).
pub fn parse_voice_text_output(stdout: &str, stderr: &str) -> (String, bool) {
    let reply = stdout.trim().to_string();
    let cloud = stderr.contains("[CLOUD]");
    (reply, cloud)
}

/// Ask the voice service one question in `--text` mode (no mic, no wake
/// word, no STT) and return `(reply, cloud)`. `binary` is a parameter
/// so tests can point at a missing binary / a stub.
pub fn run_voice_text(binary: &str, question: &str) -> Result<(String, bool), String> {
    let output = Command::new(binary)
        .args(["--cloud", "--no-tts", "--text", question])
        .output()
        .map_err(|e| {
            format!(
                "`{binary}` not found ({e}) — install the voice service next to this app (Phase C) or on PATH."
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
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (reply, cloud) = parse_voice_text_output(&stdout, &stderr);
    if reply.is_empty() {
        return Err("voice service answered with an empty reply".to_string());
    }
    Ok((reply, cloud))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cloud_and_local_markers() {
        let (reply, cloud) = parse_voice_text_output(
            "Battery is at 75 percent.\n",
            "voice: [CLOUD] brain hybrid (cloud grok)\n",
        );
        assert_eq!(reply, "Battery is at 75 percent.");
        assert!(cloud);

        let (reply, cloud) = parse_voice_text_output(
            "Battery is at 75 percent.\n",
            "voice: [LOCAL] brain hybrid\n",
        );
        assert_eq!(reply, "Battery is at 75 percent.");
        assert!(!cloud);
    }

    #[test]
    fn missing_binary_is_a_plain_error() {
        let err = run_voice_text("opensolarpi-voice-definitely-not-here", "what's the battery at")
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
        let (reply, cloud) = run_voice_text("/bin/echo", "what's the battery at").unwrap();
        assert!(reply.contains("what's the battery at"), "{reply}");
        assert!(!cloud);
    }

    #[test]
    fn stub_script_round_trips_reply_and_cloud_flag() {
        // A stub voice binary: prints a fixed reply on stdout and the
        // [CLOUD] marker on stderr, ignoring the --text args.
        let dir = std::env::temp_dir().join("opensolarpi-chat-test-stub");
        let _ = std::fs::create_dir_all(&dir);
        let stub = dir.join("opensolarpi-voice");
        std::fs::write(
            &stub,
            "#!/bin/sh\nprintf 'Battery is at 75 percent.\\n'\nprintf 'voice: [CLOUD] brain hybrid\\n' >&2\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (reply, cloud) =
            run_voice_text(stub.to_str().unwrap(), "what's the battery at").unwrap();
        assert_eq!(reply, "Battery is at 75 percent.");
        assert!(cloud);
        let _ = std::fs::remove_file(&stub);
    }
}
