<script lang="ts">
  import { apiFetch } from '../connection';
  import {
    CHAT_PROVIDERS,
    chatProvider,
    runChatTurn,
    type ChatProviderName,
    type ChatSettings
  } from '../chat';

  /**
   * Chat panel (voice AI Phase C, plan §8).
   *
   * Typed twin of the voice pipeline: same read-only tools, same
   * one-sentence answers, same refusal outside the list. Cloud ONLY and
   * off by default — it needs a bring-your-own API key, stored in this
   * browser's localStorage and never sent anywhere except the provider
   * you pick. No key, no chat: the panel shows setup instead. There is
   * no local fallback in the browser (the local brain lives in the
   * `opensolarpi-voice` binary); if the cloud call fails, the turn
   * reports the failure instead of guessing.
   *
   * Only the typed question leaves the browser for the provider. The
   * provider only picks the tool — the answer is formatted locally from
   * the daemon's read-only data.
   */
  interface Props {
    /** Called when the assistant asks to show a view (show_view tool). */
    onShowView?: (view: string) => void;
  }
  let { onShowView }: Props = $props();

  const STORAGE_KEY = 'opensolarpi.chat';

  interface StoredSettings {
    provider: ChatProviderName;
    model: string;
    apiKey: string;
  }

  interface Message {
    from: 'you' | 'assistant';
    text: string;
    /** Always CLOUD for this panel — the brain is never local here. */
    cloud?: boolean;
    error?: string;
  }

  function loadStored(): StoredSettings {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (raw) {
        const parsed = JSON.parse(raw) as Partial<StoredSettings>;
        return {
          provider: chatProvider(String(parsed.provider ?? 'openai')) ? (parsed.provider as ChatProviderName) : 'openai',
          model: typeof parsed.model === 'string' ? parsed.model : '',
          apiKey: typeof parsed.apiKey === 'string' ? parsed.apiKey : ''
        };
      }
    } catch {
      // Corrupt storage: start clean, never crash the panel.
    }
    return { provider: 'openai', model: '', apiKey: '' };
  }

  let stored = $state<StoredSettings>(loadStored());
  let messages = $state<Message[]>([]);
  let input = $state('');
  let busy = $state(false);
  let notice = $state('');

  let configured = $derived(stored.apiKey.trim().length > 0);
  let provider = $derived(chatProvider(stored.provider) ?? CHAT_PROVIDERS[0]);

  function saveStored() {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(stored));
    } catch {
      notice = 'Could not save the chat key in this browser.';
    }
  }

  async function daemonFetch(path: string): Promise<string> {
    const res = await apiFetch(path);
    if (!res.ok) throw new Error(`Daemon HTTP ${res.status}`);
    return res.text();
  }

  async function send() {
    const question = input.trim();
    if (!question || busy || !configured) return;
    input = '';
    busy = true;
    notice = '';
    messages = [...messages, { from: 'you', text: question }];
    const settings: ChatSettings = {
      provider: stored.provider,
      model: stored.model.trim() || undefined,
      apiKey: stored.apiKey.trim()
    };
    try {
      const result = await runChatTurn(question, settings, { daemonFetch });
      messages = [...messages, { from: 'assistant', text: result.reply, cloud: true, error: result.error }];
      if (result.view && onShowView) onShowView(result.view);
    } catch (e) {
      messages = [
        ...messages,
        { from: 'assistant', text: "I couldn't answer that.", error: e instanceof Error ? e.message : String(e) }
      ];
    } finally {
      busy = false;
    }
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void send();
    }
  }
</script>

