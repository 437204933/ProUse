#!/bin/sh
set -eu

# Create the two release metadata files consumed by ProUse's updater.
# Keep the Ed25519 private key outside the repository and CI logs.
release_dir=${1:-dist}
key=${PROUSE_UPDATE_SIGNING_KEY:-"$HOME/.config/prouse/update-signing-key.pem"}

if [ ! -d "$release_dir" ]; then
    echo "release directory not found: $release_dir" >&2
    exit 1
fi
if [ ! -f "$key" ]; then
    echo "signing key not found: $key" >&2
    exit 1
fi

# Use the exact bytes produced here as the signed statement. The updater
# verifies this file before it trusts any individual archive checksum.
(cd "$release_dir"
 found=0
 : > SHA256SUMS
 for file in ProUse-*.dmg ProUse-*.zip; do
     [ -f "$file" ] || continue
     shasum -a 256 "$file" >> SHA256SUMS
     found=1
 done
 if [ "$found" -eq 0 ]; then
     echo "no ProUse DMG or ZIP found in $release_dir" >&2
     exit 1
 fi
)
openssl pkeyutl -sign -rawin -inkey "$key" -in "$release_dir/SHA256SUMS" -out "$release_dir/SHA256SUMS.sig"
chmod 0644 "$release_dir/SHA256SUMS" "$release_dir/SHA256SUMS.sig"
printf '%s\n' "$release_dir/SHA256SUMS" "$release_dir/SHA256SUMS.sig"
