# CI audit allowlist (Phase 3.1)

The dependency-audit gate (`.github/workflows/ci-and-release.yml`,
job `audit`, mirrored by `scripts/ci-gates.sh --audit`) runs with no
`|| true`: a new advisory fails CI. The only way past it is an entry
in this allowlist, so exceptions stay visible and time-boxed instead
of being swallowed.

## Process

1. Prefer fixing: bump the dependency (Phase 3.2 owns the prune /
   unify work; a security bump should not wait for it).
2. If a fix is blocked (breaking major, no patched release, dev-only
   tooling), add an entry below **and** the matching machine-readable
   ignore:
   - Rust: `ignore = ["RUSTSEC-YYYY-NNNN"]` in `.cargo/audit.toml`,
     with the reason as a comment next to it.
   - npm: there is no per-advisory ignore in `npm audit`; the gate
     therefore audits production dependencies only (`--omit=dev`).
     A production advisory with no fix needs a documented entry here
     plus a temporary, narrowly-scoped gate change in the same PR —
     never a blanket `|| true`.
3. Every entry needs: advisory ID, affected package, why it cannot
   be fixed yet, what unblocks it, and a review-by date. Expired
   entries fail review, not silently roll over.
4. Remove the entry in the PR that lands the fix.

## Current entries

| Advisory | Package | Why | Unblocks when | Review by |
|---|---|---|---|---|
| (dev-only, several `tar` GHSA) | `tar` via `@capacitor/cli` 6 in `mobile/` devDependencies | Fix is Capacitor 9, a breaking major; mobile keep/upgrade is Kiel's decision. Not shipped: the gate audits `--omit=dev`, and the CLI never runs on a user's device. | Capacitor 9 upgrade (Phase 3.2 dependency work) | Phase 3.2 |
| RUSTSEC-2026-0620 | `curve25519-dalek` 4.1.3 (AVX-512 scalar bug) | Fix is 5.1, a major pulled in by ed25519-dalek 3 (held dependabot #142 was red). AVX-512 path does not run on the Pi (ARM) or typical x86_64 without AVX-512. | ed25519-dalek 3 / curve25519-dalek 5 bump in Phase 3.2 | Phase 3.2 |
| RUSTSEC-2026-0459 | `libsqlite3-sys` 0.30.1 bundled SQLite CVE-2026-119375 | Fix is 0.39 via a rusqlite major bump; storage is Phase 1.1-fresh, so the bump gets its own tested PR, not a CI-gate PR. | rusqlite major bump in Phase 3.2 | Phase 3.2 |
| RUSTSEC-2026-0346, RUSTSEC-2026-0349 | `rustls` 0.22.4 (Debug secret exposure; ServerHello downgrade) | This is the old half of the dual-TLS tree the audit flagged (3.3.1). Fix is rustls 0.23.46+, i.e. unifying reqwest/tungstenite on one TLS stack. | TLS unification in Phase 3.2 | Phase 3.2 |
| RUSTSEC-2026-0049, -0098, -0099, -0104, -0382 | `rustls-webpki` 0.102.8 (CRL matching, name constraints, CRL panic, distrusted intermediates) | Fixes are in 0.103.10–0.103.16, which pairs with rustls 0.23 — same unification as above. | TLS unification in Phase 3.2 | Phase 3.2 |

Fixed in Phase 3.1 instead of allowlisted: `serde_json`
1.0.154 → 1.0.157 (RUSTSEC-2026-0649/-0650/-0659, patch bump).
Unmaintained/yanked warnings (chrono, rustls-pemfile,
unsafe-libyaml, serde 1.0.229) do not fail `cargo audit`; they are
Phase 3.2 prune/unify inputs, tracked there.