<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Chat</h2>
      <div class="panel-sub">Type a question — same read-only answers as voice, cloud brain only</div>
    </div>
    <span class="status-chip mono" title="This panel always uses the cloud brain; there is no local fallback in the browser.">CLOUD</span>
  </div>

  {#if !configured}
    <p>
      Chat is off until you add your own API key. Nothing is sent to any
      provider until you do. The key stays in this browser's local storage
      and is never sent to the Pi or stored anywhere else.
    </p>
    <div class="chat-setup">
      <label>
        Provider
        <select
          value={stored.provider}
          onchange={(e) => {
            stored = { ...stored, provider: e.currentTarget.value as ChatProviderName, model: '' };
            saveStored();
          }}
        >
          {#each CHAT_PROVIDERS as p (p.name)}
            <option value={p.name}>{p.label}</option>
          {/each}
        </select>
      </label>
      <label>
        Model (blank = {provider.defaultModel})
        <input
          type="text"
          value={stored.model}
          placeholder={provider.defaultModel}
          oninput={(e) => {
            stored = { ...stored, model: e.currentTarget.value };
            saveStored();
          }}
        />
      </label>
      <label>
        API key
        <input
          type="password"
          value={stored.apiKey}
          placeholder="Paste your key — stored only in this browser"
          autocomplete="off"
          oninput={(e) => {
            stored = { ...stored, apiKey: e.currentTarget.value };
            saveStored();
          }}
        />
      </label>
    </div>
    <p class="panel-sub">
      The provider only picks which read-only tool answers — the answer
      itself is formatted on this device from your Pi's data. Claude runs
      through OpenRouter (its native API is not OpenAI-compatible).
    </p>
  {:else}
    <div class="chat-log" aria-live="polite">
      {#if messages.length === 0}
        <p class="panel-sub">
          Ask about the system — solar, battery, load, generator, strings,
          today's totals, alerts, or "show energy" to switch views. Anything
          else gets "I can't do that."
        </p>
      {/if}
      {#each messages as m (m.text + m.from)}
        <div class="chat-msg {m.from}">
          <span class="chat-who mono">{m.from === 'you' ? 'YOU' : 'SOLARPI'}</span>
          <span>{m.text}</span>
          {#if m.from === 'assistant' && m.cloud}
            <span class="status-chip mono chat-chip">CLOUD</span>
          {/if}
          {#if m.error}
            <span class="chat-error mono">{m.error}</span>
          {/if}
        </div>
      {/each}
      {#if busy}
        <p class="panel-sub">Thinking…</p>
      {/if}
    </div>
    <div class="chat-input-row">
      <input
        type="text"
        placeholder="Ask about the solar system…"
        bind:value={input}
        onkeydown={onKeyDown}
        disabled={busy}
        aria-label="Chat question"
      />
      <button class="btn" onclick={() => void send()} disabled={busy || input.trim().length === 0}>
        Send
      </button>
      <button
        class="btn"
        title="Remove the stored API key and turn chat off"
        onclick={() => {
          stored = { ...stored, apiKey: '' };
          saveStored();
          messages = [];
          notice = 'Chat is off — key removed.';
        }}
      >
        Turn off
      </button>
    </div>
    <p class="panel-sub">
      Provider: {provider.label} · model: {stored.model.trim() || provider.defaultModel} ·
      <button
        class="link-btn"
        onclick={() => {
          stored = { ...stored, apiKey: '' };
          saveStored();
        }}
      >
        change key
      </button>
    </p>
  {/if}
  {#if notice}
    <p class="chat-error">{notice}</p>
  {/if}
</section>

<style>
  .chat-setup {
    display: grid;
    gap: 0.6rem;
    max-width: 28rem;
    margin: 0.75rem 0;
  }
  .chat-setup label {
    display: grid;
    gap: 0.25rem;
  }
  .chat-log {
    display: grid;
    gap: 0.6rem;
    margin: 0.75rem 0;
  }
  .chat-msg {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    align-items: baseline;
  }
  .chat-msg.you .chat-who {
    color: var(--solar, #ffb000);
  }
  .chat-who {
    font-weight: 700;
  }
  .chat-chip {
    font-size: 0.7rem;
  }
  .chat-error {
    color: var(--alert, #ff5a5a);
    font-size: 0.85rem;
  }
  .chat-input-row {
    display: flex;
    gap: 0.5rem;
  }
  .chat-input-row input {
    flex: 1;
  }
  .link-btn {
    background: none;
    border: none;
    padding: 0;
    color: inherit;
    text-decoration: underline;
    cursor: pointer;
    font: inherit;
  }
</style>
