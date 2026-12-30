<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import {
    fetchVoiceStatus,
    postVoiceText,
    postVoiceTurn,
    playReplyAudio,
    startMicRecording,
    type MicRecorder
  } from '../voice';

  /**
   * Persistent title-bar voice listener (offline-only voice rework).
   *
   * Lives in the topbar on EVERY page, between the site name and the
   * LAN/Tailscale chip. Wake-word split, stated plainly: the browser
   * does NOT listen for "hey Jarvis" — it cannot cheaply run
   * openWakeWord continuously. The always-on listener is the Pi-side
   * `opensolarpi-voice listen` process; this bar polls GET
   * /api/v1/voice/status (every 20 s, only while the page is visible)
   * to show whether that listener is live, and the mic button is the
   * push-to-talk path: record → 16 kHz mono WAV → POST
   * /api/v1/voice/turn → transcript + reply shown inline here, reply
   * audio played when the Pi has a Piper voice installed.
   *
   * Typed input: POST /api/v1/voice/text runs the same local
   * pipeline on typed text (classifier + Needle, Piper reply audio
   * when a voice model is installed).
   */

  type ListenerState = 'unknown' | 'listening' | 'off' | 'unavailable';

  let wakeWord = $state('hey jarvis');
  let listener = $state<ListenerState>('unknown');
  let statusLine = $state('Checking voice…');
  let statusTitle = $state('Asking the Pi whether its hey-Jarvis listener is running.');
  let recording = $state(false);
  let busy = $state(false);
  let typed = $state('');
  let recorder: MicRecorder | null = null;
  let pollTimer: ReturnType<typeof setInterval> | null = null;

  function showStatus() {
    if (recording) {
      statusLine = 'Listening… tap mic to stop';
    } else if (busy) {
      statusLine = 'Thinking…';
    } else if (listener === 'listening') {
      statusLine = `Listening for ${wakeWord}`;
    } else if (listener === 'off') {
      statusLine = 'Listener off';
    } else if (listener === 'unavailable') {
      statusLine = 'Voice unavailable';
    } else {
      statusLine = 'Checking voice…';
    }
  }

  async function pollStatus() {
    if (document.visibilityState !== 'visible') return;
    // The bar is display:none at <=900px (app.css) — don't poll a
    // status nobody can see.
    if (window.matchMedia('(max-width: 900px)').matches) return;
    try {
      const s = await fetchVoiceStatus();
      listener = s.listening ? 'listening' : 'off';
      if (s.wake_word) wakeWord = s.wake_word;
      statusTitle = s.listening
        ? `The Pi is listening for "${wakeWord}" right now.`
        : 'The Pi wake-word listener is not running — the mic button still works for push-to-talk.';
    } catch (e) {
      // 401 (not signed in as Edge Admin) or daemon down: the bar
      // still renders; push-to-talk reports the real error when used.
      listener = 'unavailable';
      statusTitle =
        e instanceof Error && /401/.test(e.message)
          ? 'Sign in as Edge Admin to see the Pi listener state.'
          : 'Could not reach the voice status endpoint.';
    }
    showStatus();
  }

  function onVisibility() {
    if (document.visibilityState === 'visible') void pollStatus();
  }

  async function toggleMic() {
    if (busy) return;
    if (recording) {
      // Stop, encode, send the turn.
      const rec = recorder;
      recorder = null;
      recording = false;
      busy = true;
      showStatus();
      try {
        const wav = await rec!.stop();
        const turn = await postVoiceTurn(wav);
        statusLine = turn.transcript
          ? `“${turn.transcript}” — ${turn.reply}`
          : turn.reply;
        statusTitle = 'Last voice turn. The reply audio plays when the Pi has a Piper voice installed.';
        if (turn.audio_base64) await playReplyAudio(turn.audio_base64);
      } catch (e) {
        statusLine = e instanceof Error ? e.message : 'Voice turn failed.';
        statusTitle = statusLine;
      } finally {
        busy = false;
        // After a few seconds the bar goes back to listener status.
        setTimeout(() => {
          if (!recording && !busy) showStatus();
        }, 12000);
      }
      return;
    }
    // Start recording.
    try {
      recorder = await startMicRecording();
      recording = true;
      showStatus();
    } catch (e) {
      const msg =
        e instanceof Error && e.name === 'NotAllowedError'
          ? 'Microphone blocked — allow mic access in the browser to talk.'
          : e instanceof Error && e.name === 'NotFoundError'
            ? 'No microphone found on this device.'
            : e instanceof Error
              ? e.message
              : 'Could not start the microphone.';
      statusLine = msg;
      statusTitle = msg;
    }
  }

  async function submitTyped() {
    const q = typed.trim();
    if (!q || busy || recording) return;
    typed = '';
    busy = true;
    showStatus();
    try {
      const turn = await postVoiceText(q);
      statusLine = `“${q}” — ${turn.reply}`;
      statusTitle = 'Last typed turn. The reply audio plays when the Pi has a Piper voice installed.';
      if (turn.audio_base64) await playReplyAudio(turn.audio_base64);
    } catch (e) {
      statusLine = e instanceof Error ? e.message : 'Voice text turn failed.';
      statusTitle = statusLine;
    } finally {
      busy = false;
      setTimeout(() => {
        if (!recording && !busy) showStatus();
      }, 12000);
    }
  }

  const mobileMq = typeof window !== 'undefined' ? window.matchMedia('(max-width: 900px)') : null;
  function onMqChange() {
    if (!mobileMq?.matches) void pollStatus();
  }

  onMount(() => {
    void pollStatus();
    pollTimer = setInterval(() => void pollStatus(), 20_000);
    document.addEventListener('visibilitychange', onVisibility);
    mobileMq?.addEventListener('change', onMqChange);
  });

  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
    document.removeEventListener('visibilitychange', onVisibility);
    mobileMq?.removeEventListener('change', onMqChange);
    recorder?.cancel();
  });
