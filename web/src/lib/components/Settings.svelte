<script lang="ts">
  import ThemePicker from './ThemePicker.svelte';
  import TariffEditor from './TariffEditor.svelte';
  import {
    SETTINGS_GROUPS,
    filterSettingsFields,
    resolveSettingsGroup,
    type SettingsFieldRef,
    type SettingsGroupId
  } from '../settingsGroups';
  import TotpSetup from './TotpSetup.svelte';
  import { saveEdgeToken } from '../connection';
  import type { ThemePlugin } from '../themes';
  import {
    applyOtaUpdate,
    changeHotspotPassword,
    changeOsPassword,
    checkOtaUpdates,
    deleteCustomProfile,
    deleteGoogleConfig,
    disableEdgeTotp,
    enableEdgeTotp,
    fetchConfigDefaults,
    fetchCustomProfiles,
    fetchGoogleConfig,
    fetchMqttBridge,
    fetchPairedDevices,
    fetchSysStatus,
    fetchTotpRecoveryCodes,
    regenerateTotpRecoveryCodes,
    revokePairedDevice,
    revokeTotpRecoveryCodes,
    rollbackOtaVersion,
    rotateOtaKey,
    saveGoogleConfig,
    saveConfig,
    saveOffGridConfig,
    setupEdgeAdmin,
    setupEdgeTotp,
    testAlertChannel,
    type OtaCheckResult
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
    initialSysStatus = null,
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
    initialSysStatus?: ApplianceSystemStatus | null;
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

  function jumpToField(ref: SettingsFieldRef) {
    selectGroup(ref.group);
    filterQuery = '';
    // Panel/field may need a tick to render after the group switch.
    setTimeout(() => {
      const el = ref.fieldId ? document.getElementById(ref.fieldId) : null;
      el?.scrollIntoView({ behavior: 'smooth', block: 'center' });
      el?.focus({ preventScroll: true });
    }, 60);
  }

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
  let fallbackPassword = $state('');
  let fallbackPasswordConfirm = $state('');
  let securityMsg = $state<string | null>(null);

  // Security & 2FA (Edge admin): loaded from the auth status endpoint.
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

  function applyGoogleConfig(info: GoogleConfigInfo) {
    googleConfig = info;
    googleClientId = info.client_id ?? '';
    googleClientSecret = '';
    googleRedirectUris = info.redirect_uris.join('\n');
    googleAllowedEmail = info.allowed_email ?? '';
  }

  async function refreshGoogleConfig() {
    try {
      applyGoogleConfig(await fetchGoogleConfig());
    } catch {
      googleConfig = null;
    }
  }

  /** The redirect URI for the address this UI is open at right now. */
  function currentGoogleRedirectUri(): string {
    return `${location.origin}/api/v1/auth/google/callback`;
  }

  function addCurrentGoogleRedirectUri() {
    const uri = currentGoogleRedirectUri();
    const lines = googleRedirectUris.split('\n').map((l) => l.trim()).filter(Boolean);
    if (!lines.includes(uri)) lines.push(uri);
    googleRedirectUris = lines.join('\n');
  }

  async function handleSaveGoogleConfig() {
    if (busy) return;
    const redirectUris = googleRedirectUris
      .split(/[\n,;]/)
      .map((l) => l.trim())
      .filter(Boolean);
    if (!googleClientId.trim() || redirectUris.length === 0) {
      googleMsg = 'Enter the client ID and at least one redirect URI.';
      return;
    }
    busy = true;
    googleMsg = null;
    try {
      const info = await saveGoogleConfig({
        clientId: googleClientId,
        clientSecret: googleClientSecret,
        redirectUris,
        allowedEmail: googleAllowedEmail
      });
      applyGoogleConfig(info);
      googleMsg =
        'Google sign-in configured — the “Sign in with Google” button is now available. Register every redirect URI above in Google Cloud Console too.';
    } catch (e: any) {
      googleMsg = e?.message ?? 'Could not save the Google config.';
    } finally {
      busy = false;
    }
  }

  async function handleDeleteGoogleConfig() {
    if (busy) return;
    busy = true;
    googleMsg = null;
    try {
      const info = await deleteGoogleConfig();
      applyGoogleConfig(info);
      googleMsg = info.configured
        ? 'Saved config removed — the environment fallback is now in effect.'
        : 'Google sign-in config removed — the sign-in button is hidden again.';
    } catch (e: any) {
      googleMsg = e?.message ?? 'Could not remove the Google config.';
    } finally {
      busy = false;
    }
  }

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

  async function handleOsPasswordChange() {
    osPwMsg = null;
    if (!osCurrentPw || !osNewPw) return;
    if (osNewPw.length < 8) {
      flash('OS password must be at least 8 characters long.', true);
      return;
    }
    if (osNewPw !== osNewPw2) {
      flash('OS passwords do not match.', true);
      return;
    }
    busy = true;
    try {
      const res = await changeOsPassword({ currentPassword: osCurrentPw, newPassword: osNewPw });
      osPwMsg = res.message;
      osCurrentPw = '';
      osNewPw = '';
      osNewPw2 = '';
      flash('OS user password changed.');
    } catch (e: any) {
      if (e?.unavailable) {
        flash(
          'OS password change is not available on this install — the image helper is missing. Change it with `passwd` over SSH instead.',
          true
        );
      } else {
        flash(e?.message ?? 'Could not change the OS password.', true);
      }
    } finally {
      busy = false;
    }
  }

  async function handleHotspotPasswordChange() {
    hotspotPwMsg = null;
    if (!hotspotCurrentPw || !hotspotNewPw) return;
    if (hotspotNewPw.length < 8 || hotspotNewPw.length > 63) {
      flash('Hotspot password must be 8–63 characters long.', true);
      return;
    }
    if (hotspotNewPw !== hotspotNewPw2) {
      flash('Hotspot passwords do not match.', true);
      return;
    }
    busy = true;
    try {
      const res = await changeHotspotPassword({
        currentPassword: hotspotCurrentPw,
        newPassword: hotspotNewPw
      });
      hotspotPwMsg = res.message;
      hotspotCurrentPw = '';
      hotspotNewPw = '';
      hotspotNewPw2 = '';
      flash('Setup hotspot password changed.');
    } catch (e: any) {
      flash(e?.message ?? 'Could not change the hotspot password.', true);
    } finally {
      busy = false;
    }
  }

  async function refreshPairedDevices() {
    try {
      pairedDevices = await fetchPairedDevices();
    } catch {
      pairedDevices = null;
    }
    if (totpEnabled) await refreshRecoveryCodes();
  }

  async function handleRevokePairedDevice(id: string, name: string) {
    if (busy) return;
    busy = true;
    securityMsg = null;
    try {
      await revokePairedDevice(id);
      pairedDevices = await fetchPairedDevices();
      securityMsg = `Revoked ${name}. That device can no longer administer this Pi; re-pair it from the Remote settings QR if needed.`;
    } catch (e: any) {
      securityMsg = e?.message ?? 'Could not revoke that device.';
    } finally {
      busy = false;
    }
  }

  async function handleSetFallbackPassword() {
    if (busy) return;
    if (fallbackPassword.length < 8) {
      securityMsg = 'Password must be at least 8 characters long.';
      return;
    }
    if (fallbackPassword !== fallbackPasswordConfirm) {
      securityMsg = 'Passwords do not match.';
      return;
    }
    busy = true;
    securityMsg = null;
    try {
      await setupEdgeAdmin(fallbackPassword);
      fallbackPassword = '';
      fallbackPasswordConfirm = '';
      passwordConfigured = true;
      securityMsg = 'Optional admin password saved. Paired devices keep working as before.';
    } catch (e: any) {
      securityMsg = e?.message ?? 'Could not save the password.';
    } finally {
      busy = false;
    }
  }

  function fmtTs(ts: number | null | undefined): string {
    return ts ? new Date(ts * 1000).toLocaleString() : 'never';
  }

  async function refreshRecoveryCodes() {
    try {
      const res = await fetchTotpRecoveryCodes();
      recoveryCodes = res.codes;
      recoveryRemaining = res.remaining;
    } catch {
      recoveryCodes = null;
    }
  }

  async function handleRegenerateRecoveryCodes() {
    if (!recoveryPassword || busy) return;
    busy = true;
    recoveryMsg = null;
    try {
      const res = await regenerateTotpRecoveryCodes(recoveryPassword);
      recoveryNewCodes = res.codes;
      recoveryCopied = false;
      recoveryPassword = '';
      await refreshRecoveryCodes();
      recoveryMsg =
        'Fresh recovery codes generated — the old set no longer works. Save these now; they are shown once.';
    } catch (e: any) {
      recoveryMsg = e?.message ?? 'Could not regenerate recovery codes.';
    } finally {
      busy = false;
    }
  }

  async function handleRevokeRecoveryCode(id: string) {
    if (!recoveryPassword || busy) return;
    busy = true;
    recoveryMsg = null;
    try {
      await revokeTotpRecoveryCodes(recoveryPassword, id);
      recoveryPassword = '';
      await refreshRecoveryCodes();
      recoveryMsg = 'Recovery code revoked.';
    } catch (e: any) {
      recoveryMsg = e?.message ?? 'Could not revoke the recovery code.';
    } finally {
      busy = false;
    }
  }

  async function handleRevokeAllRecoveryCodes() {
    if (!recoveryPassword || busy) return;
    busy = true;
    recoveryMsg = null;
    try {
      await revokeTotpRecoveryCodes(recoveryPassword);
      recoveryNewCodes = null;
      recoveryPassword = '';
      await refreshRecoveryCodes();
      recoveryMsg =
        'All recovery codes revoked. Generate a fresh set below, or you will have no way back in if the authenticator app is lost.';
    } catch (e: any) {
      recoveryMsg = e?.message ?? 'Could not revoke the recovery codes.';
    } finally {
      busy = false;
    }
  }

  async function copyFreshRecoveryCodes() {
    if (!recoveryNewCodes) return;
    try {
      await navigator.clipboard.writeText(recoveryNewCodes.join('\n'));
      recoveryCopied = true;
    } catch {
      recoveryMsg = 'Copy failed — write the codes down by hand.';
    }
  }

  function handleTotpEnabled(freshToken?: string) {
    if (freshToken) saveEdgeToken(freshToken);
    totpEnabled = true;
    totpKey += 1;
    refreshRecoveryCodes();
    flash('Two-factor sign-in enabled for the Edge admin.');
  }

  async function handleTotpDisable() {
    if (!totpDisablePassword || busy) return;
    busy = true;
    try {
      const res = await disableEdgeTotp(totpDisablePassword);
      if (res.token) saveEdgeToken(res.token);
      totpEnabled = false;
      totpDisablePassword = '';
      flash('Two-factor sign-in disabled.');
    } catch (e: any) {
      flash(e?.message ?? 'Could not disable two-factor sign-in', true);
    } finally {
      busy = false;
    }
  }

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
    !!draft && (!draft.read_only_mode || draft.control.allow_unverified_register_writes)
  );

  // --- Devices editor ------------------------------------------------------
  let editingDevice = $state<DeviceConfig | null>(null);
  let deviceIsNew = $state(false);
  let confirmDeleteId = $state<string | null>(null);

  function newDevice(): DeviceConfig {
    // Default profile is the RUiXU RX-12K — the default/main inverter.
    // The EG4 12000XP is just another option in the list, never the default.
    const defaultProfile =
      profiles.find((p) => p.id === 'ruixu_rx12k_saj_h2') ?? profiles[0];
    return {
      id: '',
      name: '',
      profile_id: defaultProfile?.id ?? '',
      enabled: true,
      allow_writes: false,
      transport: { type: 'modbus_tcp', host: '127.0.0.1', port: 502, unit_id: 1 }
    };
  }

  function startAddDevice() {
    editingDevice = newDevice();
    deviceIsNew = true;
  }

  function startEditDevice(d: DeviceConfig) {
    editingDevice = JSON.parse(JSON.stringify(d));
    deviceIsNew = false;
  }

  function setTransportType(t: DeviceConfig['transport']['type']) {
    if (!editingDevice) return;
    if (t === 'modbus_tcp' || t === 'rtu_over_tcp') {
      const prev = editingDevice.transport;
      const host = 'host' in prev ? prev.host : '127.0.0.1';
      const port = 'port' in prev && typeof prev.port === 'number' ? prev.port : 502;
      editingDevice.transport =
        t === 'modbus_tcp'
          ? { type: 'modbus_tcp', host, port, unit_id: 'unit_id' in prev ? prev.unit_id : 1 }
          : { type: 'rtu_over_tcp', host, port, unit_id: 'unit_id' in prev ? prev.unit_id : 1 };
    } else {
      const prev = editingDevice.transport;
      const port = 'port' in prev && typeof prev.port === 'string' ? prev.port : '/dev/serial/by-id/';
      editingDevice.transport =
        t === 'modbus_rtu'
          ? { type: 'modbus_rtu', port, baud_rate: 9600, unit_id: 'unit_id' in prev ? prev.unit_id : 1 }
          : { type: 'passive_rs485', port, baud_rate: 9600, unit_id: 'unit_id' in prev ? prev.unit_id : 1 };
    }
    markDirty();
  }

  function commitDevice() {
    if (!draft || !editingDevice) return;
    const d = editingDevice;
    if (!d.id.trim() || !d.name.trim() || !d.profile_id) {
      flash('Device needs an id, a name, and a profile.', true);
      return;
    }
    if (/\s/.test(d.id) || d.id.includes('/') || d.id.includes('..')) {
      flash('Device id must be a plain slug with no spaces, slashes, or "..".', true);
      return;
    }
    const idx = draft.devices.findIndex((x) => x.id === d.id);
    if (deviceIsNew && idx >= 0) {
      flash(`A device with id "${d.id}" already exists.`, true);
      return;
    }
    if (idx >= 0) draft.devices[idx] = JSON.parse(JSON.stringify(d));
    else draft.devices.push(JSON.parse(JSON.stringify(d)));
    editingDevice = null;
    markDirty();
    flash('Device staged — press "Save Devices" to write it to the Pi.');
  }

  function removeDevice(id: string) {
    if (!draft) return;
    draft.devices = draft.devices.filter((d) => d.id !== id);
    confirmDeleteId = null;
    markDirty();
    flash('Device staged for removal — press "Save Devices" to apply.');
  }

  // --- Alert channels ------------------------------------------------------
  let editingChannel = $state<AlertChannelConfig | null>(null);
  let channelIsNew = $state(false);
  let channelTokenInput = $state('');
  let channelTokenCleared = $state(false);
  let channelTestStatus = $state<string | null>(null);

  function startAddChannel() {
    editingChannel = {
      id: `channel-${Date.now().toString(36)}`,
      name: '',
      kind: 'ntfy',
      endpoint: 'https://ntfy.sh/opensolarpi-alerts',
      token_or_secret: null,
      enabled: true
    };
    channelIsNew = true;
    channelTokenInput = '';
    channelTokenCleared = false;
  }

  function startEditChannel(c: AlertChannelConfig) {
    editingChannel = JSON.parse(JSON.stringify(c));
    channelIsNew = false;
    channelTokenInput = '';
    channelTokenCleared = false;
  }

  function commitChannel() {
    if (!draft || !editingChannel) return;
    const c = editingChannel;
    if (!c.name.trim() || !c.endpoint.trim()) {
      flash('Alert channel needs a name and an endpoint.', true);
      return;
    }
    // Token rule: blank keeps the stored token ("***" sentinel, preserved
    // server-side by channel id); null only when explicitly cleared.
    c.token_or_secret = channelTokenCleared
      ? null
      : channelTokenInput.trim()
        ? channelTokenInput.trim()
        : channelIsNew
          ? null
          : '***';
    const idx = draft.alert_channels.findIndex((x) => x.id === c.id);
    if (idx >= 0) draft.alert_channels[idx] = JSON.parse(JSON.stringify(c));
    else draft.alert_channels.push(JSON.parse(JSON.stringify(c)));
    editingChannel = null;
    markDirty();
    flash('Alert channel staged — press "Save Alert Channels" to persist it.');
  }

  async function handleTestChannel(c: AlertChannelConfig) {
    channelTestStatus = 'Sending test notification...';
    try {
      const res = await testAlertChannel({
        ...c,
        // Test with the typed token when one was entered; otherwise test
        // without a token (the stored token is never sent back to the UI).
        token_or_secret: channelTokenInput.trim() ? channelTokenInput.trim() : null
      });
      channelTestStatus = res.ok ? 'Notification delivered.' : `Error: ${res.error}`;
    } catch (e: any) {
      channelTestStatus = `Error: ${e?.message ?? String(e)}`;
    }
  }

  // --- Load shedding tiers / dump loads ------------------------------------
  let editingTier = $state<{ kind: 'tier' | 'dump'; index: number; value: any } | null>(null);

  function startAddTier(kind: 'tier' | 'dump') {
    if (!draft) return;
    const value =
      kind === 'tier'
        ? {
            id: `tier-${Date.now().toString(36)}`,
            name: '',
            priority: (draft.offgrid.load_shedding.tiers.length + 1) as number,
            shed_below_soc_pct: 40,
            restore_above_soc_pct: 52,
            min_dwell_seconds: 300,
            relay_kind: 'shelly_gen2',
            endpoint: '',
            estimated_watts: 0
          }
        : {
            id: `dump-${Date.now().toString(36)}`,
            name: '',
            enable_above_soc_pct: 92,
            disable_below_soc_pct: 86,
            min_surplus_w: 1500,
            min_dwell_seconds: 300,
            relay_kind: 'shelly_gen2',
            endpoint: '',
            estimated_watts: 0
          };
    editingTier = { kind, index: -1, value };
  }

  function commitTier() {
    if (!draft || !editingTier) return;
    const { kind, index, value } = editingTier;
    if (!value.name.trim() || !value.endpoint.trim()) {
      flash('Load entry needs a name and a relay endpoint.', true);
      return;
    }
    const list =
      kind === 'tier' ? draft.offgrid.load_shedding.tiers : draft.offgrid.load_shedding.dump_loads;
    if (index >= 0) list[index] = JSON.parse(JSON.stringify(value));
    else list.push(JSON.parse(JSON.stringify(value)));
    editingTier = null;
    markDirty();
    flash('Load entry staged — press "Save Load Shedding" to apply.');
  }

  // --- OTA key rotation (two-step + password/2FA re-auth) -----------------
  // svelte-ignore state_referenced_locally
  let sysStatus = $state.raw<ApplianceSystemStatus | null>(initialSysStatus);
  let otaKeyInput = $state('');
  let otaKeyPassword = $state('');
  let otaKeyTotp = $state('');
  let otaKeyArmed = $state(false);

  async function refreshSysStatus() {
    try {
      sysStatus = await fetchSysStatus();
    } catch {
      // shown as unavailable in the OTA panel
    }
  }

  async function handleRotateOtaKey() {
    if (!otaKeyArmed) {
      otaKeyArmed = true;
      return;
    }
    if (!otaKeyPassword.trim()) {
      flash('Enter your current admin password to confirm OTA key rotation.', true);
      return;
    }
    busy = true;
    try {
      const res = await rotateOtaKey(
        otaKeyInput.trim(),
        otaKeyPassword,
        otaKeyTotp.trim() || undefined
      );
      otaKeyInput = '';
      otaKeyPassword = '';
      otaKeyTotp = '';
      otaKeyArmed = false;
      flash(res.message);
      onConfigUpdated();
      await refreshSysStatus();
    } catch (e: any) {
      flash(`OTA key rotation failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  async function handleOtaRollback() {
    busy = true;
    try {
      const res = await rollbackOtaVersion();
      flash(res.message);
      await refreshSysStatus();
    } catch (e: any) {
      flash(`Rollback failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  // --- OTA update check + apply (real behavior) -------------------------
  // Check asks the daemon for the signed manifest; Apply posts that
  // manifest to the signed-OTA apply endpoint. Separate buttons —
  // never one combined "backup and update" action.
  let otaCheck = $state<OtaCheckResult | null>(null);
  let otaCheckBusy = $state(false);

  async function handleCheckUpdates() {
    if (otaCheckBusy) return;
    otaCheckBusy = true;
    otaCheck = null;
    try {
      otaCheck = await checkOtaUpdates();
      if (otaCheck.update_available) {
        flash(
          `Update available: v${otaCheck.current_version} → v${otaCheck.latest_version} (${otaCheck.channel}).`
        );
      } else {
        flash(`Up to date — v${otaCheck.current_version} is the latest ${otaCheck.channel} release.`);
      }
      if (!otaCheck.key_configured) {
        flash('No OTA signing key is configured — apply will fail until a key is set below.', true);
      } else if (!otaCheck.signature_verified) {
        flash('The manifest signature did not verify — apply is refused.', true);
      }
    } catch (e: any) {
      flash(`Update check failed: ${e?.message ?? String(e)}`, true);
    } finally {
      otaCheckBusy = false;
    }
  }

  async function handleApplyUpdate() {
    if (!otaCheck?.manifest || busy) return;
    if (
      !window.confirm(
        `Apply update to v${otaCheck.latest_version}? The Pi installs the signed release and restarts into it. The previous version stays available for rollback.`
      )
    )
      return;
    busy = true;
    try {
      const res = await applyOtaUpdate(otaCheck.manifest);
      flash(res.message);
      otaCheck = null;
      await refreshSysStatus();
    } catch (e: any) {
      flash(`Update apply failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  // --- Custom profiles ------------------------------------------------------
  let customProfiles = $state<CustomProfileEntry[]>([]);
  let customProfilesLoaded = $state(false);
  let confirmCustomDelete = $state<string | null>(null);

  async function refreshCustomProfiles() {
    try {
      customProfiles = await fetchCustomProfiles();
      customProfilesLoaded = true;
    } catch (e: any) {
      flash(`Could not list custom profiles: ${e?.message ?? String(e)}`, true);
    }
  }

  async function handleDeleteCustomProfile(id: string) {
    busy = true;
    try {
      const res = await deleteCustomProfile(id);
      confirmCustomDelete = null;
      flash(res.message);
      await refreshCustomProfiles();
    } catch (e: any) {
      flash(`Delete failed: ${e?.message ?? String(e)}`, true);
    } finally {
      busy = false;
    }
  }

  // Phase 1.4: per-group lazy fetches. Opening Settings (System
  // group) fires no Settings-owned request at all — sys status and
  // auth status arrive as props from App. Security/devices/
  // connections data loads on first entry to that group only.
  const groupLoaded = new Set<string>();
  $effect(() => {
    const g = group;
    if (groupLoaded.has(g)) return;
    groupLoaded.add(g);
    if (g === 'security') {
      refreshPairedDevices();
      refreshGoogleConfig();
    } else if (g === 'devices') {
      refreshCustomProfiles();
    } else if (g === 'connections') {
      fetchMqttBridge()
        .then((t) => (mqttBridgeConf = t))
        .catch(() => (mqttBridgeConf = ''));
    } else if (g === 'system' && !sysStatus) {
      refreshSysStatus();
    }
  });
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
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Site &amp; Polling</h2>
          <div class="panel-sub">Identity, timezone, and how often the Pi polls hardware and flushes to disk</div>
        </div>
        <button class="btn sm primary" onclick={() => saveAppSection('Site settings')} disabled={busy}>
          Save Site Settings
        </button>
      </div>
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label for="set-site-name">Site Name</label>
          <input id="set-site-name" class="input" bind:value={draft.site_name} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="set-site-id">Site ID (read-only)</label>
          <input id="set-site-id" class="input mono" value={draft.site_id} disabled />
        </div>
        <div class="field">
          <label for="set-tz">Timezone Offset (hours from UTC)</label>
          <input id="set-tz" type="number" step="1" min="-12" max="14" class="input mono" bind:value={draft.tz_offset_hours} oninput={markDirty} />
          <div class="kpi-meta">Pacific Time is UTC−8 (UTC−7 during daylight saving).</div>
        </div>
        <div class="field">
          <label for="set-poll">Poll Interval (ms, server clamps 500–30,000)</label>
          <input id="set-poll" type="number" step="100" min="500" max="30000" class="input mono" bind:value={draft.poll_interval_ms} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="set-flush">Storage Flush Interval (s, server clamps 5–300)</label>
          <input id="set-flush" type="number" step="5" min="5" max="300" class="input mono" bind:value={draft.storage_flush_interval_s} oninput={markDirty} />
          <div class="kpi-meta">Longer flushes mean fewer SD-card writes.</div>
        </div>
      </div>
      {#if snap}
        <div class="table-wrap">
          <table class="mono">
            <tbody>
              <tr><td>Hostname / Arch</td><td>{snap.system.hostname} ({snap.system.arch})</td></tr>
              <tr><td>RAM Usage</td><td>{snap.system.ram_used_mb} / {snap.system.ram_total_mb} MB</td></tr>
              <tr><td>CPU Temp / Use / Load</td><td>{snap.system.cpu_temp_c ?? '—'}°C · {snap.system.cpu_usage_pct ?? '—'}% · {snap.system.load_avg_1m.toFixed(2)}</td></tr>
              <tr><td>SD Writes Recorded</td><td>{snap.system.sd_writes_mb_total} MB</td></tr>
              <tr><td>Uptime</td><td>{Math.floor(snap.system.uptime_seconds / 3600)}h {Math.floor((snap.system.uptime_seconds % 3600) / 60)}m</td></tr>
            </tbody>
          </table>
        </div>
      {/if}
      <div class="settings-link-rows">
        <button class="settings-link-row" onclick={() => selectGroup('power')}>
          <span>Grid-tied tariffs</span><span class="kpi-meta">Power → Grid-Tied ›</span>
        </button>
        <button class="settings-link-row" onclick={() => onShowView?.('energy')}>
          <span>Solar forecast &amp; tariffs totals</span><span class="kpi-meta">Energy → Totals &amp; Forecast ›</span>
        </button>
        <button class="settings-link-row" onclick={() => onShowView?.('settings', 'remote')}>
          <span>Remote access &amp; site members</span><span class="kpi-meta">Remote &amp; Sites ›</span>
        </button>
      </div>
      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Site & polling', (d) => { cur.tz_offset_hours = d.tz_offset_hours; cur.poll_interval_ms = d.poll_interval_ms; cur.storage_flush_interval_s = d.storage_flush_interval_s; }); }} disabled={busy}>
          {dangerArmed === 'Site & polling' ? 'Confirm reset — draft only, Save applies' : 'Reset Site & polling to defaults…'}
        </button>
      </div>
    </section>
  {/if}

  {#if group === 'devices'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Devices</h2>
          <div class="panel-sub">
            Every inverter, BMS, and meter the daemon polls. Adding a device here is the GUI way to
            do what used to need a config-file edit — pick a profile, pick a transport, save.
          </div>
        </div>
        <div style="display:flex; gap:8px; flex-wrap:wrap;">
          <button class="btn sm primary" onclick={startAddDevice} disabled={busy}>+ Add Device</button>
          <button class="btn sm primary" onclick={() => saveAppSection('Devices')} disabled={busy}>
            Save Devices
          </button>
        </div>
      </div>

      {#if draft.devices.length === 0}
        <p class="kpi-meta">No devices configured.</p>
      {:else}
        <div class="table-wrap" style="margin-bottom:12px;">
          <table>
            <thead>
              <tr><th>ID</th><th>Name</th><th>Profile</th><th>Transport</th><th>Enabled</th><th>Writes</th><th></th></tr>
            </thead>
            <tbody class="mono" style="font-size:12.5px;">
              {#each draft.devices as d}
                {@const prof = profiles.find((p) => p.id === d.profile_id)}
                <tr>
                  <td>{d.id}</td>
                  <td>{d.name}</td>
                  <td>
                    {prof ? `${prof.vendor} ${prof.model}` : d.profile_id}
                    {#if prof && !prof.register_map_verified}
                      <span class="badge muted" title="Register map not bench-verified">UNVERIFIED</span>
                    {/if}
                  </td>
                  <td>
                    {#if d.transport.type === 'modbus_tcp' || d.transport.type === 'rtu_over_tcp'}
                      {d.transport.type === 'modbus_tcp' ? 'Modbus TCP' : 'RTU over TCP'} · {d.transport.host}:{d.transport.port} · unit {d.transport.unit_id}
                    {:else}
                      {d.transport.type === 'modbus_rtu' ? 'Modbus RTU' : 'Passive RS485'} · {d.transport.port} · {d.transport.baud_rate} baud · unit {d.transport.unit_id}
                    {/if}
                  </td>
                  <td>{d.enabled ? 'Yes' : 'No'}</td>
                  <td>{d.allow_writes ? 'Yes' : 'No'}</td>
                  <td style="white-space:nowrap;">
                    <button class="btn sm" onclick={() => startEditDevice(d)}>Edit</button>
                    {#if confirmDeleteId === d.id}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => removeDevice(d.id)}>
                        Confirm Delete?
                      </button>
                    {:else}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => (confirmDeleteId = d.id)}>
                        Delete
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}

      {#if editingDevice}
        <div style="border-top:1px solid var(--border); padding-top:14px;">
          <h3 class="panel-title" style="margin-bottom:10px;">
            {deviceIsNew ? 'Add Device' : `Edit Device · ${editingDevice.id}`}
          </h3>
          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="dev-id">Device ID (slug, no spaces)</label>
              <input id="dev-id" class="input mono" bind:value={editingDevice.id} disabled={!deviceIsNew} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="dev-name">Display Name</label>
              <input id="dev-name" class="input" bind:value={editingDevice.name} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="dev-profile">Hardware Profile</label>
              <select id="dev-profile" class="select" bind:value={editingDevice.profile_id} onchange={markDirty}>
                {#each profiles as p}
                  <option value={p.id}>
                    {p.vendor} {p.model} ({p.kind}){p.register_map_verified ? '' : ' — UNVERIFIED MAP'}
                  </option>
                {/each}
              </select>
              <div class="kpi-meta">
                All shipped maps are unverified until bench-tested — see Hardware Profiles below.
              </div>
            </div>
            <div class="field">
              <label for="dev-transport">Transport</label>
              <select
                id="dev-transport"
                class="select"
                value={editingDevice.transport.type}
                onchange={(e) => setTransportType(e.currentTarget.value as DeviceConfig['transport']['type'])}
              >
                <option value="modbus_tcp">Modbus TCP (Waveshare / simulator)</option>
                <option value="rtu_over_tcp">Modbus RTU over TCP (Waveshare transparent)</option>
                <option value="modbus_rtu">Modbus RTU (USB-RS485 serial)</option>
                <option value="passive_rs485">Passive RS485 listener (factory dongle attached)</option>
              </select>
            </div>
            {#if editingDevice.transport.type === 'modbus_tcp' || editingDevice.transport.type === 'rtu_over_tcp'}
              <div class="field">
                <label for="dev-host">Host</label>
                <input id="dev-host" class="input mono" bind:value={editingDevice.transport.host} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="dev-port">TCP Port</label>
                <input id="dev-port" type="number" min="1" max="65535" class="input mono" bind:value={editingDevice.transport.port} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="dev-unit">Unit ID</label>
                <input id="dev-unit" type="number" min="1" max="247" class="input mono" bind:value={editingDevice.transport.unit_id} oninput={markDirty} />
              </div>
            {:else}
              <div class="field">
                <label for="dev-sport">Serial Port</label>
                <input id="dev-sport" class="input mono" placeholder="/dev/serial/by-id/…" bind:value={editingDevice.transport.port} oninput={markDirty} />
                <div class="kpi-meta">Prefer a /dev/serial/by-id/ path — it survives USB re-plugs.</div>
              </div>
              <div class="field">
                <label for="dev-baud">Baud Rate</label>
                <input id="dev-baud" type="number" min="300" max="921600" class="input mono" bind:value={editingDevice.transport.baud_rate} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="dev-sunit">Unit ID</label>
                <input id="dev-sunit" type="number" min="1" max="247" class="input mono" bind:value={editingDevice.transport.unit_id} oninput={markDirty} />
              </div>
            {/if}
          </div>
          <div style="display:flex; gap:16px; margin-bottom:12px; font-size:13px; flex-wrap:wrap;">
            <label><input type="checkbox" bind:checked={editingDevice.enabled} onchange={markDirty} /> Enabled (polled)</label>
            <label><input type="checkbox" bind:checked={editingDevice.allow_writes} onchange={markDirty} /> Allow writes to this device</label>
          </div>
          <p class="kpi-meta" style="margin-bottom:12px;">
            Writes stay blocked globally while Read-Only mode is on (Safety group), and
            unverified-map writes stay blocked unless explicitly allowed there.
          </p>
          <div style="display:flex; gap:8px;">
            <button class="btn sm primary" onclick={commitDevice}>Stage Device</button>
            <button class="btn sm" onclick={() => (editingDevice = null)}>Cancel</button>
          </div>
        </div>
      {/if}
    </section>
  {/if}

  {#if group === 'devices'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Homestead Sensors</h2>
          <div class="panel-sub">Cistern, fuel tank, and battery-room sensors. Sensors are devices too — they live here now.</div>
        </div>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Homestead sensor settings')} disabled={busy}>
          Save
        </button>
      </div>
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.homestead.enabled} onchange={markDirty} /> Homestead sensors enabled
          </label>
        </div>
        <div class="field">
          <label for="hs-cistern-ep">Cistern Level Endpoint (optional)</label>
          <input id="hs-cistern-ep" class="input mono" placeholder="http://esphome.local/sensor/cistern_pct" bind:value={draft.offgrid.homestead.cistern_endpoint} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-cistern-cap">Cistern Capacity (gal)</label>
          <input id="hs-cistern-cap" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.homestead.cistern_capacity_gallons} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-cistern-stop">Stop Well Pump Above (%)</label>
          <input id="hs-cistern-stop" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.homestead.cistern_stop_pump_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-cistern-low">Cistern Low Alert Below (%)</label>
          <input id="hs-cistern-low" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.homestead.cistern_low_alert_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-fuel-ep">Fuel Tank Endpoint (optional)</label>
          <input id="hs-fuel-ep" class="input mono" bind:value={draft.offgrid.homestead.fuel_tank_endpoint} oninput={markDirty} />
          <div class="kpi-meta">Without a real fuel reading, AGS fuel interlocks stay open — see Generator.</div>
        </div>
        <div class="field">
          <label for="hs-fuel-type">Fuel Tank Type</label>
          <select id="hs-fuel-type" class="select" bind:value={draft.offgrid.homestead.fuel_tank_type} onchange={markDirty}>
            <option value="propane">Propane</option>
            <option value="diesel">Diesel</option>
            <option value="gasoline">Gasoline</option>
          </select>
        </div>
        <div class="field">
          <label for="hs-fuel-cap">Fuel Tank Capacity (units)</label>
          <input id="hs-fuel-cap" type="number" step="10" min="0" max="100000" class="input mono" bind:value={draft.offgrid.homestead.fuel_tank_capacity_units} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-fuel-low">Fuel Low Alert Below (%)</label>
          <input id="hs-fuel-low" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.homestead.fuel_tank_low_alert_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-w1">Battery Room 1-Wire Path (optional)</label>
          <input id="hs-w1" class="input mono" placeholder="/sys/bus/w1/devices/28-…/w1_slave" bind:value={draft.offgrid.homestead.battery_room_w1_path} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="hs-baro">Barometer Endpoint (optional)</label>
          <input id="hs-baro" class="input mono" bind:value={draft.offgrid.homestead.barometer_endpoint} oninput={markDirty} />
        </div>
      </div>

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Homestead sensors', (d) => { cur.offgrid.homestead = d.offgrid.homestead; }); }} disabled={busy}>
          {dangerArmed === 'Homestead sensors' ? 'Confirm reset — draft only, Save applies' : 'Reset Homestead sensors to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'safety'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Safety &amp; Writes</h2>
          <div class="panel-sub">
            The master gates for anything that touches hardware. Read-only is the default and the
            safe state — the daemon ships with it on.
          </div>
        </div>
        <button
          class="btn sm primary"
          onclick={() => saveAppSection('Write safety')}
          disabled={busy || (safetyUnsafe && !safetyAck)}
        >
          Save Write Safety
        </button>
      </div>

      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field" style="grid-column: 1 / -1;">
          <label style="display:flex; align-items:center; gap:8px; font-size:14px;">
            <input type="checkbox" bind:checked={draft.read_only_mode} onchange={markDirty} />
            <strong>Read-only mode {draft.read_only_mode ? 'ON — no hardware writes' : 'OFF — writes enabled'}</strong>
          </label>
          <div class="kpi-meta" style="margin-top:4px;">
            With read-only on, the UI, the REST API, and automations can only observe. Turning it
            off is what lets the app write inverter settings, start the generator, and shed loads.
          </div>
        </div>
      </div>

      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_ui_writes} onchange={markDirty} /> Allow UI writes
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_rest_writes} onchange={markDirty} /> Allow REST API writes
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_automation_writes} onchange={markDirty} /> Allow automation writes
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.global_dry_run} onchange={markDirty} /> Global dry-run (log writes, don't send them)
          </label>
        </div>
        <div class="field">
          <label for="set-writecap">Daily write cap per device (server clamps 1–500)</label>
          <input id="set-writecap" type="number" min="1" max="500" class="input mono" bind:value={draft.control.default_daily_write_cap} oninput={markDirty} />
          <div class="kpi-meta">EEPROM wear guard — the daemon refuses writes past this cap.</div>
        </div>
        <div class="field" style="grid-column: 1 / -1;">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.control.allow_unverified_register_writes} onchange={markDirty} />
            <strong>Allow writes to unverified register maps</strong>
          </label>
          <div class="kpi-meta" style="margin-top:4px;">
            All 19 shipped profiles are unverified — their register addresses have not been
            bench-checked against the real inverter firmware. Enabling this lets the daemon write
            to addresses that may be wrong. Only enable after a live read-only Modbus scan
            confirms the map against your hardware.
          </div>
        </div>
      </div>

      {#if safetyUnsafe}
        <div class="kpi-card" style="border-color:var(--danger); padding:12px 14px;">
          <strong style="color:var(--danger);">This enables hardware writes.</strong>
          <div class="kpi-meta" style="margin:6px 0 10px;">
            With read-only off (or unverified-map writes allowed), the app can change inverter
            settings and start the generator. Make sure the register maps have been verified
            against your RX-12K first, and that the battery bank settings in the Power group
            match your real bank.
          </div>
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={safetyAck} />
            I understand this enables hardware writes to my inverter and generator
          </label>
        </div>
      {/if}

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Write safety', (d) => { cur.read_only_mode = d.read_only_mode; cur.control = d.control; safetyAck = false; }); }} disabled={busy}>
          {dangerArmed === 'Write safety' ? 'Confirm reset — draft only, Save applies' : 'Reset Write safety to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'safety'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Hardware Guard</h2>
          <div class="panel-sub">Watchdog and low-voltage safe shutdown — safety gates, grouped with write safety.</div>
        </div>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Hardware guard settings')} disabled={busy}>
          Save
        </button>
      </div>
      <div style="border-top:1px solid var(--border); padding-top:14px; margin-bottom:14px;">
        <div class="field-grid">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.hardware_guard.socketcan_tx_enabled} onchange={markDirty} /> SocketCAN TX enabled
            </label>
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.hardware_guard.watchdog_enabled} onchange={markDirty} /> Hardware watchdog enabled
            </label>
          </div>
          <div class="field">
            <label for="hg-wd">Watchdog Timeout (s)</label>
            <input id="hg-wd" type="number" min="5" max="120" class="input mono" bind:value={draft.offgrid.hardware_guard.watchdog_timeout_seconds} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.hardware_guard.low_voltage_shutdown_enabled} onchange={markDirty} /> Low-voltage safe shutdown enabled
            </label>
            <div class="kpi-meta" style="margin-top:4px;">
              Off by default on purpose — when on, the Pi checkpoints SQLite and powers itself off
              below the critical voltage.
            </div>
          </div>
          <div class="field">
            <label for="hg-lvd">Critical Shutdown Voltage (V)</label>
            <input id="hg-lvd" type="number" step="0.1" min="0" max="100" class="input mono" bind:value={draft.offgrid.hardware_guard.critical_shutdown_voltage_v} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="hg-dwell">Shutdown Dwell (s)</label>
            <input id="hg-dwell" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.hardware_guard.shutdown_dwell_seconds} oninput={markDirty} />
            <div class="kpi-meta">Voltage must stay below the threshold this long before shutdown.</div>
          </div>
        </div>
      </div>

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Hardware guard', (d) => { cur.offgrid.hardware_guard = d.offgrid.hardware_guard; }); }} disabled={busy}>
          {dangerArmed === 'Hardware guard' ? 'Confirm reset — draft only, Save applies' : 'Reset Hardware guard to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'power'}
    <section class="panel" id="panel-battery">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Battery</h2>
          <div class="panel-sub">
            Bank size, reserve, and the closed-loop CAN-BMS guard — previously only the cell taper,
            cold cutoff, and heater-off were editable.
          </div>
        </div>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Battery & CAN-BMS settings')} disabled={busy}>
          Save Battery Settings
        </button>
      </div>
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label for="bat-kwh">Bank Capacity (kWh)</label>
          <input id="bat-kwh" type="number" step="0.1" min="0" max="10000" class="input mono" bind:value={draft.offgrid.battery_bank_capacity_kwh} oninput={markDirty} />
          <div class="kpi-meta">Runtime estimates and autonomy math use this number.</div>
        </div>
        <div class="field" style="display:flex; align-items:flex-end;">
          <button
            class="btn sm"
            onclick={() => {
              if (!draft) return;
              draft.offgrid.battery_bank_capacity_kwh = 51.2;
              markDirty();
            }}
          >
            Use My Bank: 10× RX-LFP48100 = 51.2 kWh (1000 Ah @ 51.2 V)
          </button>
        </div>
        <div class="field">
          <label for="bat-reserve">Autonomy Reserve SOC (%)</label>
          <input id="bat-reserve" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.autonomy_reserve_soc_pct} oninput={markDirty} />
          <div class="kpi-meta">Below this SOC the system treats the bank as "reserve only" — {(draft.offgrid.battery_bank_capacity_kwh * draft.offgrid.autonomy_reserve_soc_pct / 100).toFixed(1)} kWh of your {draft.offgrid.battery_bank_capacity_kwh} kWh bank stays in reserve.</div>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.can_bms.enabled} onchange={markDirty} /> CAN-BMS enabled
          </label>
        </div>
        <div class="field">
          <label for="can-iface">CAN Interface</label>
          <input id="can-iface" class="input mono" bind:value={draft.offgrid.can_bms.interface} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-proto">CAN Protocol</label>
          <select id="can-proto" class="select" bind:value={draft.offgrid.can_bms.protocol} onchange={markDirty}>
            <option value="pylontech_can">Pylontech CAN</option>
            <option value="luxpower_can">Luxpower CAN</option>
          </select>
        </div>
        <div class="field">
          <label for="can-cv">Target Charge Voltage (V)</label>
          <input id="can-cv" type="number" step="0.1" min="0" max="100" class="input mono" bind:value={draft.offgrid.can_bms.target_charge_voltage_v} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-ccl">Max Charge Current (A)</label>
          <input id="can-ccl" type="number" step="1" min="0" max="1000" class="input mono" bind:value={draft.offgrid.can_bms.max_charge_current_a} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-dcl">Max Discharge Current (A)</label>
          <input id="can-dcl" type="number" step="1" min="0" max="1000" class="input mono" bind:value={draft.offgrid.can_bms.max_discharge_current_a} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-taper2">Cell Taper Start (mV)</label>
          <input id="can-taper2" type="number" min="2000" max="4500" class="input mono" bind:value={draft.offgrid.can_bms.cell_taper_start_mv} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-cutoff">Cell Hard Cutoff (mV) — CCL drops to 0 A</label>
          <input id="can-cutoff" type="number" min="2000" max="4500" class="input mono" bind:value={draft.offgrid.can_bms.cell_hard_cutoff_mv} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-cold2">Cold Charge Cutoff (°C)</label>
          <input id="can-cold2" type="number" step="0.5" min="-40" max="60" class="input mono" bind:value={draft.offgrid.can_bms.cold_charge_cutoff_c} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-heaton">Heater Pad On Below (°C)</label>
          <input id="can-heaton" type="number" step="0.5" min="-40" max="60" class="input mono" bind:value={draft.offgrid.can_bms.heater_on_c} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-heatoff">Heater Pad Off Above (°C)</label>
          <input id="can-heatoff" type="number" step="0.5" min="-40" max="60" class="input mono" bind:value={draft.offgrid.can_bms.heater_off_c} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="can-heater-ep">Heater Relay Endpoint (optional)</label>
          <input id="can-heater-ep" class="input mono" placeholder="http://192.168.1.x/relay/0" bind:value={draft.offgrid.can_bms.heater_relay_endpoint} oninput={markDirty} />
        </div>
      </div>
      <div style="border-top:1px solid var(--border); padding-top:12px;">
        <h3 class="panel-title" style="margin-bottom:10px;">DC Shunt (Victron VE.Direct)</h3>
        <div class="field-grid">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.shunt.enabled} onchange={markDirty} /> Shunt enabled
            </label>
          </div>
          <div class="field">
            <label for="shunt-port">VE.Direct Port</label>
            <input id="shunt-port" class="input mono" bind:value={draft.offgrid.shunt.vedirect_port} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="shunt-mppt">External MPPT VE.Direct Port (optional)</label>
            <input id="shunt-mppt" class="input mono" bind:value={draft.offgrid.shunt.external_mppt_vedirect_port} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="shunt-div">Parallel Divergence Alert (%)</label>
            <input id="shunt-div" type="number" step="1" min="0" max="100" class="input mono" bind:value={draft.offgrid.shunt.parallel_divergence_alert_pct} oninput={markDirty} />
          </div>
        </div>
      </div>

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Battery', (d) => { cur.offgrid.battery_bank_capacity_kwh = d.offgrid.battery_bank_capacity_kwh; cur.offgrid.autonomy_reserve_soc_pct = d.offgrid.autonomy_reserve_soc_pct; cur.offgrid.can_bms = d.offgrid.can_bms; cur.offgrid.shunt = d.offgrid.shunt; }); }} disabled={busy}>
          {dangerArmed === 'Battery' ? 'Confirm reset — draft only, Save applies' : 'Reset Battery to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'power'}
    <section class="panel" id="panel-generator">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Generator</h2>
          <div class="panel-sub">
            Every AGS field — previously only start/stop/emergency SOC, quiet hours, and relay mode
            were editable. Manual start/stop stays in the Off-Grid tab.
          </div>
        </div>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Generator (AGS) settings')} disabled={busy}>
          Save Generator Settings
        </button>
      </div>
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.ags.enabled} onchange={markDirty} /> AGS enabled
          </label>
        </div>
        <div class="field">
          <label for="ags-relay-mode">Relay Mode</label>
          <select id="ags-relay-mode" class="select" bind:value={draft.offgrid.ags.relay_mode} onchange={markDirty}>
            <option value="dry_run">Dry Run (evaluate, never energize)</option>
            <option value="inverter_dry_contact">Inverter Dry Contact</option>
            <option value="shelly_relay">Shelly Dry Relay</option>
            <option value="gpio_pin">Raspberry Pi GPIO</option>
          </select>
          <div class="kpi-meta">
            Inverter Dry Contact is rejected by the server unless the target device's profile
            declares a generator dry-contact register — no shipped profile does yet, so use
            Shelly or GPIO for a real generator.
          </div>
        </div>
        <div class="field">
          <label for="ags-target">Relay Target (device id, GPIO pin, or Shelly URL)</label>
          <input id="ags-target" class="input mono" bind:value={draft.offgrid.ags.relay_target} oninput={markDirty} />
          <div class="kpi-meta">
            Devices: {draft.devices.map((d) => d.id).join(', ') || 'none configured'}.
          </div>
        </div>
        <div class="field">
          <label for="ags-start">Start SOC (%)</label>
          <input id="ags-start" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.start_soc_pct} oninput={markDirty} />
          <div class="kpi-meta">Generator auto-start at {(draft.offgrid.battery_bank_capacity_kwh * draft.offgrid.ags.start_soc_pct / 100).toFixed(1)} kWh remaining in the bank.</div>
        </div>
        <div class="field">
          <label for="ags-stop">Bulk-Only Stop SOC (%)</label>
          <input id="ags-stop" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.stop_soc_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-emerg">Emergency SOC (%) — overrides quiet hours</label>
          <input id="ags-emerg" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.emergency_soc_pct} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-startv">Start Voltage (V)</label>
          <input id="ags-startv" type="number" step="0.1" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.start_voltage_v} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-overw">Overload Assist Threshold (W)</label>
          <input id="ags-overw" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.ags.overload_assist_w} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-overd">Overload Dwell (s)</label>
          <input id="ags-overd" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.ags.overload_dwell_s} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-qs">Quiet Hours Start (0–23)</label>
          <input id="ags-qs" type="number" min="0" max="23" class="input mono" bind:value={draft.offgrid.ags.quiet_hours_start} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-qe">Quiet Hours End (0–23)</label>
          <input id="ags-qe" type="number" min="0" max="23" class="input mono" bind:value={draft.offgrid.ags.quiet_hours_end} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-warm">Warmup (s)</label>
          <input id="ags-warm" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.ags.warmup_seconds} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-cool">Cooldown (s)</label>
          <input id="ags-cool" type="number" min="0" max="3600" class="input mono" bind:value={draft.offgrid.ags.cooldown_seconds} oninput={markDirty} />
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.ags.exercise_enabled} onchange={markDirty} /> Exercise runs enabled
          </label>
        </div>
        <div class="field">
          <label for="ags-exd">Exercise Interval (days)</label>
          <input id="ags-exd" type="number" min="1" max="365" class="input mono" bind:value={draft.offgrid.ags.exercise_interval_days} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-exm">Exercise Duration (min)</label>
          <input id="ags-exm" type="number" min="1" max="1440" class="input mono" bind:value={draft.offgrid.ags.exercise_duration_min} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-kw">Generator Rated Power (kW)</label>
          <input id="ags-kw" type="number" step="0.5" min="0" max="500" class="input mono" bind:value={draft.offgrid.ags.rated_kw} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-fuelrate">Fuel Burn at Full Load (per hour)</label>
          <input id="ags-fuelrate" type="number" step="0.05" min="0" max="1000" class="input mono" bind:value={draft.offgrid.ags.fuel_rate_full_load_per_hr} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-fuelprice">Fuel Price (per unit)</label>
          <input id="ags-fuelprice" type="number" step="0.05" min="0" max="1000" class="input mono" bind:value={draft.offgrid.ags.fuel_price_per_unit} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-fuelunit">Fuel Unit</label>
          <input id="ags-fuelunit" class="input mono" bind:value={draft.offgrid.ags.fuel_unit} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-oil">Oil Change Interval (hours)</label>
          <input id="ags-oil" type="number" step="10" min="0" max="100000" class="input mono" bind:value={draft.offgrid.ags.oil_change_interval_hours} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-maxrun">Max Continuous Run (min) — hard safety cap</label>
          <input id="ags-maxrun" type="number" min="30" max="10080" class="input mono" bind:value={draft.offgrid.ags.max_run_minutes} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ags-minfuel">Min Fuel Cutoff (%) — blocks start below this</label>
          <input id="ags-minfuel" type="number" min="0" max="100" class="input mono" bind:value={draft.offgrid.ags.min_fuel_cutoff_pct} oninput={markDirty} />
          <div class="kpi-meta">Needs a real fuel-tank reading (Devices → Homestead Sensors) — a simulated level never blocks a start.</div>
        </div>
        <div class="field">
          <label for="ags-maxtemp">Max Temp Cutoff (°C) — forces cooldown above this</label>
          <input id="ags-maxtemp" type="number" min="-40" max="200" class="input mono" bind:value={draft.offgrid.ags.max_temp_cutoff_c} oninput={markDirty} />
        </div>
      </div>

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Generator', (d) => { cur.offgrid.ags = d.offgrid.ags; }); }} disabled={busy}>
          {dangerArmed === 'Generator' ? 'Confirm reset — draft only, Save applies' : 'Reset Generator to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'power'}
    <section class="panel" id="panel-loads">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Load Shedding &amp; Dump Loads</h2>
          <div class="panel-sub">
            SOC tiers and surplus dump loads — previously display-only with manual overrides. The
            water-heater inverter smart-load tier was removed upstream: no shipped profile defines
            that setting, so wire it to a Shelly/Tasmota tier instead.
          </div>
        </div>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Load shedding settings')} disabled={busy}>
          Save Load Shedding
        </button>
      </div>
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.offgrid.load_shedding.enabled} onchange={markDirty} /> Load shedding enabled
          </label>
        </div>
        <div class="field">
          <label for="ls-imb">Split-Phase Max Imbalance (W)</label>
          <input id="ls-imb" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.load_shedding.split_phase_max_imbalance_w} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="ls-leg">Leg Overload Warning (W)</label>
          <input id="ls-leg" type="number" step="100" min="0" max="100000" class="input mono" bind:value={draft.offgrid.load_shedding.leg_overload_w} oninput={markDirty} />
        </div>
      </div>

      <h3 class="panel-title" style="margin-bottom:8px;">Shed Tiers</h3>
      <div class="table-wrap" style="margin-bottom:10px;">
        <table>
          <thead>
            <tr><th>Priority</th><th>Name</th><th>Shed Below %</th><th>Restore Above %</th><th>Dwell (s)</th><th>Relay</th><th>Endpoint</th><th>Est. W</th><th></th></tr>
          </thead>
          <tbody class="mono" style="font-size:12.5px;">
            {#each draft.offgrid.load_shedding.tiers as tier, i}
              <tr>
                <td>{tier.priority}</td>
                <td>{tier.name}</td>
                <td>{tier.shed_below_soc_pct}%</td>
                <td>{tier.restore_above_soc_pct}%</td>
                <td>{tier.min_dwell_seconds}</td>
                <td>{tier.relay_kind}</td>
                <td>{tier.endpoint}</td>
                <td>{tier.estimated_watts}</td>
                <td style="white-space:nowrap;">
                  <button class="btn sm" onclick={() => (editingTier = { kind: 'tier', index: i, value: JSON.parse(JSON.stringify(tier)) })}>Edit</button>
                  <button
                    class="btn sm"
                    style="color:var(--danger);"
                    onclick={() => {
                      if (!draft) return;
                      draft.offgrid.load_shedding.tiers.splice(i, 1);
                      markDirty();
                    }}
                  >
                    Delete
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <button class="btn sm" style="margin-bottom:16px;" onclick={() => startAddTier('tier')}>+ Add Shed Tier</button>

      <h3 class="panel-title" style="margin-bottom:8px;">Surplus Dump Loads</h3>
      <div class="table-wrap" style="margin-bottom:10px;">
        <table>
          <thead>
            <tr><th>Name</th><th>Enable Above %</th><th>Disable Below %</th><th>Min Surplus (W)</th><th>Dwell (s)</th><th>Relay</th><th>Endpoint</th><th>Est. W</th><th></th></tr>
          </thead>
          <tbody class="mono" style="font-size:12.5px;">
            {#each draft.offgrid.load_shedding.dump_loads as dl, i}
              <tr>
                <td>{dl.name}</td>
                <td>{dl.enable_above_soc_pct}%</td>
                <td>{dl.disable_below_soc_pct}%</td>
                <td>{dl.min_surplus_w}</td>
                <td>{dl.min_dwell_seconds}</td>
                <td>{dl.relay_kind}</td>
                <td>{dl.endpoint}</td>
                <td>{dl.estimated_watts}</td>
                <td style="white-space:nowrap;">
                  <button class="btn sm" onclick={() => (editingTier = { kind: 'dump', index: i, value: JSON.parse(JSON.stringify(dl)) })}>Edit</button>
                  <button
                    class="btn sm"
                    style="color:var(--danger);"
                    onclick={() => {
                      if (!draft) return;
                      draft.offgrid.load_shedding.dump_loads.splice(i, 1);
                      markDirty();
                    }}
                  >
                    Delete
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <button class="btn sm" style="margin-bottom:14px;" onclick={() => startAddTier('dump')}>+ Add Dump Load</button>

      {#if editingTier}
        <div style="border-top:1px solid var(--border); padding-top:14px;">
          <h3 class="panel-title" style="margin-bottom:10px;">
            {editingTier.kind === 'tier' ? 'Shed Tier' : 'Dump Load'} · {editingTier.index >= 0 ? 'Edit' : 'Add'}
          </h3>
          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="lt-name">Name</label>
              <input id="lt-name" class="input" bind:value={editingTier.value.name} oninput={markDirty} />
            </div>
            {#if editingTier.kind === 'tier'}
              <div class="field">
                <label for="lt-pri">Priority (1 sheds first)</label>
                <input id="lt-pri" type="number" min="1" max="99" class="input mono" bind:value={editingTier.value.priority} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-shed">Shed Below SOC (%)</label>
                <input id="lt-shed" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.shed_below_soc_pct} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-restore">Restore Above SOC (%)</label>
                <input id="lt-restore" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.restore_above_soc_pct} oninput={markDirty} />
              </div>
            {:else}
              <div class="field">
                <label for="lt-enable">Enable Above SOC (%)</label>
                <input id="lt-enable" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.enable_above_soc_pct} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-disable">Disable Below SOC (%)</label>
                <input id="lt-disable" type="number" min="0" max="100" class="input mono" bind:value={editingTier.value.disable_below_soc_pct} oninput={markDirty} />
              </div>
              <div class="field">
                <label for="lt-surplus">Min Surplus (W)</label>
                <input id="lt-surplus" type="number" step="100" min="0" max="100000" class="input mono" bind:value={editingTier.value.min_surplus_w} oninput={markDirty} />
              </div>
            {/if}
            <div class="field">
              <label for="lt-dwell">Min Dwell (s)</label>
              <input id="lt-dwell" type="number" min="0" max="86400" class="input mono" bind:value={editingTier.value.min_dwell_seconds} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="lt-kind">Relay Kind</label>
              <select id="lt-kind" class="select" bind:value={editingTier.value.relay_kind} onchange={markDirty}>
                <option value="shelly_gen2">Shelly Gen2</option>
                <option value="tasmota">Tasmota</option>
                <option value="gpio">GPIO</option>
                <option value="inverter_smart_load">Inverter Smart Load (custom profiles only)</option>
              </select>
            </div>
            <div class="field">
              <label for="lt-ep">Relay Endpoint</label>
              <input id="lt-ep" class="input mono" placeholder="http://192.168.1.x" bind:value={editingTier.value.endpoint} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="lt-w">Estimated Watts</label>
              <input id="lt-w" type="number" step="50" min="0" max="100000" class="input mono" bind:value={editingTier.value.estimated_watts} oninput={markDirty} />
            </div>
          </div>
          <div style="display:flex; gap:8px;">
            <button class="btn sm primary" onclick={commitTier}>Stage Entry</button>
            <button class="btn sm" onclick={() => (editingTier = null)}>Cancel</button>
          </div>
        </div>
      {/if}

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Load shedding', (d) => { cur.offgrid.load_shedding = d.offgrid.load_shedding; }); }} disabled={busy}>
          {dangerArmed === 'Load shedding' ? 'Confirm reset — draft only, Save applies' : 'Reset Load shedding to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'power'}
    <section class="panel" id="panel-gridtied">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Grid-Tied</h2>
          <div class="panel-sub">
            Utility time-of-use rates (e.g. BC Hydro) live here, out of the off-grid flow —
            an off-grid site never needs this submenu.
          </div>
        </div>
        <button class="btn sm" onclick={() => (showGridTied = !showGridTied)}>
          {showGridTied ? 'Hide Grid-Tied Settings' : 'Grid-Tied Settings'}
        </button>
      </div>
      {#if showGridTied && config}
        <TariffEditor {config} {onConfigUpdated} />
      {/if}
    </section>
  {/if}

  {#if group === 'alerts'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Alert Channels</h2>
          <div class="panel-sub">
            Internet alert channels (ntfy, Gotify, Telegram, Discord, webhook). The old quick-test
            form never saved anything — channels here are real config: add one, test it, save it.
            Tokens are stored on the Pi and never shown back; leave the token blank to keep the
            stored one.
          </div>
        </div>
        <div style="display:flex; gap:8px; flex-wrap:wrap;">
          <button class="btn sm primary" onclick={startAddChannel} disabled={busy}>+ Add Channel</button>
          <button class="btn sm primary" onclick={() => saveAppSection('Alert channels')} disabled={busy}>
            Save Alert Channels
          </button>
        </div>
      </div>

      {#if draft.alert_channels.length === 0}
        <p class="kpi-meta" style="margin-bottom:12px;">No alert channels configured — nothing will notify you.</p>
      {:else}
        <div class="table-wrap" style="margin-bottom:12px;">
          <table>
            <thead>
              <tr><th>Name</th><th>Kind</th><th>Endpoint</th><th>Token</th><th>Enabled</th><th></th></tr>
            </thead>
            <tbody class="mono" style="font-size:12.5px;">
              {#each draft.alert_channels as c}
                <tr>
                  <td>{c.name}</td>
                  <td>{c.kind}</td>
                  <td>{c.endpoint}</td>
                  <td>{c.token_or_secret ? 'stored •••' : '—'}</td>
                  <td>{c.enabled ? 'Yes' : 'No'}</td>
                  <td style="white-space:nowrap;">
                    <button class="btn sm" onclick={() => startEditChannel(c)}>Edit</button>
                    <button class="btn sm" onclick={() => handleTestChannel(c)}>Test</button>
                    {#if confirmDeleteId === c.id}
                      <button
                        class="btn sm"
                        style="color:var(--danger);"
                        onclick={() => {
                          if (!draft) return;
                          draft.alert_channels = draft.alert_channels.filter((x) => x.id !== c.id);
                          confirmDeleteId = null;
                          markDirty();
                        }}
                      >
                        Confirm Delete?
                      </button>
                    {:else}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => (confirmDeleteId = c.id)}>
                        Delete
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#if channelTestStatus}
        <p class="kpi-meta mono" style="margin-bottom:12px;">{channelTestStatus}</p>
      {/if}

      {#if editingChannel}
        <div style="border-top:1px solid var(--border); padding-top:14px;">
          <h3 class="panel-title" style="margin-bottom:10px;">
            {channelIsNew ? 'Add Alert Channel' : `Edit Channel · ${editingChannel.name || editingChannel.id}`}
          </h3>
          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="ch-name">Name</label>
              <input id="ch-name" class="input" bind:value={editingChannel.name} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="ch-kind">Channel Type</label>
              <select id="ch-kind" class="select" bind:value={editingChannel.kind} onchange={markDirty}>
                <option value="ntfy">ntfy</option>
                <option value="gotify">Gotify</option>
                <option value="telegram">Telegram Bot</option>
                <option value="discord">Discord Webhook</option>
                <option value="webhook">Generic Webhook</option>
              </select>
            </div>
            <div class="field">
              <label for="ch-ep">Endpoint URL</label>
              <input id="ch-ep" class="input mono" bind:value={editingChannel.endpoint} oninput={markDirty} />
            </div>
            <div class="field">
              <label for="ch-tok">
                Token / Chat ID — {editingChannel.token_or_secret ? 'stored on the Pi' : 'none stored'}
              </label>
              <input
                id="ch-tok"
                type="password"
                class="input mono"
                placeholder="Leave blank to keep the stored token"
                bind:value={channelTokenInput}
                oninput={markDirty}
                disabled={channelTokenCleared}
              />
            </div>
          </div>
          <div style="display:flex; gap:16px; margin-bottom:12px; font-size:13px; flex-wrap:wrap; align-items:center;">
            <label><input type="checkbox" bind:checked={editingChannel.enabled} onchange={markDirty} /> Enabled</label>
            {#if channelTokenCleared}
              <button class="btn sm" onclick={() => (channelTokenCleared = false)}>Undo Clear Token</button>
            {:else}
              <button
                class="btn sm"
                style="color:var(--danger);"
                onclick={() => {
                  markDirty();
                  channelTokenCleared = true;
                  channelTokenInput = '';
                }}
                disabled={!editingChannel.token_or_secret}
              >
                Clear Stored Token
              </button>
            {/if}
          </div>
          <div style="display:flex; gap:8px;">
            <button class="btn sm primary" onclick={commitChannel}>Stage Channel</button>
            <button class="btn sm" onclick={() => handleTestChannel(editingChannel!)}>Test This Channel</button>
            <button class="btn sm" onclick={() => (editingChannel = null)}>Cancel</button>
          </div>
        </div>
      {/if}

      <div style="border-top:1px solid var(--border); padding-top:14px; margin-top:14px;">
        <h3 class="panel-title" style="margin-bottom:10px;">Zero-Internet Local Alerts (LoRa / SMS / Beacon)</h3>
        <div class="field-grid" style="margin-bottom:12px;">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.local_alerts.meshtastic_enabled} onchange={markDirty} /> Meshtastic / LoRa enabled
            </label>
          </div>
          <div class="field">
            <label for="la-mesh-ep">Meshtastic Endpoint</label>
            <input id="la-mesh-ep" class="input mono" bind:value={draft.offgrid.local_alerts.meshtastic_endpoint} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="la-mesh-ch">Meshtastic Channel</label>
            <input id="la-mesh-ch" type="number" min="0" max="255" class="input mono" bind:value={draft.offgrid.local_alerts.meshtastic_channel} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.local_alerts.sms_modem_enabled} onchange={markDirty} /> USB GSM SMS modem enabled
            </label>
          </div>
          <div class="field">
            <label for="la-sms-port">SMS Modem Port</label>
            <input id="la-sms-port" class="input mono" bind:value={draft.offgrid.local_alerts.sms_modem_port} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="la-sms-to">SMS Recipient (E.164)</label>
            <input id="la-sms-to" class="input mono" placeholder="+16041234567" bind:value={draft.offgrid.local_alerts.sms_recipient_e164} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.local_alerts.cabin_beacon_enabled} onchange={markDirty} /> Cabin beacon / buzzer enabled
            </label>
          </div>
          <div class="field">
            <label for="la-beacon-pin">Cabin Beacon GPIO Pin</label>
            <input id="la-beacon-pin" type="number" min="0" max="27" class="input mono" bind:value={draft.offgrid.local_alerts.cabin_beacon_gpio_pin} oninput={markDirty} />
          </div>
        </div>
        <p class="kpi-meta" style="margin-bottom:12px;">
          SMS and the cabin beacon only report delivery when the hardware actually sends — a
          dispatch that never reaches the modem is reported as undelivered, not as sent.
        </p>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Local alert settings')} disabled={busy}>
          Save Local Alert Settings
        </button>
      </div>
    </section>
  {/if}


  {#if group === 'connections'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">MQTT &amp; Home Assistant</h2>
          <div class="panel-sub">
            Broker connection, credentials, and discovery — previously only host, topic prefix, and
            three checkboxes were editable; port, username, and password were missing.
          </div>
        </div>
        <button class="btn sm primary" onclick={() => saveAppSection('MQTT settings')} disabled={busy}>
          Save MQTT Settings
        </button>
      </div>
      <div class="field-grid" style="margin-bottom:12px;">
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.mqtt.enabled} onchange={markDirty} /> MQTT enabled
          </label>
        </div>
        <div class="field">
          <label for="mq-host">Broker Host</label>
          <input id="mq-host" class="input mono" bind:value={draft.mqtt.host} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="mq-port">Broker Port</label>
          <input id="mq-port" type="number" min="1" max="65535" class="input mono" bind:value={draft.mqtt.port} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="mq-user">Username (optional)</label>
          <input id="mq-user" class="input mono" bind:value={draft.mqtt.username} oninput={markDirty} />
        </div>
        <div class="field">
          <label for="mq-pass">
            Password — {draft.mqtt.password ? 'stored on the Pi' : 'none stored'}
          </label>
          <input
            id="mq-pass"
            type="password"
            class="input mono"
            placeholder="Leave blank to keep the stored password"
            bind:value={mqttPasswordInput}
            oninput={markDirty}
            disabled={mqttPasswordCleared}
          />
        </div>
        <div class="field" style="display:flex; align-items:flex-end;">
          {#if mqttPasswordCleared}
            <button class="btn sm" onclick={() => (mqttPasswordCleared = false)}>Undo Clear</button>
          {:else}
            <button
              class="btn sm"
              style="color:var(--danger);"
              onclick={() => {
                markDirty();
                mqttPasswordCleared = true;
                mqttPasswordInput = '';
              }}
              disabled={!draft.mqtt.password}
            >
              Clear Stored Password
            </button>
          {/if}
        </div>
        <div class="field">
          <label for="mq-prefix">Topic Prefix</label>
          <input id="mq-prefix" class="input mono" bind:value={draft.mqtt.topic_prefix} oninput={markDirty} />
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.mqtt.ha_discovery} onchange={markDirty} /> Home Assistant discovery
          </label>
        </div>
        <div class="field">
          <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
            <input type="checkbox" bind:checked={draft.mqtt.allow_setting_writes} onchange={markDirty} /> Allow /set writes via MQTT
          </label>
          <div class="kpi-meta" style="margin-top:4px;">
            Still gated by read-only mode and the write-safety gates — MQTT cannot bypass them.
          </div>
        </div>
      </div>
      {#if mqttBridgeConf}
        <div>
          <div class="kpi-label" style="margin-bottom:6px;">Generated Mosquitto Bridge Config</div>
          <pre class="codebox">{mqttBridgeConf}</pre>
        </div>
      {/if}

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('MQTT', (d) => { cur.mqtt = { ...d.mqtt, password: cur.mqtt.password }; }); }} disabled={busy}>
          {dangerArmed === 'MQTT' ? 'Confirm reset — draft only, Save applies' : 'Reset MQTT to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'connections'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Ecosystem Plugins</h2>
          <div class="panel-sub">
            Spot tariffs, smart meter, and EV charging. Editing lives in the Ecosystem &amp; Pi tab
            (one editor per setting, so two drafts can never clobber each other) — this is the
            overview, including whether each API token is stored.
          </div>
        </div>
      </div>
      {#if draft.plugins}
        <div class="table-wrap">
          <table>
            <thead>
              <tr><th>Plugin</th><th>Enabled</th><th>Details</th><th>Token</th></tr>
            </thead>
            <tbody style="font-size:13px;">
              <tr>
                <td><strong>Spot Tariffs</strong></td>
                <td>{draft.plugins.spot_tariff.enabled ? 'Yes' : 'No'}</td>
                <td class="mono">{draft.plugins.spot_tariff.provider} · {draft.plugins.spot_tariff.zone} · {draft.plugins.spot_tariff.currency} · +{draft.plugins.spot_tariff.surcharge_per_kwh}/kWh</td>
                <td>{draft.plugins.spot_tariff.api_token ? 'stored •••' : '—'}</td>
              </tr>
              <tr>
                <td><strong>Smart Meter</strong></td>
                <td>{draft.plugins.smart_meter.enabled ? 'Yes' : 'No'}</td>
                <td class="mono">{draft.plugins.smart_meter.kind} · {draft.plugins.smart_meter.endpoint}</td>
                <td>{draft.plugins.smart_meter.api_token ? 'stored •••' : '—'}</td>
              </tr>
              <tr>
                <td><strong>EV Charger</strong></td>
                <td>{draft.plugins.ev_charger.enabled ? 'Yes' : 'No'}</td>
                <td class="mono">
                  {draft.plugins.ev_charger.kind} · {draft.plugins.ev_charger.endpoint} ·
                  {draft.plugins.ev_charger.min_charge_amps}–{draft.plugins.ev_charger.max_charge_amps} A @
                  {draft.plugins.ev_charger.line_voltage_v} V · min SOC {draft.plugins.ev_charger.min_battery_soc_pct}% ·
                  {draft.plugins.ev_charger.excess_solar_mode ? 'excess-solar' : 'manual'} · buffer {draft.plugins.ev_charger.export_buffer_w} W
                </td>
                <td>—</td>
              </tr>
            </tbody>
          </table>
        </div>
        <p class="kpi-meta" style="margin-top:12px;">
          Tokens are never shown back and never sent as blank over a stored value — the Ecosystem
          editor and the server both preserve them.
        </p>
        <div class="settings-link-rows">
          <button class="settings-link-row" onclick={() => onShowView?.('settings', 'ecosystem')}>
            <span>Edit plugin tokens &amp; HDMI apply</span><span class="kpi-meta">Ecosystem &amp; Pi ›</span>
          </button>
        </div>
      {:else}
        <p class="kpi-meta">No plugin configuration on this daemon yet.</p>
      {/if}
    </section>
  {/if}

  {#if group === 'connections'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Remote Access</h2>
          <div class="panel-sub">
            Tailscale remote access and site members live in Remote &amp; Sites —
            paired-device credentials are under Security.
          </div>
        </div>
      </div>
      <div class="settings-link-rows">
        <button class="settings-link-row" onclick={() => onShowView?.('settings', 'remote')}>
          <span>Tailscale &amp; site members</span><span class="kpi-meta">Remote &amp; Sites ›</span>
        </button>
        <button class="settings-link-row" onclick={() => selectGroup('security')}>
          <span>Paired-device credentials</span><span class="kpi-meta">Security ›</span>
        </button>
      </div>
    </section>
  {/if}

  {#if group === 'system'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Updates &amp; Backup</h2>
          <div class="panel-sub">
            Signed OTA channel, watchdog, SoftAP/BLE onboarding, and the signing-key rotation that
            used to have no GUI path at all.
          </div>
        </div>
        <button class="btn sm primary" onclick={() => saveAppSection('OTA & appliance settings')} disabled={busy}>
          Save OTA &amp; Appliance Settings
        </button>
      </div>
      {#if sysStatus}
        <div class="kpi-meta mono" style="margin-bottom:12px;">
          Active: <strong>v{sysStatus.ota.active_version}</strong>
          {#if sysStatus.ota.previous_version} · Previous: v{sysStatus.ota.previous_version}{/if}
          · Watchdog: {sysStatus.ota.watchdog_seconds}s · {sysStatus.ota.last_event}
          {#if sysStatus.ota.installed_versions.length > 0}
            · Installed: {sysStatus.ota.installed_versions.join(', ')}
          {/if}
        </div>
      {/if}
      {#if draft.appliance}
        <div class="field-grid" style="margin-bottom:12px;">
          <div class="field">
            <label for="ota-channel">OTA Channel</label>
            <input id="ota-channel" class="input mono" bind:value={draft.appliance.ota_channel} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="ota-manifest">OTA Manifest URL</label>
            <input id="ota-manifest" class="input mono" bind:value={draft.appliance.ota_manifest_url} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="ota-wd">OTA Watchdog (s, server clamps 15–600)</label>
            <input id="ota-wd" type="number" min="15" max="600" class="input mono" bind:value={draft.appliance.ota_watchdog_seconds} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="ota-hdmi">HDMI Mode (stored; apply live from Ecosystem &amp; Pi)</label>
            <select id="ota-hdmi" class="select" bind:value={draft.appliance.hdmi_mode} onchange={markDirty}>
              <option value="disabled">Disabled (headless)</option>
              <option value="console">TTY Console</option>
              <option value="kiosk">Touchscreen Kiosk</option>
            </select>
          </div>
          <div class="field">
            <label for="ota-softap">SoftAP SSID Prefix</label>
            <input id="ota-softap" class="input mono" bind:value={draft.appliance.softap_ssid_prefix} oninput={markDirty} />
          </div>
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.appliance.ble_onboarding_enabled} onchange={markDirty} /> BLE onboarding enabled
            </label>
          </div>
        </div>
        <div class="danger-zone">
          <h3 class="panel-title" style="margin-bottom:8px;">Danger zone — OTA Signing Key</h3>
          <p class="kpi-meta" style="margin-bottom:10px;">
            Current key fingerprint:
            <strong class="mono">
              {draft.appliance.ota_mldsa87_public_key_hex
                ? `${draft.appliance.ota_mldsa87_public_key_hex.slice(0, 8)}…`
                : 'not set — OTA apply will fail closed until a key is set'}
            </strong>
            · The key itself is never displayed. Rotating it means future releases must be signed
            with the new key; releases signed with the old key will be rejected.
          </p>
          <div style="display:flex; gap:8px; flex-wrap:wrap; align-items:flex-end;">
            <div class="field" style="flex:1; min-width:260px;">
              <label for="ota-newkey">New Public Key (5,184 hex chars — ML-DSA-87)</label>
              <input
                id="ota-newkey"
                class="input mono"
                placeholder="ab12… (5,184 hex characters)"
                bind:value={otaKeyInput}
                oninput={() => (otaKeyArmed = false)}
              />
            </div>
            {#if otaKeyArmed}
              <div class="field" style="min-width:180px;">
                <label for="ota-confirm-pw">Admin Password</label>
                <input
                  id="ota-confirm-pw"
                  type="password"
                  class="input"
                  placeholder="Current password"
                  bind:value={otaKeyPassword}
                />
              </div>
              {#if totpEnabled}
                <div class="field" style="width:130px;">
                  <label for="ota-confirm-totp">2FA Code</label>
                  <input
                    id="ota-confirm-totp"
                    class="input mono"
                    placeholder="6 digits"
                    inputmode="numeric"
                    maxlength="6"
                    bind:value={otaKeyTotp}
                  />
                </div>
              {/if}
              <button
                class="btn sm primary"
                style="border-color:var(--danger); color:var(--danger);"
                onclick={handleRotateOtaKey}
                disabled={busy || otaKeyInput.trim().length !== 5184 || !otaKeyPassword.trim()}
              >
                Confirm Rotation — Old Key Stops Working
              </button>
              <button
                class="btn sm"
                onclick={() => {
                  otaKeyArmed = false;
                  otaKeyPassword = '';
                  otaKeyTotp = '';
                }}>Cancel</button
              >
            {:else}
              <button
                class="btn sm primary"
                onclick={handleRotateOtaKey}
                disabled={busy || otaKeyInput.trim().length !== 5184}
              >
                Rotate OTA Key…
              </button>
            {/if}
          </div>
        </div>
        <div style="display:flex; gap:8px; flex-wrap:wrap;">
          <button class="btn sm" onclick={handleCheckUpdates} disabled={busy || otaCheckBusy}>
            {otaCheckBusy ? 'Checking…' : 'Check for updates'}
          </button>
          {#if otaCheck?.update_available && otaCheck.signature_verified}
            <button class="btn sm primary" onclick={handleApplyUpdate} disabled={busy}>
              Apply update to v{otaCheck.latest_version}
            </button>
          {/if}
          <button class="btn sm" onclick={handleOtaRollback} disabled={busy || !sysStatus?.ota.previous_version}>
            Restore Previous Version
          </button>
          <button class="btn sm" onclick={refreshSysStatus} disabled={busy}>Refresh OTA Status</button>
        </div>
        {#if otaCheck}
          <p class="kpi-meta" style="margin-top:12px;">
            {#if otaCheck.update_available}
              v{otaCheck.latest_version} ({otaCheck.channel}
              {#if otaCheck.released_at}· released {new Date(otaCheck.released_at).toLocaleDateString()}{/if})
              is available — current version is v{otaCheck.current_version}.
              {#if otaCheck.release_notes}<br />{otaCheck.release_notes}{/if}
            {:else}
              Up to date — v{otaCheck.current_version} is the latest {otaCheck.channel} release.
            {/if}
            {#if !otaCheck.key_configured}
              <br />No OTA signing key is configured — apply will fail until a key is set below.
            {:else if !otaCheck.signature_verified}
              <br />The manifest signature did not verify — apply is refused.
            {/if}
          </p>
        {/if}
        <p class="kpi-meta" style="margin-top:12px;">
          Checking asks the daemon for the signed release manifest; applying installs
          that manifest's release into a new slot and restarts into it. Backup and
          update are separate actions — check the Controls view for the backup download.
        </p>
      {:else}
        <p class="kpi-meta">No appliance configuration on this daemon yet.</p>
      {/if}
    </section>
  {/if}

  {#if group === 'system'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Offline Backup Schedule</h2>
          <div class="panel-sub">Scheduled offline backups — with updates, under System.</div>
        </div>
        <button class="btn sm primary" onclick={() => saveOffGridSection('Backup schedule settings')} disabled={busy}>
          Save
        </button>
      </div>
      <div style="border-top:1px solid var(--border); padding-top:14px;">
        <div class="field-grid">
          <div class="field">
            <label style="display:flex; align-items:center; gap:8px; font-size:13px;">
              <input type="checkbox" bind:checked={draft.offgrid.backup.enabled} onchange={markDirty} /> Scheduled backups enabled
            </label>
          </div>
          <div class="field">
            <label for="bk-dir">Backup Target Dir (blank = data dir)</label>
            <input id="bk-dir" class="input mono" placeholder="/mnt/usb-backup" bind:value={draft.offgrid.backup.target_dir} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="bk-keep">Keep Last (backups)</label>
            <input id="bk-keep" type="number" min="1" max="1000" class="input mono" bind:value={draft.offgrid.backup.keep_last} oninput={markDirty} />
          </div>
          <div class="field">
            <label for="bk-int">Interval (hours)</label>
            <input id="bk-int" type="number" min="1" max="8760" class="input mono" bind:value={draft.offgrid.backup.interval_hours} oninput={markDirty} />
          </div>
        </div>
        <p class="kpi-meta">Run / verify / restore a backup now from the Off-Grid tab.</p>
      </div>

      <div class="danger-zone">
        <button class="btn sm" style="color:var(--danger);" onclick={() => { const cur = draft; if (cur) void resetPanel('Backup schedule', (d) => { cur.offgrid.backup = d.offgrid.backup; }); }} disabled={busy}>
          {dangerArmed === 'Backup schedule' ? 'Confirm reset — draft only, Save applies' : 'Reset Backup schedule to defaults…'}
        </button>
      </div>
</section>
  {/if}

  {#if group === 'devices'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Hardware Profiles</h2>
          <div class="panel-sub">
            The declarative YAML register maps the daemon polls. Every shipped map is unverified
            until bench-tested against real hardware — the UI says so on every row, and writes to
            unverified maps stay blocked unless explicitly allowed in Write Safety.
          </div>
        </div>
        <button class="btn sm" onclick={refreshCustomProfiles} disabled={busy}>Refresh Custom Profiles</button>
      </div>
      <div class="table-wrap" style="margin-bottom:14px;">
        <table>
          <thead>
            <tr><th>Profile ID</th><th>Vendor / Model</th><th>Kind</th><th>Map</th><th>Metrics / Settings</th><th>Source</th></tr>
          </thead>
          <tbody style="font-size:12.5px;">
            {#each profiles as prof}
              <tr>
                <td class="mono">{prof.id}</td>
                <td>{prof.vendor} {prof.model}</td>
                <td class="mono">{prof.kind}</td>
                <td>
                  {#if prof.register_map_verified}
                    <span class="badge active">VERIFIED</span>
                  {:else}
                    <span class="badge muted" title="Register addresses not bench-verified">UNVERIFIED</span>
                  {/if}
                </td>
                <td class="mono">{prof.metrics?.length ?? 0} / {prof.settings?.length ?? 0}</td>
                <td style="font-size:12px; color:var(--text-muted);">
                  {prof.source_reference || prof.wiring_notes || '—'}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <h3 class="panel-title" style="margin-bottom:8px;">Custom Profiles (Profile Studio)</h3>
      {#if !customProfilesLoaded}
        <p class="kpi-meta">Loading custom profiles…</p>
      {:else if customProfiles.length === 0}
        <p class="kpi-meta" style="margin-bottom:12px;">
          No custom profiles saved yet. Write one in the Profile Studio on the Off-Grid tab — it
          lands in <code class="mono">/data/profiles/</code> and takes effect after a daemon restart.
        </p>
      {:else}
        <div class="table-wrap" style="margin-bottom:12px;">
          <table>
            <thead>
              <tr><th>ID</th><th>Vendor / Model</th><th>Kind</th><th>Path</th><th></th></tr>
            </thead>
            <tbody class="mono" style="font-size:12.5px;">
              {#each customProfiles as cp}
                <tr>
                  <td>{cp.id}</td>
                  <td>{cp.vendor} {cp.model}</td>
                  <td>{cp.kind}</td>
                  <td style="font-size:11.5px;">{cp.path}</td>
                  <td style="white-space:nowrap;">
                    {#if cp.error}
                      <span class="badge dry" title={cp.error}>INVALID</span>
                    {/if}
                    {#if confirmCustomDelete === cp.id}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => handleDeleteCustomProfile(cp.id)}>
                        Confirm Delete?
                      </button>
                    {:else}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => (confirmCustomDelete = cp.id)}>
                        Delete
                      </button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        <p class="kpi-meta">
          Deleting a custom profile removes the file; the running daemon keeps using it until
          restart. Custom profiles can never be marked verified — the server refuses that.
        </p>
      {/if}
    </section>
  {/if}

  {#if group === 'display'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Appearance</h2>
          <div class="panel-sub">
            Display theme for the 10-inch touchscreen. The choice is saved on this device and
            applied before first paint, so the app never flashes back to the wrong theme.
          </div>
        </div>
      </div>
      <div style="display:flex; gap:12px; align-items:center; flex-wrap:wrap;">
        <ThemePicker {theme} onSelect={onThemeSelect} />
        <span class="kpi-meta">Current theme: <strong>{theme.name}</strong> — {theme.description}</span>
      </div>
      <p class="kpi-meta" style="margin-top:12px;">
        Tap targets are 44px minimum (48px on coarse pointers) and nothing depends on hover, so
        every control works with a fingertip.
      </p>
    </section>
  {/if}

  {#if group === 'display'}
    <div class="pagehead" style="margin-bottom:14px;">
      <div>
        <h1 style="font-size:18px; margin:0;">Voice</h1>
        <p style="margin:3px 0 0;">
          Offline only — no cloud provider, no API key. Voice lives in the
          title bar on every page: the mic button talks to the Pi
          (push-to-talk), and the bar shows whether the Pi's always-on
          "hey Jarvis" listener is running. The browser itself never
          wake-word listens; that is the Pi-side
          <span class="mono">opensolarpi-voice listen</span> process.
        </p>
      </div>
    </div>
    <p class="kpi-meta" style="margin-bottom:12px;">
      Voice itself (wake word, microphone, speaker, Piper voice) is
      configured on the Pi in <span class="mono">voice.toml</span>.
      Typed questions in the title bar need a daemon text route — the
      turn endpoint only accepts audio today.
    </p>
  {/if}

  {#if group === 'security'}
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Paired Devices — Owner Credentials</h2>
          <div class="panel-sub">
            No password is needed day to day: each paired phone holds a
            device token that <em>is</em> the owner credential (stored on
            the Pi only as a SHA-512 hash). Revoke a lost phone here;
            re-pair from the QR in Remote settings — physical access to
            the Pi is the recovery path.
          </div>
        </div>
      </div>
      {#if pairedDevices === null}
        <p class="kpi-meta">Loading paired devices…</p>
      {:else if pairedDevices.length === 0}
        <p class="kpi-meta">No paired devices yet — scan the first-run QR to pair your phone.</p>
      {:else}
        <div style="display:grid; gap:8px; margin-bottom:14px;">
          {#each pairedDevices as d}
            <div style="display:flex; gap:10px; align-items:center; flex-wrap:wrap;">
              <strong>{d.name}</strong>
              <span class="kpi-meta mono">credential v{d.credential_version} · {d.hash_alg}</span>
              <span class="kpi-meta">paired {fmtTs(d.created_at)} · last used {fmtTs(d.last_used_at)}</span>
              <button class="btn sm" onclick={() => handleRevokePairedDevice(d.id, d.name)} disabled={busy}>
                Revoke
              </button>
            </div>
          {/each}
        </div>
      {/if}
      <h3 style="margin:0 0 8px; font-size:14px;">Optional Admin Password (fallback)</h3>
      <p class="kpi-meta" style="margin-bottom:10px;">
        {#if passwordConfigured}
          A fallback password is set. Replace it below; paired devices are unaffected.
        {:else}
          No fallback password is set — paired devices are the only credential.
          Setting one is optional and never required at first boot.
        {/if}
      </p>
      <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
        <div class="field" style="flex:1; min-width:200px;">
          <label for="fallback-pw">Admin password (min 8 chars)</label>
          <input id="fallback-pw" class="input" type="password" placeholder="••••••••••••" bind:value={fallbackPassword} />
        </div>
        <div class="field" style="flex:1; min-width:200px;">
          <label for="fallback-pw2">Confirm password</label>
          <input id="fallback-pw2" class="input" type="password" placeholder="••••••••••••" bind:value={fallbackPasswordConfirm} />
        </div>
        <button class="btn" onclick={handleSetFallbackPassword} disabled={busy || !fallbackPassword}>
          {passwordConfigured ? 'Replace Password' : 'Set Optional Password'}
        </button>
      </div>
      {#if securityMsg}
        <p class="kpi-meta" style="margin-top:10px; margin-bottom:0;">{securityMsg}</p>
      {/if}
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Google Sign-In</h2>
          <div class="panel-sub">
            Optional online sign-in with your Google account (the Gmail
            address is the username; offline, the local password still
            works). Create an OAuth <em>Web application</em> client in
            Google Cloud Console, register each redirect URI below there,
            then enter the client ID and secret here. The secret is stored
            encrypted on this device and is never shown again.
            <span class="mono">OPENSOLAR_GOOGLE_*</span> environment
            variables still work as a fallback when nothing is saved here.
          </div>
        </div>
      </div>
      {#if googleConfig === null}
        <p class="kpi-meta">Loading Google sign-in config…</p>
      {:else}
        <p class="kpi-meta" style="margin-bottom:10px;">
          {#if googleConfig.configured && googleConfig.source === 'stored'}
            Google sign-in is <strong style="color:var(--battery);">configured</strong>
            from Settings — the sign-in button is shown.
          {:else if googleConfig.configured}
            Google sign-in is <strong style="color:var(--battery);">configured</strong>
            via environment variables. Saving here takes precedence.
          {:else}
            Google sign-in is <strong>not configured</strong> — the sign-in
            button stays hidden until you save a client below.
          {/if}
        </p>
        <div style="display:grid; gap:10px;">
          <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
            <div class="field" style="flex:1; min-width:220px;">
              <label for="google-client-id">Google client ID</label>
              <input
                id="google-client-id"
                class="input mono"
                type="text"
                autocomplete="off"
                placeholder="…apps.googleusercontent.com"
                bind:value={googleClientId}
              />
            </div>
            <div class="field" style="flex:1; min-width:220px;">
              <label for="google-client-secret">Google client secret</label>
              <input
                id="google-client-secret"
                class="input"
                type="password"
                autocomplete="new-password"
                placeholder={googleConfig.source === 'stored' && googleConfig.client_secret_configured
                  ? 'Saved — leave blank to keep it'
                  : '••••••••••••'}
                bind:value={googleClientSecret}
              />
            </div>
            <div class="field" style="flex:1; min-width:220px;">
              <label for="google-allowed-email">Allowed Gmail (optional)</label>
              <input
                id="google-allowed-email"
                class="input"
                type="email"
                autocomplete="off"
                placeholder="you@gmail.com"
                bind:value={googleAllowedEmail}
              />
            </div>
          </div>
          <div class="field">
            <label for="google-redirect-uris">
              Redirect URIs — one per line (tailnet, localhost, LAN…)
            </label>
            <textarea
              id="google-redirect-uris"
              class="input mono"
              rows="3"
              style="width:100%; resize:vertical; box-sizing:border-box;"
              placeholder="https://your-pi.your-tailnet.ts.net/api/v1/auth/google/callback"
              bind:value={googleRedirectUris}
            ></textarea>
          </div>
          <p class="kpi-meta" style="margin:0;">
            Sign-in uses the URI matching the address you open this UI at,
            so add one per address (each must also be registered in Google
            Cloud Console). This address:
            <span class="mono">{currentGoogleRedirectUri()}</span>
          </p>
          <div style="display:flex; gap:8px; flex-wrap:wrap;">
            <button class="btn" onclick={handleSaveGoogleConfig} disabled={busy || !googleClientId.trim()}>
              Save Google Sign-In
            </button>
            <button class="btn" onclick={addCurrentGoogleRedirectUri} disabled={busy}>
              Add This Address
            </button>
            {#if googleConfig.source === 'stored'}
              <button class="btn" onclick={handleDeleteGoogleConfig} disabled={busy}>
                Remove Saved Config
              </button>
            {/if}
          </div>
          {#if googleMsg}
            <p class="kpi-meta" style="margin:0;">{googleMsg}</p>
          {/if}
        </div>
      {/if}
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Security &amp; Two-Factor Sign-In</h2>
          <div class="panel-sub">
            Two-factor applies to the optional admin password. Add an authenticator app
            (Google Authenticator or any TOTP app) as a second factor: sign-in then
            needs the password plus a 6-digit code. Read-only data stays public —
            only writes and settings need a sign-in.
          </div>
        </div>
      </div>
      {#if totpEnabled === null}
        <p class="kpi-meta">Loading two-factor status…</p>
      {:else if totpEnabled}
        <p class="kpi-meta" style="margin-bottom:10px;">
          Two-factor sign-in is <strong style="color:var(--battery);">on</strong> for the
          Edge admin. Every sign-in needs a code from your authenticator app.
        </p>
        <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap; margin-bottom:18px;">
          <div class="field" style="flex:1; min-width:220px;">
            <label for="totp-disable-pw">Admin password (to turn 2FA off)</label>
            <input
              id="totp-disable-pw"
              class="input"
              type="password"
              placeholder="••••••••••••"
              bind:value={totpDisablePassword}
            />
          </div>
          <button
            class="btn"
            onclick={handleTotpDisable}
            disabled={busy || !totpDisablePassword}
          >
            Disable Two-Factor Sign-In
          </button>
        </div>

        <h3 style="margin:0 0 8px; font-size:14px;">Recovery Codes</h3>
        <p class="kpi-meta" style="margin-bottom:10px;">
          If the authenticator app is lost, a recovery code signs in instead of
          a 6-digit code — each works once, then it is spent. Keep at least one
          unused code somewhere safe.
          {#if recoveryCodes !== null}
            <strong>{recoveryRemaining} of {recoveryCodes.length} unused.</strong>
          {/if}
        </p>
        {#if recoveryNewCodes}
          <div
            style="border:1px solid var(--danger); border-radius:8px; padding:12px; margin-bottom:10px;"
          >
            <div style="font-weight:600; margin-bottom:6px;">Your new recovery codes — shown once</div>
            <div class="mono" style="display:grid; grid-template-columns:1fr 1fr; gap:4px 16px; margin-bottom:10px;">
              {#each recoveryNewCodes as rc}
                <div>{rc}</div>
              {/each}
            </div>
            <div style="display:flex; gap:8px; flex-wrap:wrap;">
              <button class="btn sm" onclick={copyFreshRecoveryCodes}>
                {recoveryCopied ? 'Copied ✓' : 'Copy All Codes'}
              </button>
              <button class="btn sm" onclick={() => (recoveryNewCodes = null)}>
                I've Saved Them
              </button>
            </div>
          </div>
        {/if}
        {#if recoveryCodes !== null && recoveryCodes.length > 0}
          <div class="mono" style="display:grid; gap:4px; margin-bottom:10px;">
            {#each recoveryCodes as rc}
              <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
                <span>••••-••••-{rc.suffix}</span>
                <span style="color:{rc.used_at ? 'var(--danger)' : 'var(--battery)'};">
                  {rc.used_at ? 'used' : 'unused'}
                </span>
                {#if !rc.used_at}
                  <button
                    class="btn sm"
                    onclick={() => handleRevokeRecoveryCode(rc.id)}
                    disabled={busy || !recoveryPassword}
                    title="Revoke this code (needs the admin password below)"
                  >
                    Revoke
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        {:else if recoveryCodes !== null}
          <p class="kpi-meta" style="margin-bottom:10px;">
            No recovery codes — generate a set below, or a lost authenticator app
            locks the admin out.
          </p>
        {/if}
        <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
          <div class="field" style="flex:1; min-width:220px;">
            <label for="recovery-pw">Admin password (for recovery-code actions)</label>
            <input
              id="recovery-pw"
              class="input"
              type="password"
              placeholder="••••••••••••"
              bind:value={recoveryPassword}
            />
          </div>
          <button
            class="btn"
            onclick={handleRegenerateRecoveryCodes}
            disabled={busy || !recoveryPassword}
          >
            Generate Fresh Codes
          </button>
          <button
            class="btn"
            onclick={handleRevokeAllRecoveryCodes}
            disabled={busy || !recoveryPassword || recoveryRemaining === 0}
          >
            Revoke All Codes
          </button>
        </div>
        {#if recoveryMsg}
          <p class="kpi-meta mono" style="margin-top:10px; margin-bottom:0;">{recoveryMsg}</p>
        {/if}
      {:else}
        <p class="kpi-meta" style="margin-bottom:10px;">
          Two-factor sign-in is <strong>off</strong>. Set it up below — it only turns
          on after you scan the code and enter a correct 6-digit code.
        </p>
        {#key totpKey}
          <TotpSetup
            setup={setupEdgeTotp}
            enable={enableEdgeTotp}
            onEnabled={handleTotpEnabled}
          />
        {/key}
      {/if}
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Device Passwords</h2>
          <div class="panel-sub">
            The image ships with well-known passwords — the OS user
            <span class="mono">opensolar</span> / <span class="mono">opensolar</span>
            and the setup hotspot <span class="mono">opensolarpi</span>. Change
            them here instead of opening a terminal. Both ask for the current
            admin password first, like OTA key rotation.
          </div>
        </div>
      </div>
      <div style="display:grid; gap:18px;">
        <div>
          <h3 style="margin:0 0 8px; font-size:14px;">OS user password</h3>
          <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
            <div class="field" style="flex:1; min-width:180px;">
              <label for="os-current-pw">Current admin password</label>
              <input
                id="os-current-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={osCurrentPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="os-new-pw">New OS password (min 8 chars)</label>
              <input
                id="os-new-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={osNewPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="os-new-pw2">Confirm new OS password</label>
              <input
                id="os-new-pw2"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={osNewPw2}
              />
            </div>
            <button
              class="btn"
              onclick={handleOsPasswordChange}
              disabled={busy || !osCurrentPw || !osNewPw}
            >
              Change OS Password
            </button>
          </div>
          {#if osPwMsg}<p class="kpi-meta" style="margin-top:8px;">{osPwMsg}</p>{/if}
          <p class="kpi-meta">
            Runs through a root-owned helper that can only change the
            <span class="mono">opensolar</span> account. On installs without
            that helper the change is refused with an explanation — use
            <span class="mono">passwd</span> over SSH there.
          </p>
        </div>
        <div>
          <h3 style="margin:0 0 8px; font-size:14px;">Setup hotspot password</h3>
          <div style="display:flex; gap:8px; align-items:flex-end; flex-wrap:wrap;">
            <div class="field" style="flex:1; min-width:180px;">
              <label for="hotspot-current-pw">Current admin password</label>
              <input
                id="hotspot-current-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={hotspotCurrentPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="hotspot-new-pw">New hotspot password (8–63 chars)</label>
              <input
                id="hotspot-new-pw"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={hotspotNewPw}
              />
            </div>
            <div class="field" style="flex:1; min-width:180px;">
              <label for="hotspot-new-pw2">Confirm new hotspot password</label>
              <input
                id="hotspot-new-pw2"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={hotspotNewPw2}
              />
            </div>
            <button
              class="btn"
              onclick={handleHotspotPasswordChange}
              disabled={busy || !hotspotCurrentPw || !hotspotNewPw}
            >
              Change Hotspot Password
            </button>
          </div>
          {#if hotspotPwMsg}<p class="kpi-meta" style="margin-top:8px;">{hotspotPwMsg}</p>{/if}
          <p class="kpi-meta">
            Applies live to the setup hotspot when it is running; otherwise
            it takes effect the next time the hotspot starts.
          </p>
        </div>
      </div>
    </section>
  {/if}
    </div>
  </div>
{/if}
