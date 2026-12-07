#!/bin/bash -e
# One-shot first-boot helper: grant the `opensolar` daemon user operator
# rights over Tailscale (`tailscale set --operator=opensolar`) so the
# daemon can run `tailscale up` / `logout` / `status` with no sudo and no
# sudoers rule. Least-privilege mechanism: the operator grant is stored in
# tailscaled's own state (/var/lib/tailscale) and persists across reboots.
#
# Runs once (guarded by the /etc/opensolar/tailscale-operator-done marker
# written here, plus the unit's ConditionPathExists). If tailscaled is not
# up yet we wait for its socket; if anything fails we exit non-zero and
# systemd retries on the next boot — the daemon surfaces the manual
# `sudo tailscale set --operator=opensolar` hint until this succeeds.

for i in $(seq 1 30); do
    if [ -S /var/run/tailscale/tailscaled.sock ]; then
        break
    fi
    sleep 1
done

if ! command -v tailscale >/dev/null 2>&1; then
    echo "[opensolar-tailscale-operator] tailscale binary not found, skipping." >&2
    exit 0
fi

# Idempotent: a second run is a harmless no-op, but only mark done on success.
if tailscale set --operator=opensolar; then
    mkdir -p /etc/opensolar
    touch /etc/opensolar/tailscale-operator-done
    echo "[opensolar-tailscale-operator] granted tailscale operator rights to user 'opensolar'."
else
    echo "[opensolar-tailscale-operator] FAILED to set tailscale operator — will retry next boot. Manual fix: sudo tailscale set --operator=opensolar" >&2
    exit 1
fi