</script>

<div class="tbv" role="group" aria-label="Voice assistant">
  <button
    class="tbv-mic"
    class:recording
    class:busy
    onclick={toggleMic}
    disabled={busy}
    aria-label={recording ? 'Stop recording and send' : 'Talk to Jarvis — push to talk'}
    title={recording ? 'Tap to stop and send' : 'Push to talk — records, sends to the Pi, answers here'}
  >
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 2a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z" /><path d="M19 10v1a7 7 0 0 1-14 0v-1M12 18v4" /></svg>
    <span class="tbv-dot" class:live={listener === 'listening'} class:off={listener === 'off' || listener === 'unavailable'} aria-hidden="true"></span>
  </button>
  <span class="tbv-line" title={statusTitle}>{statusLine}</span>
  <input
    class="tbv-input"
    type="text"
    placeholder="Type a question…"
    bind:value={typed}
    disabled={busy || recording}
    aria-label="Type a question for Jarvis"
    title="Type a question — answered locally by the Pi, same as the mic"
    onkeydown={(e) => {
      if (e.key === 'Enter') submitTyped();
    }}
  />
</div>

<style>
  .tbv {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: 1 1 auto;
    min-width: 0;
  }
  .tbv-mic {
    position: relative;
    flex: 0 0 auto;
    width: 36px;
    height: 36px;
    border-radius: 10px;
    display: grid;
    place-items: center;
    background: var(--surface);
    border: 1px solid var(--border);
    box-shadow: 0 1px 2px rgba(20, 26, 18, 0.05), 0 8px 24px rgba(20, 26, 18, 0.06);
    color: var(--text);
    cursor: pointer;
    font-family: inherit;
  }
  .tbv-mic svg {
    width: 18px;
    height: 18px;
  }
  .tbv-mic:hover:not(:disabled) {
    border-color: var(--border-strong);
  }
  .tbv-mic:disabled {
    opacity: 0.6;
    cursor: default;
  }
  .tbv-mic.recording {
    border-color: var(--danger, #ff5a5a);
    color: var(--danger, #ff5a5a);
    animation: tbv-pulse 1.2s ease-in-out infinite;
  }
  @keyframes tbv-pulse {
    0%, 100% { transform: scale(1); }
    50% { transform: scale(1.07); }
  }
  .tbv-dot {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-faint);
  }
  .tbv-dot.live {
    background: var(--battery);
  }
  .tbv-dot.off {
    background: var(--danger, #ff5a5a);
  }
  .tbv-line {
    flex: 1 1 auto;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 12.5px;
    color: var(--text-muted);
  }
  .tbv-input {
    flex: 0 1 180px;
    min-width: 0;
    height: 36px;
    padding: 0 10px;
    border-radius: 10px;
    border: 1px solid var(--border);
    background: var(--surface);
    color: var(--text);
    font: inherit;
    font-size: 13px;
  }
  .tbv-input::placeholder {
    color: var(--text-faint);
  }
  .tbv-input:focus {
    outline: 2px solid var(--solar, #ffb000);
    outline-offset: -1px;
  }
  @media (max-width: 900px) {
    .tbv-input {
      display: none;
    }
    .tbv-line {
      max-width: 140px;
    }
  }
  @media (max-width: 480px) {
    .tbv {
      gap: 6px;
    }
    .tbv-line {
      max-width: 96px;
      font-size: 12px;
    }
  }
</style>
