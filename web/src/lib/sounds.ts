import { writable } from 'svelte/store';

/**
 * LCARS sound effects — 100% synthesized, original, no audio files.
 *
 * Nothing here is copied or downloaded Star Trek audio: every sound is
 * a few oscillator notes built with the Web Audio API at play time, in
 * the spirit of LCARS beeps/chirps (short sine/triangle blips, two-note
 * chirps). No recordings, no samples, no external assets.
 *
 * Rules:
 * - OFF by default. The toggle (SoundToggle.svelte) is the only way to
 *   turn sounds on, and the choice persists in localStorage.
 * - LCARS theme only. `setLcarsActive()` is driven by the app shell from
 *   the active theme id; playback is a no-op under any other theme, even
 *   if sounds were previously enabled.
 * - Autoplay rules respected: the AudioContext is only created/resumed
 *   from a user gesture (toggle click, button tap, tab change). Alert
 *   chirps — which fire from live-data changes, not gestures — only play
 *   if a context already exists and is running; otherwise they are
 *   silently skipped until the user has interacted once.
 */

const STORAGE_KEY = 'opensolarpi-lcars-sound';

export type SoundName = 'tap' | 'view' | 'blip' | 'alert';

function loadEnabled(): boolean {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'on';
  } catch {
    return false;
  }
}

/** Persisted on/off state. Default: off. */
export const soundEnabled = writable<boolean>(loadEnabled());

let enabled = false;
let lcarsActive = false;
soundEnabled.subscribe((v) => {
  enabled = v;
  try {
    localStorage.setItem(STORAGE_KEY, v ? 'on' : 'off');
  } catch {
    // private mode etc. — sounds just won't persist
  }
});

/** Called by the app shell whenever the active theme changes. */
export function setLcarsActive(active: boolean) {
  lcarsActive = active;
}

let ctx: AudioContext | null = null;

/** Create/resume the context. Call ONLY from a user-gesture handler. */
function ensureCtx(): AudioContext | null {
  if (typeof window === 'undefined') return null;
  try {
    if (!ctx) {
      const AC =
        window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!AC) return null;
      ctx = new AC();
    }
    if (ctx.state === 'suspended') void ctx.resume();
    return ctx.state === 'running' ? ctx : null;
  } catch {
    return null;
  }
}

interface Note {
  freq: number;
  /** Optional glide target (chirp). */
  endFreq?: number;
  dur: number; // seconds
  delay?: number; // seconds after the previous note ends
  type?: OscillatorType;
  gain?: number;
}

const RECIPES: Record<SoundName, Note[]> = {
  // Single short blip — plain button taps.
  tap: [{ freq: 880, dur: 0.06, type: 'sine', gain: 0.14 }],
  // Two-note rising chirp — view/tab changes.
  view: [
    { freq: 660, dur: 0.07, type: 'triangle', gain: 0.12 },
    { freq: 990, dur: 0.09, type: 'triangle', gain: 0.12, delay: 0.02 }
  ],
  // Quick up-chirp — theme picked / confirm actions.
  blip: [{ freq: 740, endFreq: 1180, dur: 0.09, type: 'sine', gain: 0.13 }],
  // Soft low two-tone — status alerts (battery low, grid outage, fault).
  // Deliberately gentle: low gain, lower pitches, no repeat.
  alert: [
    { freq: 520, dur: 0.12, type: 'sine', gain: 0.11 },
    { freq: 392, dur: 0.18, type: 'sine', gain: 0.11, delay: 0.05 }
  ]
};

function playNotes(c: AudioContext, notes: Note[]) {
  let t = c.currentTime + 0.01;
  for (const n of notes) {
    const osc = c.createOscillator();
    const g = c.createGain();
    osc.type = n.type ?? 'sine';
    osc.frequency.setValueAtTime(n.freq, t);
    if (n.endFreq) osc.frequency.exponentialRampToValueAtTime(n.endFreq, t + n.dur);
    const peak = n.gain ?? 0.12;
    g.gain.setValueAtTime(0.0001, t);
    g.gain.exponentialRampToValueAtTime(peak, t + 0.008);
    g.gain.exponentialRampToValueAtTime(0.0001, t + n.dur);
    osc.connect(g).connect(c.destination);
    osc.start(t);
    osc.stop(t + n.dur + 0.02);
    t += n.dur + (n.delay ?? 0);
  }
}

function canPlay(): boolean {
  return enabled && lcarsActive;
}

/**
 * Play a UI sound. Call only from user-gesture handlers (clicks, taps,
 * tab changes) — it creates/resumes the AudioContext there, which is
 * what the browser autoplay policy requires.
 */
export function playUiSound(name: SoundName) {
  if (!canPlay()) return;
  const c = ensureCtx();
  if (!c) return;
  playNotes(c, RECIPES[name]);
}

/**
 * Play the soft alert chirp on a status transition (battery low, grid
 * outage, new fault). NOT gesture-triggered, so it only sounds if the
 * AudioContext already exists and is running (i.e. the user has
 * interacted with the page at least once since enabling sounds).
 * Otherwise it is silently skipped — never a surprise autoplay attempt.
 */
export function playAlertSound() {
  if (!canPlay()) return;
  if (!ctx || ctx.state !== 'running') return;
  playNotes(ctx, RECIPES.alert);
}

/** Toggle sounds on/off. Called from the toggle button (a user gesture),
 * so enabling immediately resumes the context and plays a confirmation. */
export function setSoundEnabled(on: boolean) {
  soundEnabled.set(on);
  if (on) {
    const c = ensureCtx();
    if (c) playNotes(c, RECIPES.blip);
  }
}
