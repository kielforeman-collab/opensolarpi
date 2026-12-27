<script lang="ts">
  // App shell AuthPanel — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import {
    type ActiveConnectionInfo,
    type EdgeAuthStatus
  } from '../types';
  import {
    enableEdgeTotp,
    setupEdgeTotp
  } from '../api';
  let {
    TotpSetup = $bindable(),
    activeConn = $bindable(),
    authBusy = $bindable(),
    authEmail = $bindable(),
    authError = $bindable(),
    authPassword = $bindable(),
    authPasswordConfirm = $bindable(),
    authTotpCode = $bindable(),
    edgeAuth = $bindable(),
    handleEdgeAuthSubmit,
    handleFirstBootTotpDone,
    recoveryNotice = $bindable(),
    showAuthPanel = $bindable(),
    showFirstBootTotp = $bindable(),
    showSetLocalPassword = $bindable(),
  }: {
    TotpSetup: any;
    activeConn: ActiveConnectionInfo;
    authBusy: boolean;
    authEmail: string;
    authError: string | null;
    authPassword: string;
    authPasswordConfirm: string;
    authTotpCode: string;
    edgeAuth: EdgeAuthStatus | null;
    handleEdgeAuthSubmit: () => Promise<void>;
    handleFirstBootTotpDone: (freshToken?: string) => void;
    recoveryNotice: string | null;
    showAuthPanel: boolean;
    showFirstBootTotp: boolean;
    showSetLocalPassword: boolean;
  } = $props();
</script>

      {#if activeConn.transport === 'lan' && edgeAuth && ((!edgeAuth.authenticated && showAuthPanel) || showSetLocalPassword)}
        <section class="panel" style="margin-bottom:6px; border-color:var(--solar);">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">
                {showSetLocalPassword ? 'Set Your Local Password' : edgeAuth.setup_required ? 'Pair Your Phone — Sign In With Google — or Set an Optional Password' : 'Sign In'}
              </h2>
              <div class="panel-sub">
                {#if showSetLocalPassword}
                  You're signed in with Google{edgeAuth.owner_email ? ` as ${edgeAuth.owner_email}` : ''}.
                  Set a local password for offline sign-in — your Gmail address plus this
                  password works when the Pi has no internet. It is not your Google password;
                  it is stored hashed on this device only.
                {:else if edgeAuth.setup_required}
                  No password needed: scan the QR on the Pi's first-run screen with your phone and it pairs automatically — the phone becomes the owner credential. Setting a password below is only an optional fallback.
                  {#if !edgeAuth.local_setup_available}
                    <span style="color:var(--danger);">Setup from this device isn't available right now — open this page from a device on your home network within 24 hours of first boot.</span>
                  {/if}
                {:else}
                  Sign in with Google when online, or offline with your Gmail address and
                  local password. A paired phone also works — scan the re-pair QR in
                  Settings → Remote on a paired device.
                {/if}
              </div>
            </div>
            <button class="btn sm" onclick={() => { showAuthPanel = false; showFirstBootTotp = false; showSetLocalPassword = false; }}>Close</button>
          </div>
          <div style="display:flex; gap:10px; flex-wrap:wrap; align-items:flex-end;">
            {#if showFirstBootTotp}
              <div style="flex:1; min-width:280px;">
                <p class="kpi-meta" style="margin-bottom:10px;">
                  Admin password created and you're signed in. Want a second factor?
                  This is optional — you can skip it and turn it on later in
                  Settings → Security.
                </p>
                {#if TotpSetup}<TotpSetup
                  setup={setupEdgeTotp}
                  enable={enableEdgeTotp}
                  onEnabled={handleFirstBootTotpDone}
                />{/if}
                <button class="btn" onclick={() => handleFirstBootTotpDone()}>
                  Skip — I'll Set This Up Later
                </button>
              </div>
            {:else}
              {#if !showSetLocalPassword && edgeAuth.google_sign_in_available}
                <a class="btn primary" href="/api/v1/auth/google/start" style="text-decoration:none;">
                  Sign in with Google
                </a>
              {/if}
              {#if !showSetLocalPassword && (edgeAuth.local_login_available || edgeAuth.google_sign_in_available)}
                <div class="field" style="flex:1; min-width:220px;">
                  <label for="edge-admin-email">Gmail Address (offline local sign-in)</label>
                  <input
                    id="edge-admin-email"
                    class="input"
                    type="email"
                    autocomplete="username"
                    placeholder="you@gmail.com"
                    bind:value={authEmail}
                    onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
                  />
                </div>
              {/if}
              <div class="field" style="flex:1; min-width:220px;">
                <label for="edge-admin-pw">
                  {showSetLocalPassword ? 'Local Password (min 8 chars)' : edgeAuth.setup_required ? 'Optional Admin Password (min 8 chars)' : 'Local / Admin Password'}
                </label>
                <input
                  id="edge-admin-pw"
                  class="input"
                  type="password"
                  placeholder="••••••••••••"
                  bind:value={authPassword}
                  onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
                />
              </div>
              {#if edgeAuth.setup_required || showSetLocalPassword}
                <div class="field" style="flex:1; min-width:220px;">
                  <label for="edge-admin-pw2">Confirm Password</label>
                  <input
                    id="edge-admin-pw2"
                    class="input"
                    type="password"
                    placeholder="••••••••••••"
                    bind:value={authPasswordConfirm}
                    onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
                  />
                </div>
              {:else}
                <div class="field" style="flex:1; min-width:180px;">
                  <label for="edge-admin-totp">Authenticator Code — or a recovery code</label>
                  <input
                    id="edge-admin-totp"
                    class="input mono"
                    type="text"
                    placeholder="123456 or XXXX-XXXX-XXXX"
                    inputmode="text"
                    maxlength="14"
                    bind:value={authTotpCode}
                    onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
                  />
                </div>
              {/if}
              <button class="btn primary" onclick={handleEdgeAuthSubmit} disabled={authBusy}>
                {authBusy ? 'Verifying...' : showSetLocalPassword ? 'Save Local Password' : edgeAuth.setup_required && !authEmail.trim() ? 'Set Optional Password & Sign In' : 'Sign In'}
              </button>
            {/if}
          </div>
          {#if authError}
            <div class="kpi-meta" style="margin-top:8px; color:var(--danger);">{authError}</div>
          {/if}
        </section>
      {/if}

      {#if recoveryNotice}
        <section class="panel" style="margin-bottom:6px; border-color:var(--danger);">
          <div style="display:flex; gap:10px; align-items:center; justify-content:space-between;">
            <div class="kpi-meta" style="margin:0;">{recoveryNotice}</div>
            <button class="btn sm" onclick={() => (recoveryNotice = null)}>Dismiss</button>
          </div>
        </section>
      {/if}
