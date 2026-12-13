#!/usr/bin/env bash
# Sign a panel firmware image and emit its OTA manifest.json (OTA.md).
#
# The signature is RSA-3072 PKCS#1 v1.5 with SHA-256 over the canonical
# payload (no trailing newline):
#
#   opensolarpi-firmware\n{variant}\n{version}\n{size}\n{sha256-hex}
#
# ECDSA is forbidden (ROM-broken on ESP32-P4, advisory AR2026-006).
#
# Key generation (once, by Kiel, on a trusted machine — the private
# key NEVER enters this repo):
#
#   openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 \
#       -out opensolarpi-ota-private.pem
#   chmod 600 opensolarpi-ota-private.pem   # back it up offline
#
# Then embed the public key in the firmware: this script prints the
# SubjectPublicKeyInfo DER as a Rust byte array when given --pubkey;
# paste it into OTA_RSA3072_PUBLIC_KEY_DER in common/src/ota.rs and
# rebuild + USB-flash every panel once. OTA installs are refused
# until that build is running.
#
# Usage:
#   sign-firmware.sh --key PRIVATE.pem --variant slint-p4 \
#       --version 0.2.0 --image firmware.bin [--out manifest.json]
#   sign-firmware.sh --key PRIVATE.pem --pubkey
#
# Variants: slint-p4, agc-p4, crowpanel-s3, crowpanel-s3-small.
# Version must be strict major.minor.patch (no leading zeros) and
# strictly newer than the running firmware, or panels refuse it.
#
# The daemon serves the pair at:
#   /api/v1/firmware/{variant}/manifest.json
#   /api/v1/firmware/{variant}/firmware.bin
set -euo pipefail

KEY="" VARIANT="" VERSION="" IMAGE="" OUT="manifest.json" PUBKEY=0
while [ $# -gt 0 ]; do
    case "$1" in
        --key) KEY="$2"; shift 2 ;;
        --variant) VARIANT="$2"; shift 2 ;;
        --version) VERSION="$2"; shift 2 ;;
        --image) IMAGE="$2"; shift 2 ;;
        --out) OUT="$2"; shift 2 ;;
        --pubkey) PUBKEY=1; shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

[ -n "$KEY" ] || { echo "--key PRIVATE.pem is required" >&2; exit 2; }
[ -f "$KEY" ] || { echo "key file not found: $KEY" >&2; exit 2; }

# Refuse anything but RSA-3072: a smaller key or an EC key must never
# sign a release by accident.
KEYBITS="$(openssl pkey -in "$KEY" -text -noout 2>/dev/null | grep -oE 'Private-Key: \([0-9]+ bit' | grep -oE '[0-9]+' || true)"
if [ "$KEYBITS" != "3072" ]; then
    echo "refusing to sign: key is not RSA-3072 (got '${KEYBITS:-unknown} bit'; ECDSA is forbidden, AR2026-006)" >&2
    exit 1
fi

if [ "$PUBKEY" = 1 ]; then
    echo "// Paste into OTA_RSA3072_PUBLIC_KEY_DER in common/src/ota.rs:"
    echo "pub const OTA_RSA3072_PUBLIC_KEY_DER: &[u8] = &["
    openssl pkey -in "$KEY" -pubout -outform DER \
        | od -An -tx1 -v \
        | awk '{ for (i = 1; i <= NF; i++) {
                   if (n % 12 == 0) printf "    ";
                   printf "0x%s, ", $i;
                   if (++n % 12 == 0) printf "\n";
                 } }
               END { if (n % 12 != 0) printf "\n" }'
    echo "];"
    exit 0
fi

case "$VARIANT" in
    slint-p4|agc-p4|crowpanel-s3|crowpanel-s3-small) ;;
    *) echo "--variant must be slint-p4, agc-p4, crowpanel-s3 or crowpanel-s3-small" >&2; exit 2 ;;
esac
if ! printf '%s' "$VERSION" | grep -qE '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'; then
    echo "--version must be strict major.minor.patch (no leading zeros)" >&2
    exit 2
fi
[ -n "$IMAGE" ] && [ -f "$IMAGE" ] || { echo "--image firmware.bin is required and must exist" >&2; exit 2; }

SIZE="$(stat -c%s "$IMAGE")"
[ "$SIZE" -gt 0 ] || { echo "image is empty" >&2; exit 1; }
SHA256="$(sha256sum "$IMAGE" | cut -d' ' -f1)"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
# Canonical payload: exactly these bytes, no trailing newline. The
# panel rebuilds the identical string in model::ota::canonical_payload.
printf 'opensolarpi-firmware\n%s\n%s\n%s\n%s' "$VARIANT" "$VERSION" "$SIZE" "$SHA256" > "$TMP/canonical"
openssl dgst -sha256 -sign "$KEY" -out "$TMP/sig.bin" "$TMP/canonical"
# Self-check before emitting anything.
openssl dgst -sha256 -verify <(openssl pkey -in "$KEY" -pubout) \
    -signature "$TMP/sig.bin" "$TMP/canonical" >/dev/null
SIGNATURE="$(base64 -w0 "$TMP/sig.bin")"

printf '{"variant":"%s","version":"%s","size":%s,"sha256":"%s","signature":"%s"}\n' \
    "$VARIANT" "$VERSION" "$SIZE" "$SHA256" "$SIGNATURE" > "$OUT"
echo "wrote $OUT: $VARIANT $VERSION, $SIZE bytes, sha256 $SHA256"
echo "serve $OUT + $IMAGE (as firmware.bin) at /api/v1/firmware/$VARIANT/ on the daemon"
