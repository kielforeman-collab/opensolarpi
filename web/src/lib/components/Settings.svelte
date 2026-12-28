<script lang="ts">
  import {
    SETTINGS_GROUPS,
    createFirstOpenTracker,
    filterSettingsFields,
    resolveSettingsGroup,
    type SettingsFieldRef,
    type SettingsGroupId
  } from '../settingsGroups';
  import type { ThemePlugin } from '../themes';
  import {
    fetchConfigDefaults,
    saveConfig,
    saveOffGridConfig
  } from '../api';
  import type {
    AlertChannelConfig,
    ApplianceSystemStatus,
    AppConfig,
    CustomProfileEntry,
    DeviceConfig,
    DeviceProfileSummary,
    EdgeAuthStatus,
    GoogleConfigInfo,
    PairedDeviceInfo,
    SiteSnapshot,
    TotpRecoveryCodeInfo
  } from '../types';

  let {
    config,
    profiles,
    snap,
    theme,
    edgeAuth = null,
    appSysStatus = null,
    onThemeSelect,
    onConfigUpdated,
    onShowView
  }: {
    config: AppConfig | null;
    profiles: DeviceProfileSummary[];
    snap: SiteSnapshot | null;
    theme: ThemePlugin;
    /** Already fetched by App — Settings must not re-request it. */
    edgeAuth?: EdgeAuthStatus | null;
    /** Latest sys status fetched by App; synced in when it arrives. */
    appSysStatus?: ApplianceSystemStatus | null;
    onThemeSelect: (id: string) => void;
    onConfigUpdated: () => void;
    /** Navigate to another app view/section (config-leak link rows). */
    onShowView?: (view: string, section?: string) => void;
  } = $props();

  // 8 groups in setup order, off-grid first (see settingsGroups.ts).
  // Legacy section deep links (#settings/battery) resolve to their group.
  let group = $state<SettingsGroupId>(
    resolveSettingsGroup(typeof location !== 'undefined' ? location.hash : null)
  );
  let showGridTied = $state(false);
  // Phone pattern (Venus-style): full-width group rows first, tap opens
  // the group's panels with a back row. A deep link opens in detail.
  let mobileDetail = $state(
    typeof location !== 'undefined' && /settings\//.test(location.hash)
  );
  let filterQuery = $state('');
  const filterResults = $derived(filterSettingsFields(filterQuery));

  function selectGroup(id: SettingsGroupId) {
    group = id;
    mobileDetail = true;
    try {
      history.replaceState(null, '', `#settings/${id}`);
    } catch {
      // Hash is a nicety, never a blocker.
    }
  }

  /** Current-value summary shown on each nav row, so state is visible
   *  without opening the group (Venus OS pattern). Honest dashes when
   *  a value is not loaded yet. */
  function groupSummary(id: SettingsGroupId): string {
    if (!draft) return '—';
    switch (id) {
      case 'system':
        return `${draft.site_name || '—'} · poll ${draft.poll_interval_ms} ms${sysStatus ? ` · v${sysStatus.ota.active_version}` : ''}`;
      case 'devices':
        return `${draft.devices.length} device${draft.devices.length === 1 ? '' : 's'} · ${draft.devices.filter((d) => d.enabled).length} enabled`;
      case 'power':
        return `Battery ${draft.offgrid.battery_bank_capacity_kwh} kWh · Generator ${draft.offgrid.ags.enabled ? 'auto-start on' : 'locked (dry-contact)'}`;
      case 'safety':
        return draft.read_only_mode ? 'Read-only ON — no hardware writes' : 'Writes enabled';
      case 'alerts':
        return `${draft.alert_channels.length} channel${draft.alert_channels.length === 1 ? '' : 's'}`;
      case 'connections':
        return `MQTT ${draft.mqtt.enabled ? 'on' : 'off'} · Remote ${draft.remote.mode === 'tailscale' ? 'Tailscale' : 'local only'}`;
      case 'display':
        return `${theme.name} theme · Voice configured on the Pi`;
      case 'security':
        return `${pairedDevices ? `${pairedDevices.length} paired` : '—'} · 2FA ${totpEnabled === null ? '—' : totpEnabled ? 'on' : 'off'}`;
    }
  }

  async function jumpToField(ref: SettingsFieldRef) {
    // Load the (lazy) group chunk first so the field exists to scroll to.
    await groupPromise(ref.group);
    selectGroup(ref.group);
    filterQuery = '';
    setTimeout(() => {
      const el = ref.fieldId ? document.getElementById(ref.fieldId) : null;
      el?.scrollIntoView({ behavior: 'smooth', block: 'center' });
      el?.focus({ preventScroll: true });
    }, 60);
  }

  // Phase 2.2: the 8 groups are lazy chunks, loaded on first entry
  // and cached (same promise object, so {#await} never re-flashes).
  // State stays in this shell and flows in as bindable props, so
  // switching groups preserves edits exactly as before the split.
  // Loaders are typed per group (no `any`), so svelte-check validates
  // every prop passed to each lazy group component below.
  const groupLoaders = {
    system: () => import('./settings/SystemGroup.svelte'),
    devices: () => import('./settings/DevicesGroup.svelte'),
    power: () => import('./settings/PowerGroup.svelte'),
    safety: () => import('./settings/SafetyGroup.svelte'),
    alerts: () => import('./settings/AlertsGroup.svelte'),
    connections: () => import('./settings/ConnectionsGroup.svelte'),
    display: () => import('./settings/DisplayGroup.svelte'),
    security: () => import('./settings/SecurityGroup.svelte')
  };
  const groupPromises = new Map<SettingsGroupId, Promise<unknown>>();
  function groupPromise<K extends SettingsGroupId>(id: K): ReturnType<(typeof groupLoaders)[K]> {
    let promise = groupPromises.get(id);
    if (!promise) {
      promise = groupLoaders[id]();
      groupPromises.set(id, promise);
    }
    // The cache Map erases the per-key type; the loader table above
    // is what guarantees this cast, and callers stay fully typed.
    return promise as ReturnType<(typeof groupLoaders)[K]>;
  }
  // First-open claims happen in the mounted group component, never
  // on selection: selection precedes the {#await} chunk resolving,
  // so marking a group loaded there suppressed its initial fetch.
  const firstOpenTracker = createFirstOpenTracker();

  // --- Reset to defaults (daemon schema) + danger acknowledgement ---
  // One uniform two-step confirm for reset/danger actions: first tap
  // arms, second tap applies. Reset copies the daemon-default slice
  // into the draft only — the panel Save still decides.
  let dangerArmed = $state<string | null>(null);
  let defaultsCache: AppConfig | null = null;

  async function resetPanel(label: string, apply: (defaults: AppConfig) => void) {
    if (dangerArmed !== label) {
      dangerArmed = label;
      return;
    }
    dangerArmed = null;
    try {
      defaultsCache ??= await fetchConfigDefaults();
      apply(JSON.parse(JSON.stringify(defaultsCache)));
      markDirty();
      flash(`${label} reset to daemon defaults in the draft — press Save to apply, or Discard to undo.`);
    } catch (e: any) {
      flash(`Reset failed: ${e?.message ?? String(e)}`, true);
    }
  }

  let banner = $state<string | null>(null);
  let bannerError = $state(false);
  let busy = $state(false);

  // Paired devices (passwordless owner credentials) + optional password.
  let pairedDevices = $state<PairedDeviceInfo[] | null>(null);
  // svelte-ignore state_referenced_locally
  let passwordConfigured = $state<boolean | null>(edgeAuth?.password_configured ?? null);
  // App may populate edgeAuth after Settings mounts (per-resource aux
  // fetch); adopt each fresh auth object so these never stay stuck at
  // their mount-time null. Local edits between App fetches stand.
  // svelte-ignore state_referenced_locally
  let syncedEdgeAuth: EdgeAuthStatus | null = edgeAuth;
  $effect(() => {
    if (edgeAuth === syncedEdgeAuth) return;
    syncedEdgeAuth = edgeAuth;
    passwordConfigured = edgeAuth?.password_configured ?? null;
    totpEnabled = edgeAuth ? (edgeAuth.totp_enabled ?? false) : null;
  });
  let fallbackPassword = $state('');
  let fallbackPasswordConfirm = $state('');
  let securityMsg = $state<string | null>(null);

  // Security & 2FA (Edge admin): loaded from the auth status endpoint,
  // synced from the edgeAuth prop by the effect above.
  // svelte-ignore state_referenced_locally
  let totpEnabled = $state<boolean | null>(edgeAuth ? (edgeAuth.totp_enabled ?? false) : null);
  let totpDisablePassword = $state('');
  let totpKey = $state(0); // bump to restart enrolment after a cancel

  // Recovery codes (Phase 4 #22): single-use fallbacks for a lost
  // authenticator app. The list shows suffixes + used state only; fresh
  // raw codes are shown exactly once after a regenerate.
  let recoveryCodes = $state<TotpRecoveryCodeInfo[] | null>(null);
  let recoveryRemaining = $state(0);
  let recoveryPassword = $state('');
  let recoveryNewCodes = $state<string[] | null>(null);
  let recoveryCopied = $state(false);
  let recoveryMsg = $state<string | null>(null);

  // Google sign-in client config (Settings-saved; secret never returned).
  let googleConfig = $state<GoogleConfigInfo | null>(null);
  let googleClientId = $state('');
  let googleClientSecret = $state('');
  let googleRedirectUris = $state('');
  let googleAllowedEmail = $state('');
  let googleMsg = $state<string | null>(null);


  // Device passwords (Phase 2 #15): OS user + setup hotspot, changed
  // from the UI instead of a terminal. Both re-authenticate with the
  // current admin password, like OTA key rotation.
  let osCurrentPw = $state('');
  let osNewPw = $state('');
  let osNewPw2 = $state('');
  let osPwMsg = $state<string | null>(null);
  let hotspotCurrentPw = $state('');
  let hotspotNewPw = $state('');
  let hotspotNewPw2 = $state('');
  let hotspotPwMsg = $state<string | null>(null);



  // Editable draft of the whole AppConfig. Synced from the server copy
  // whenever it changes and the user has no unsaved edits (dirty === false).
  let draft = $state<AppConfig | null>(null);
  let dirty = $state(false);
  let syncedFor: AppConfig | null = null;

  $effect(() => {
    if (config && config !== syncedFor && !dirty) {
      draft = JSON.parse(JSON.stringify(config));
      syncedFor = config;
      // Token inputs reset to "keep stored" on every fresh sync.
      mqttPasswordInput = '';
      mqttPasswordCleared = false;
    }
  });

  function markDirty() {
    dirty = true;
  }

  function flash(msg: string, isError = false) {
    banner = msg;
    bannerError = isError;
    setTimeout(() => {
      if (banner === msg) banner = null;
    }, 6000);
  }

  function discardChanges() {
    if (!config) return;
    draft = JSON.parse(JSON.stringify(config));
    syncedFor = config;
    dirty = false;
    mqttPasswordInput = '';
    mqttPasswordCleared = false;
    flash('Unsaved changes discarded.');
  }

  async function saveAppSection(label: string) {
    if (!draft) return;
    busy = true;
    try {
      const payload: AppConfig = JSON.parse(JSON.stringify(draft));
      // MQTT password: blank input keeps the stored password via the "***"
      // sentinel the server preserves; null only when explicitly cleared.
      payload.mqtt.password = mqttPasswordCleared
        ? null
        : mqttPasswordInput.trim()
          ? mqttPasswordInput.trim()
          : '***';
      const saved = await saveConfig(payload);
      draft = JSON.parse(JSON.stringify(saved));
      syncedFor = saved;
      dirty = false;
      mqttPasswordInput = '';
      mqttPasswordCleared = false;
      flash(`${label} saved.`);
      onConfigUpdated();
    } catch (e: any) {
      flash(`Save failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  async function saveOffGridSection(label: string) {
    if (!draft) return;
    busy = true;
    try {
      const saved = await saveOffGridConfig(draft.offgrid);
      draft.offgrid = JSON.parse(JSON.stringify(saved));
      dirty = false;
      flash(`${label} saved.`);
      onConfigUpdated();
    } catch (e: any) {
      flash(`Save failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  // --- MQTT password input ("": keep stored, typed: replace, cleared: null)
  let mqttPasswordInput = $state('');
  let mqttPasswordCleared = $state(false);
  let mqttBridgeConf = $state('');

  // --- Write-safety two-step friction ------------------------------------
  // Turning read-only mode OFF or enabling unverified-register writes is a
  // physical actuation decision, not a preference toggle: the Save button
  // stays disabled until the operator ticks the acknowledgement.
  let safetyAck = $state(false);
  const safetyUnsafe = $derived(
    !!draft && (!draft.read_only_mode || draft.control.allow_unverified_register_writes === true)
  );

  // --- Devices editor ------------------------------------------------------
  let editingDevice = $state<DeviceConfig | null>(null);
  let deviceIsNew = $state(false);
  let confirmDeleteId = $state<string | null>(null);


  // --- Alert channels ------------------------------------------------------
  let editingChannel = $state<AlertChannelConfig | null>(null);
  let channelIsNew = $state(false);
  let channelTokenInput = $state('');
  let channelTokenCleared = $state(false);
  let channelTestStatus = $state<string | null>(null);


  // --- Load shedding tiers / dump loads ------------------------------------
  let editingTier = $state<{ kind: 'tier' | 'dump'; index: number; value: any } | null>(null);


  // --- OTA key rotation (two-step + password/2FA re-auth) -----------------
  // svelte-ignore state_referenced_locally
  let sysStatus = $state.raw<ApplianceSystemStatus | null>(appSysStatus);
  // Same late-population sync as edgeAuth: if App's sys fetch lands
  // after Settings mounts, adopt it instead of staying null (the
  // System group's own refresh still updates this locally).
  // svelte-ignore state_referenced_locally
  let syncedAppSysStatus: ApplianceSystemStatus | null = appSysStatus;
  $effect(() => {
    if (appSysStatus === syncedAppSysStatus) return;
    syncedAppSysStatus = appSysStatus;
    if (appSysStatus) sysStatus = appSysStatus;
  });
  let otaKeyInput = $state('');
  let otaKeyPassword = $state('');
  let otaKeyTotp = $state('');
  let otaKeyArmed = $state(false);


  // --- Custom profiles ------------------------------------------------------
  let customProfiles = $state<CustomProfileEntry[]>([]);
  let customProfilesLoaded = $state(false);
  let confirmCustomDelete = $state<string | null>(null);


</script>

{#if banner}
  <div
    class="panel"
    style="margin-bottom:14px; border-color:{bannerError ? 'var(--danger)' : 'var(--battery)'}; padding:10px 14px;"
  >
    <span class="mono" style="font-size:12.5px;">{banner}</span>
  </div>
{/if}

{#if !draft}
  <section class="panel"><p class="kpi-meta">Loading settings… sign in as Edge Admin to unlock configuration.</p></section>
{:else}
  <div class="settings-filter">
    <label class="sr-only" for="settings-filter">Filter settings</label>
    <input
      id="settings-filter"
      class="input"
      type="search"
      placeholder="Filter settings… (e.g. MQTT, SOC, backup)"
      bind:value={filterQuery}
    />
    {#if filterQuery.trim()}
      <div class="settings-filter-results" role="listbox" aria-label="Matching settings">
        {#each filterResults as ref}
          <button class="settings-filter-row" onclick={() => jumpToField(ref)}>
            <span>{ref.label}</span>
            <span class="kpi-meta">{SETTINGS_GROUPS.find((g) => g.id === ref.group)?.label}</span>
          </button>
        {:else}
          <p class="kpi-meta" style="margin:8px 10px;">No setting matches “{filterQuery}”.</p>
        {/each}
      </div>
    {/if}
  </div>

  <div class="settings-layout" class:detail-open={mobileDetail}>
    <nav class="settings-nav" aria-label="Settings groups">
      {#each SETTINGS_GROUPS as g}
        <button
          class="settings-nav-row"
          class:active={group === g.id}
          onclick={() => selectGroup(g.id)}
          aria-current={group === g.id ? 'page' : undefined}
        >
          <span class="settings-nav-label">{g.label}</span>
          <span class="settings-nav-contents">{g.contents}</span>
          <span class="settings-nav-summary">{groupSummary(g.id)}</span>
        </button>
      {/each}
      {#if dirty}
        <button class="btn sm" style="color:var(--danger); margin-top:8px;" onclick={discardChanges} disabled={busy}>
          Discard Unsaved Changes
        </button>
      {/if}
    </nav>
    <div class="settings-pane">
      <button class="btn sm settings-back" onclick={() => (mobileDetail = false)}>
        ← All settings
      </button>
      {#if group === 'power'}
        <div class="settings-subnav" aria-label="Power sections">
          {#each [['panel-battery', 'Battery'], ['panel-generator', 'Generator'], ['panel-loads', 'Load Shedding & Dump Loads'], ['panel-gridtied', 'Grid-Tied']] as [anchor, label]}
            <button
              class="btn sm"
              onclick={() => document.getElementById(anchor)?.scrollIntoView({ behavior: 'smooth', block: 'start' })}
            >
              {label}
            </button>
          {/each}
        </div>
      {/if}

  {#if group === 'system'}
    {#await groupPromise('system') then { default: SystemGroup }}
      <SystemGroup
        bind:busy bind:dangerArmed bind:draft claimFirstOpen={() => firstOpenTracker.claim('system')} {flash} {markDirty} {onConfigUpdated}
        {onShowView} bind:otaKeyArmed bind:otaKeyInput bind:otaKeyPassword bind:otaKeyTotp
        {resetPanel} {saveAppSection} {saveOffGridSection} {selectGroup} {snap} bind:sysStatus
        bind:totpEnabled
      />
    {/await}
  {/if}
  {#if group === 'devices'}
    {#await groupPromise('devices') then { default: DevicesGroup }}
      <DevicesGroup
        bind:busy bind:confirmCustomDelete bind:confirmDeleteId bind:customProfiles
        bind:customProfilesLoaded bind:dangerArmed bind:deviceIsNew bind:draft bind:editingDevice
        claimFirstOpen={() => firstOpenTracker.claim('devices')} {flash} {markDirty} {profiles} {resetPanel} {saveAppSection}
        {saveOffGridSection}
      />
    {/await}
  {/if}
  {#if group === 'power'}
    {#await groupPromise('power') then { default: PowerGroup }}
      <PowerGroup
        bind:busy {config} bind:dangerArmed bind:draft bind:editingTier {flash} {markDirty}
        {onConfigUpdated} {resetPanel} {saveOffGridSection} bind:showGridTied
      />
    {/await}
  {/if}
  {#if group === 'safety'}
    {#await groupPromise('safety') then { default: SafetyGroup }}
      <SafetyGroup
        bind:busy bind:dangerArmed bind:draft {markDirty} {resetPanel} bind:safetyAck
        {safetyUnsafe} {saveAppSection} {saveOffGridSection}
      />
    {/await}
  {/if}
  {#if group === 'alerts'}
    {#await groupPromise('alerts') then { default: AlertsGroup }}
      <AlertsGroup
        bind:busy bind:channelIsNew bind:channelTestStatus bind:channelTokenCleared
        bind:channelTokenInput bind:confirmDeleteId bind:draft bind:editingChannel {flash}
        {markDirty} {saveAppSection} {saveOffGridSection}
      />
    {/await}
  {/if}
  {#if group === 'connections'}
    {#await groupPromise('connections') then { default: ConnectionsGroup }}
      <ConnectionsGroup
        bind:busy bind:dangerArmed bind:draft claimFirstOpen={() => firstOpenTracker.claim('connections')} {markDirty} bind:mqttBridgeConf
        bind:mqttPasswordCleared bind:mqttPasswordInput {onShowView} {resetPanel} {saveAppSection}
        {selectGroup}
      />
    {/await}
  {/if}
  {#if group === 'display'}
    {#await groupPromise('display') then { default: DisplayGroup }}
      <DisplayGroup
        {onThemeSelect} {theme}
      />
    {/await}
  {/if}
  {#if group === 'security'}
    {#await groupPromise('security') then { default: SecurityGroup }}
      <SecurityGroup
        bind:busy bind:fallbackPassword bind:fallbackPasswordConfirm claimFirstOpen={() => firstOpenTracker.claim('security')} {flash}
        bind:googleAllowedEmail bind:googleClientId bind:googleClientSecret bind:googleConfig
        bind:googleMsg bind:googleRedirectUris bind:hotspotCurrentPw bind:hotspotNewPw
        bind:hotspotNewPw2 bind:hotspotPwMsg bind:osCurrentPw bind:osNewPw bind:osNewPw2
        bind:osPwMsg bind:pairedDevices bind:passwordConfigured bind:recoveryCodes
        bind:recoveryCopied bind:recoveryMsg bind:recoveryNewCodes bind:recoveryPassword
        bind:recoveryRemaining bind:securityMsg bind:totpDisablePassword bind:totpEnabled
        bind:totpKey
      />
    {/await}
  {/if}
    </div>
  </div>
{/if}
