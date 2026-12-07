// Voice AI Phase C: the chat panel formats answers locally from the
// daemon's read-only data, with the same one-sentence rules as the Rust
// voice pipeline (answer.rs). The cloud model only picks the tool.
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  CHAT_PROVIDERS,
  CHAT_TOOLS,
  chatProvider,
  formatAnswer,
  isStale,
  runChatTurn,
  REFUSAL
} from './.compiled/chat.js';

const LIVE_METRICS = `Live data (age 1 s).
{"stale":false,"age_seconds":1,"totals":{"pv_power_w":10400.0,"load_power_w":3200.0,"battery_power_w":8200.0,"battery_soc_pct":75.0,"generator_power_w":0.0},"battery_bank":{"soc_pct":75.0,"remaining_kwh":38.4},"inverters":[{"mppts":[{"index":0,"power_w":2600.0},{"index":1,"power_w":2700.0}]}]}`;

const STALE_METRICS = `STALE DATA — last poll 90 s ago.
{"stale":true,"age_seconds":90,"totals":{"pv_power_w":10400.0,"load_power_w":3200.0,"battery_soc_pct":75.0,"generator_power_w":0.0}}`;

const TOTALS = '{"pv_kwh_today":42.0,"load_kwh_today":28.0}';

test('answer formatting matches the Rust voice pipeline', () => {
  const data = { metricsText: LIVE_METRICS, totalsText: TOTALS, alertsText: '[]' };
  assert.equal(formatAnswer('solar_now', data), 'Solar is producing 10.4 kilowatts.');
  assert.equal(formatAnswer('charge_rate', data), 'Solar array charging at 8.2 kilowatts.');
  assert.equal(formatAnswer('battery', data), 'Battery is at 75 percent, 38.4 kilowatt-hours remaining.');
  assert.equal(formatAnswer('total_load', data), 'Total load is 3.2 kilowatts.');
  assert.equal(formatAnswer('generator', data), 'Generator is on standby.');
  assert.equal(formatAnswer('string_power', data, 1), 'String 1 is producing 2.6 kilowatts.');
  assert.equal(formatAnswer('solar_today', data), "Today's solar production is 42.0 kilowatt-hours.");
  assert.equal(formatAnswer('load_today', data), "Today's home use is 28.0 kilowatt-hours.");
  assert.equal(formatAnswer('alerts', data), 'No active alerts.');
  assert.equal(
    formatAnswer('status_summary', data),
    'Solar 10.4 kilowatts, battery 75 percent, load 3.2 kilowatts, generator standby.'
  );
  assert.equal(formatAnswer('show_view', data, 'energy'), 'Showing Energy.');
  assert.equal(formatAnswer('unknown', data), REFUSAL);
});

test('stale data is announced as stale, never read as live', () => {
  assert.equal(isStale(STALE_METRICS), true);
  assert.equal(isStale(LIVE_METRICS), false);
  const data = { metricsText: STALE_METRICS, totalsText: TOTALS, alertsText: '[]' };
  assert.equal(
    formatAnswer('solar_now', data),
    'That reading is stale — the last successful poll was 90 seconds ago.'
  );
  assert.equal(formatAnswer('battery', data), 'That reading is stale — the last successful poll was 90 seconds ago.');
});

test('provider presets mirror the Rust cloud brain (minus ollama)', () => {
  assert.equal(CHAT_PROVIDERS.length, 6);
  assert.equal(chatProvider('openai')?.defaultModel, 'gpt-4o-mini');
  assert.equal(chatProvider('grok')?.defaultModel, 'grok-4');
  assert.equal(chatProvider('openrouter')?.baseUrl, 'https://openrouter.ai/api/v1');
  assert.equal(chatProvider('ollama'), undefined);
  assert.equal(chatProvider('nope'), undefined);
  assert.equal(CHAT_TOOLS.length, 11);
});

function mockChatFetch(toolName, args = {}, expectedQuestion = "what's the battery at") {
  return async (url, init) => {
    const body = JSON.parse(init.body);
    assert.equal(body.messages[0].role, 'system');
    assert.equal(body.messages[1].content, expectedQuestion);
    assert.ok(Array.isArray(body.tools) && body.tools.length === 11);
    return {
      ok: true,
      json: async () => ({
        choices: [
          {
            message: {
              tool_calls: [
                { function: { name: toolName, arguments: JSON.stringify(args) } }
              ]
            }
          }
        ]
      })
    };
  };
}

const SETTINGS = { provider: 'openai', apiKey: 'sk-test-key' };

test('a chat turn runs the tool against the daemon and formats locally', async () => {
  const daemonCalls = [];
  const daemonFetch = async (path) => {
    daemonCalls.push(path);
    return path === '/api/v1/metrics' ? LIVE_METRICS : TOTALS;
  };
  const result = await runChatTurn("what's the battery at", SETTINGS, {
    chatFetch: mockChatFetch('battery'),
    daemonFetch
  });
  assert.equal(result.reply, 'Battery is at 75 percent, 38.4 kilowatt-hours remaining.');
  assert.equal(result.intent, 'battery');
  assert.equal(result.cloud, true);
  assert.deepEqual(daemonCalls, ['/api/v1/metrics']);
});

test('free-text model replies and unknown tools are refusals', async () => {
  const freeText = async () => ({
    ok: true,
    json: async () => ({ choices: [{ message: { content: 'The battery is fine.' } }] })
  });
  const daemonFetch = async () => {
    throw new Error('daemon must not be called for a refusal');
  };
  const refused = await runChatTurn("what's the battery at", SETTINGS, {
    chatFetch: freeText,
    daemonFetch
  });
  assert.equal(refused.reply, REFUSAL);
  assert.equal(refused.intent, 'unknown');

  const unknownTool = async () => ({
    ok: true,
    json: async () => ({
      choices: [{ message: { tool_calls: [{ function: { name: 'set_charge_limit', arguments: '{}' } }] } }]
    })
  });
  const refused2 = await runChatTurn('set the charge limit', SETTINGS, {
    chatFetch: unknownTool,
    daemonFetch
  });
  assert.equal(refused2.reply, REFUSAL);
});

test('show_view turns switch the GUI instead of fetching', async () => {
  const daemonFetch = async () => {
    throw new Error('daemon must not be called for show_view');
  };
  const result = await runChatTurn('show energy', SETTINGS, {
    chatFetch: mockChatFetch('show_view', { view: 'energy' }, 'show energy'),
    daemonFetch
  });
  assert.equal(result.reply, 'Showing Energy.');
  assert.equal(result.view, 'energy');
});

test('no API key means no chat — off by default', async () => {
  let called = false;
  const chatFetch = async () => {
    called = true;
    return { ok: true, json: async () => ({}) };
  };
  const result = await runChatTurn("what's the battery at", { provider: 'openai', apiKey: '' }, { chatFetch });
  assert.equal(result.reply, REFUSAL);
  assert.equal(called, false);
  assert.match(result.error ?? '', /No API key/);
});

test('provider failures are reported, not guessed', async () => {
  const failing = async () => ({ ok: false, status: 401 });
  const result = await runChatTurn("what's the battery at", SETTINGS, {
    chatFetch: failing,
    daemonFetch: async () => LIVE_METRICS
  });
  assert.equal(result.reply, "I couldn't reach the chat provider.");
  assert.match(result.error ?? '', /401/);
});
