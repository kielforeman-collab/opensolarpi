// Chat panel logic (voice AI Phase C, plan §8).
//
// The GUI chat panel is the typed twin of the voice pipeline: same
// read-only tools, same one-sentence answers (plan §10), same refusal
// for anything outside the list. The differences are the channel and
// the brain:
//
// * Typed, not spoken — no wake word, no STT, no TTS.
// * Cloud ONLY, off by default: it needs a bring-your-own API key, and
//   there is no local fallback in the browser (the local brain lives in
//   the `opensolarpi-voice` binary, not in this page). No key, no chat.
// * The cloud model only PICKS the tool. The answer is formatted
//   locally from the daemon's read-only data, with the same rules as
//   `edge/crates/opensolar-voice/src/answer.rs` — one sentence, kW to
//   one decimal, SoC as a whole percent, kWh to one decimal, stale data
//   announced as stale, never a frozen number read as live. A model
//   that answers in free text instead of calling a tool gets the
//   refusal, never a spoken-style guess.
//
// The API key is passed in by the caller (the Svelte panel keeps it in
// localStorage) and is never logged or stored by this module. Only the
// typed question leaves the browser for the provider; only the reply
// text comes back. Tool calls run against the daemon's own read-only
// GET endpoints through the injected `daemonFetch` (the panel passes
// `apiFetch`, which already handles LAN / tailnet).

export const REFUSAL = "I can't do that.";

export type ChatProviderName =
  | 'openai'
  | 'grok'
  | 'gemini'
  | 'mistral'
  | 'deepseek'
  | 'openrouter';

export interface ChatProvider {
  name: ChatProviderName;
  label: string;
  baseUrl: string;
  defaultModel: string;
}

// Same presets as the voice service's cloud brain
// (`edge/crates/opensolar-voice/src/cloud.rs`), minus ollama: ollama is
// a LAN endpoint (127.0.0.1:11434 on the Pi) and is not reachable from
// the browser, so it is not a chat-panel provider.
export const CHAT_PROVIDERS: ChatProvider[] = [
  { name: 'openai', label: 'OpenAI', baseUrl: 'https://api.openai.com/v1', defaultModel: 'gpt-4o-mini' },
  { name: 'grok', label: 'Grok (xAI)', baseUrl: 'https://api.x.ai/v1', defaultModel: 'grok-4' },
  { name: 'gemini', label: 'Gemini', baseUrl: 'https://generativelanguage.googleapis.com/v1beta/openai', defaultModel: 'gemini-2.5-flash' },
  { name: 'mistral', label: 'Mistral', baseUrl: 'https://api.mistral.ai/v1', defaultModel: 'mistral-small-latest' },
  { name: 'deepseek', label: 'DeepSeek', baseUrl: 'https://api.deepseek.com/v1', defaultModel: 'deepseek-chat' },
  { name: 'openrouter', label: 'OpenRouter (incl. Claude)', baseUrl: 'https://openrouter.ai/api/v1', defaultModel: 'anthropic/claude-sonnet-4' }
];

export function chatProvider(name: string): ChatProvider | undefined {
  return CHAT_PROVIDERS.find((p) => p.name === name);
}

export interface ChatSettings {
  provider: ChatProviderName;
  model?: string;
  apiKey: string;
  baseUrl?: string;
}

export type ChatIntent =
  | 'solar_now'
  | 'charge_rate'
  | 'battery'
  | 'total_load'
  | 'generator'
  | 'string_power'
  | 'solar_today'
  | 'load_today'
  | 'alerts'
  | 'show_view'
  | 'status_summary'
  | 'unknown';

export interface ToolData {
  metricsText?: string;
  totalsText?: string;
  alertsText?: string;
}

export const fmtKw = (watts: number): string => `${(watts / 1000).toFixed(1)} kilowatts`;
export const fmtKwh = (kwh: number): string => `${kwh.toFixed(1)} kilowatt-hours`;
export const fmtPct = (pct: number): string => `${pct.toFixed(0)} percent`;

/** Extract the JSON value from tool text, which may carry a plain-language header first. */
export function jsonOf(text: string): unknown | undefined {
  const start = text.search(/[{[]/);
  if (start < 0) return undefined;
  try {
    return JSON.parse(text.slice(start));
  } catch {
    return undefined;
  }
}

export function isStale(metricsText: string): boolean {
  if (metricsText.startsWith('STALE DATA')) return true;
  const v = jsonOf(metricsText) as Record<string, unknown> | undefined;
  return v !== undefined && typeof v === 'object' && v !== null && v.stale === true;
}

export function ageSeconds(metricsText: string): number | undefined {
  const v = jsonOf(metricsText) as Record<string, unknown> | undefined;
  if (!v || typeof v !== 'object') return undefined;
  const age = v.age_seconds;
  return typeof age === 'number' ? Math.floor(age) : undefined;
}

function findNumber(obj: unknown, candidates: string[]): number | undefined {
  if (obj === null || typeof obj !== 'object') return undefined;
  const root = obj as Record<string, unknown>;
  for (const cand of candidates) {
    let cur: unknown = root;
    let ok = true;
    for (const part of cand.split('.')) {
      if (cur === null || typeof cur !== 'object' || !(part in (cur as Record<string, unknown>))) {
        ok = false;
        break;
      }
      cur = (cur as Record<string, unknown>)[part];
    }
    if (ok && typeof cur === 'number') return cur;
  }
  return undefined;
}

function stringPowerW(metrics: unknown, n: number): number | undefined {
  const m = metrics as Record<string, unknown> | undefined;
  const inverters = m?.inverters;
  if (!Array.isArray(inverters)) return undefined;
  for (const inv of inverters) {
    const mppts = (inv as Record<string, unknown>)?.mppts;
    if (!Array.isArray(mppts)) continue;
    for (const mp of mppts) {
      const rec = mp as Record<string, unknown>;
      const idx = rec.index;
      if (idx === n - 1 || idx === n) {
        return typeof rec.power_w === 'number' ? rec.power_w : undefined;
      }
    }
  }
  return undefined;
}

const VIEW_LABELS: Record<string, string> = {
  overview: 'Power Flow',
  energy: 'Energy',
  devices: 'Devices',
  controls: 'Controls',
  alerts: 'Alerts',
  settings: 'Settings'
};

/**
 * One-sentence answer for an intent from fetched tool data.
 * Port of `answer()` in edge/crates/opensolar-voice/src/answer.rs —
 * keep the two in step: same sentences, same units, same staleness gate.
 */
export function formatAnswer(
  intent: ChatIntent,
  data: ToolData,
  arg?: number | string
): string {
  if (intent === 'unknown') return REFUSAL;
  if (intent === 'show_view') {
    const label = typeof arg === 'string' ? (VIEW_LABELS[arg] ?? 'that view') : 'that view';
    return `Showing ${label}.`;
  }

  // Staleness gate (plan §2): never read a frozen number as live.
  const liveIntents: ChatIntent[] = [
    'solar_now',
    'charge_rate',
    'battery',
    'total_load',
    'generator',
    'string_power',
    'status_summary'
  ];
  if (liveIntents.includes(intent) && data.metricsText !== undefined && isStale(data.metricsText)) {
    const age = ageSeconds(data.metricsText);
    return age !== undefined
      ? `That reading is stale — the last successful poll was ${age} seconds ago.`
      : 'That reading is stale.';
  }

  const metrics = data.metricsText !== undefined ? jsonOf(data.metricsText) : undefined;
  const totals = data.totalsText !== undefined ? jsonOf(data.totalsText) : undefined;

  switch (intent) {
    case 'solar_now': {
      const w = findNumber(metrics, ['totals.pv_power_w', 'pv_power_w']);
      return w !== undefined ? `Solar is producing ${fmtKw(w)}.` : "I couldn't read the solar output.";
    }
    case 'charge_rate': {
      const w = findNumber(metrics, ['totals.battery_power_w', 'battery_power_w']);
      if (w === undefined) return "I couldn't read the charge rate.";
      if (w > 50) return `Solar array charging at ${fmtKw(w)}.`;
      if (w < -50) return `Battery is discharging at ${fmtKw(-w)}.`;
      return 'Battery is neither charging nor discharging.';
    }
    case 'battery': {
      const soc = findNumber(metrics, ['totals.battery_soc_pct', 'battery_bank.soc_pct', 'battery_soc_pct']);
      const remaining = findNumber(metrics, ['battery_bank.remaining_kwh', 'remaining_kwh']);
      if (soc === undefined) return "I couldn't read the battery level.";
      return remaining !== undefined
        ? `Battery is at ${fmtPct(soc)}, ${fmtKwh(remaining)} remaining.`
        : `Battery is at ${fmtPct(soc)}.`;
    }
    case 'total_load': {
      const w = findNumber(metrics, ['totals.load_power_w', 'load_power_w']);
      return w !== undefined ? `Total load is ${fmtKw(w)}.` : "I couldn't read the total load.";
    }
    case 'generator': {
      const w = findNumber(metrics, ['totals.generator_power_w', 'generator_power_w']);
      if (w === undefined) return "I couldn't read the generator status.";
      return w > 50 ? `Generator is running, producing ${fmtKw(w)}.` : 'Generator is on standby.';
    }
    case 'string_power': {
      const n = typeof arg === 'number' ? arg : 1;
      const w = stringPowerW(metrics, n);
      return w !== undefined ? `String ${n} is producing ${fmtKw(w)}.` : `I couldn't read string ${n}.`;
    }
    case 'solar_today': {
      const kwh = findNumber(totals, [
        'pv_kwh_today',
        'pv_energy_today_kwh',
        'today.pv_kwh',
        'today.solar_kwh',
        'totals.pv_energy_today_kwh'
      ]);
      return kwh !== undefined ? `Today's solar production is ${fmtKwh(kwh)}.` : "I couldn't read today's solar production.";
    }
    case 'load_today': {
      const kwh = findNumber(totals, [
        'load_kwh_today',
        'load_energy_today_kwh',
        'today.load_kwh',
        'today.consumption_kwh',
        'totals.load_energy_today_kwh'
      ]);
      return kwh !== undefined ? `Today's home use is ${fmtKwh(kwh)}.` : "I couldn't read today's home use.";
    }
    case 'alerts': {
      const events = (data.alertsText !== undefined ? jsonOf(data.alertsText) : undefined) as unknown[];
      const active = Array.isArray(events)
        ? events.filter((e) => !(e as Record<string, unknown>)?.resolved)
        : [];
      if (active.length === 0) return 'No active alerts.';
      const title = (active[0] as Record<string, unknown>)?.title;
      if (active.length === 1) return `One alert: ${typeof title === 'string' ? title : 'an alert'}.`;
      return `${active.length} active alerts, most recent: ${typeof title === 'string' ? title : 'an alert'}.`;
    }
    case 'status_summary': {
      const pv = findNumber(metrics, ['totals.pv_power_w', 'pv_power_w']);
      const soc = findNumber(metrics, ['totals.battery_soc_pct', 'battery_bank.soc_pct']);
      const load = findNumber(metrics, ['totals.load_power_w', 'load_power_w']);
      const gen = findNumber(metrics, ['totals.generator_power_w', 'generator_power_w']);
      if (pv === undefined || soc === undefined || load === undefined) {
        return "I couldn't read the system status.";
      }
      const genTxt = gen !== undefined && gen > 50 ? 'generator running' : 'generator standby';
      return `Solar ${fmtKw(pv)}, battery ${fmtPct(soc)}, load ${fmtKw(load)}, ${genTxt}.`;
    }
    default:
      return REFUSAL;
  }
}

const SYSTEM_PROMPT =
  'You are the OpenSolarPi assistant. Answer only by calling exactly one of the provided read-only tools — never answer from your own knowledge, and never invent a number. If the question is not about the solar system, call no tool. Reply with a single tool call and nothing else.';

export interface ChatToolDef {
  type: 'function';
  function: {
    name: string;
    description: string;
    parameters: Record<string, unknown>;
  };
}

// One tool per §10 intent. The model picks the tool; the panel fetches
// the daemon data and formats the answer locally (see formatAnswer).
export const CHAT_TOOLS: ChatToolDef[] = [
  { type: 'function', function: { name: 'solar_now', description: 'Current solar production in watts.', parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'charge_rate', description: 'Current battery charge/discharge rate in watts.', parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'battery', description: 'Battery state of charge and remaining energy.', parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'total_load', description: 'Current total home load in watts.', parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'generator', description: 'Generator running/standby state and output.', parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'string_power', description: 'Power of one MPPT solar string (1-based).', parameters: { type: 'object', properties: { string: { type: 'integer', description: 'String number, 1-based.' } }, required: ['string'] } } },
  { type: 'function', function: { name: 'solar_today', description: "Today's solar production in kWh.", parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'load_today', description: "Today's home energy use in kWh.", parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'alerts', description: 'Active alerts, if any.', parameters: { type: 'object', properties: {} } } },
  { type: 'function', function: { name: 'show_view', description: 'Switch the GUI to a named view.', parameters: { type: 'object', properties: { view: { type: 'string', enum: ['overview', 'energy', 'devices', 'controls', 'alerts', 'settings'] } }, required: ['view'] } } },
  { type: 'function', function: { name: 'status_summary', description: 'One-line status: solar, battery, load, generator.', parameters: { type: 'object', properties: {} } } }
];

// Daemon read-only endpoints behind each tool (same paths the Phase A
// MCP server wraps). Only GETs — the panel never writes anything.
const TOOL_ENDPOINTS: Record<string, string> = {
  solar_now: '/api/v1/metrics',
  charge_rate: '/api/v1/metrics',
  battery: '/api/v1/metrics',
  total_load: '/api/v1/metrics',
  generator: '/api/v1/metrics',
  string_power: '/api/v1/metrics',
  solar_today: '/api/v1/totals',
  load_today: '/api/v1/totals',
  alerts: '/api/v1/alerts/events',
  status_summary: '/api/v1/metrics'
};

export interface ChatTurnResult {
  reply: string;
  intent: ChatIntent;
  /** View the panel should switch to, for show_view turns. */
  view?: string;
  /** Always true for this panel: the brain is the cloud, never local. */
  cloud: true;
  error?: string;
}

export interface ChatDeps {
  /** fetch for the provider's chat-completions endpoint. Defaults to global fetch. */
  chatFetch?: typeof fetch;
  /**
   * fetch for daemon read-only GETs. The panel passes `apiFetch`
   * (LAN / tailnet aware). Takes a path, returns the response text.
   * Defaults to global fetch (tests inject a stub).
   */
  daemonFetch?: (path: string) => Promise<string>;
}

function parseToolCall(choice: unknown): { name: string; args: Record<string, unknown> } | undefined {
  const msg = (choice as Record<string, unknown>)?.message as Record<string, unknown> | undefined;
  const calls = msg?.tool_calls as Array<Record<string, unknown>> | undefined;
  const first = calls?.[0];
  const fn = first?.function as Record<string, unknown> | undefined;
  if (!fn || typeof fn.name !== 'string') return undefined;
  let args: Record<string, unknown> = {};
  if (typeof fn.arguments === 'string') {
    try {
      args = JSON.parse(fn.arguments) as Record<string, unknown>;
    } catch {
      args = {};
    }
  }
  return { name: fn.name, args };
}

/**
 * One chat turn: ask the cloud model to pick a read-only tool, run it
 * against the daemon, and format the answer locally. Free-text model
 * replies and unknown tools are refusals, never guesses.
 */
export async function runChatTurn(
  question: string,
  settings: ChatSettings,
  deps: ChatDeps = {}
): Promise<ChatTurnResult> {
  const provider = chatProvider(settings.provider);
  if (!provider) return { reply: REFUSAL, intent: 'unknown', cloud: true, error: `Unknown provider ${settings.provider}.` };
  if (!settings.apiKey) return { reply: REFUSAL, intent: 'unknown', cloud: true, error: 'No API key configured — add your own key in the chat setup.' };
  const baseUrl = (settings.baseUrl ?? provider.baseUrl).replace(/\/+$/, '');
  const model = settings.model ?? provider.defaultModel;
  const chatFetch = deps.chatFetch ?? fetch;
  const daemonFetch =
    deps.daemonFetch ??
    (async (path: string) => {
      const res = await fetch(path);
      if (!res.ok) throw new Error(`Daemon HTTP ${res.status}`);
      return res.text();
    });

  let completion: unknown;
  try {
    const res = await chatFetch(`${baseUrl}/chat/completions`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${settings.apiKey}`
      },
      body: JSON.stringify({
        model,
        messages: [
          { role: 'system', content: SYSTEM_PROMPT },
          { role: 'user', content: question }
        ],
        tools: CHAT_TOOLS,
        tool_choice: 'auto'
      })
    });
    if (!res.ok) {
      return { reply: "I couldn't reach the chat provider.", intent: 'unknown', cloud: true, error: `Provider HTTP ${res.status}.` };
    }
    completion = await res.json();
  } catch (e) {
    return { reply: "I couldn't reach the chat provider.", intent: 'unknown', cloud: true, error: e instanceof Error ? e.message : String(e) };
  }

  const choice = (completion as Record<string, unknown>)?.choices as unknown[] | undefined;
  const call = choice?.[0] !== undefined ? parseToolCall(choice[0]) : undefined;
  if (!call) return { reply: REFUSAL, intent: 'unknown', cloud: true };

  const intent = call.name as ChatIntent;
  if (!CHAT_TOOLS.some((t) => t.function.name === intent)) {
    return { reply: REFUSAL, intent: 'unknown', cloud: true };
  }

  if (intent === 'show_view') {
    const view = typeof call.args.view === 'string' ? call.args.view : 'overview';
    return { reply: formatAnswer('show_view', {}, view), intent, view, cloud: true };
  }

  const endpoint = TOOL_ENDPOINTS[intent];
  const data: ToolData = {};
  try {
    const text = await daemonFetch(endpoint);
    if (endpoint === '/api/v1/metrics') data.metricsText = text;
    else if (endpoint === '/api/v1/totals') data.totalsText = text;
    else if (endpoint === '/api/v1/alerts/events') data.alertsText = text;
  } catch (e) {
    return { reply: "I couldn't read that from the Pi.", intent, cloud: true, error: e instanceof Error ? e.message : String(e) };
  }

  // Solar/load today also want the totals payload; string power wants
  // metrics (already fetched above) — nothing else to fetch.
  const arg = intent === 'string_power' ? Number(call.args.string ?? 1) : undefined;
  return { reply: formatAnswer(intent, data, arg), intent, cloud: true };
}
