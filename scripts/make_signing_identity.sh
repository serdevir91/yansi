#!/bin/zsh
# Create a local, self-signed code-signing identity for Yansi Host in its own keychain.
# macOS ties Screen Recording / Accessibility grants to the app's signature; a stable
# identity keeps those grants when you rebuild or update. Nothing here leaves your Mac.
set -euo pipefail
DIR=${YANSI_SIGNING_DIR:-$HOME/Library/Application Support/Yansi/signing}
KC="$DIR/yansi.keychain-db"
if [[ -f "$DIR/identity" && -f "$KC" ]]; then
  echo "signing identity exists: $(cat "$DIR/identity")"; exit 0
fi
mkdir -p "$DIR"; chmod 700 "$DIR"; cd "$DIR"
cat > cert.cnf <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = Yansi Local Signing
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF
openssl req -x509 -newkey rsa:2048 -nodes -keyout key.pem -out cert.pem -days 3650 -config cert.cnf 2>/dev/null
P12PASS=$(openssl rand -hex 16); KCPASS=$(openssl rand -hex 16)
openssl pkcs12 -export -legacy -inkey key.pem -in cert.pem -out yansi.p12 -passout "pass:$P12PASS" -name "Yansi Local Signing" 2>/dev/null
security create-keychain -p "$KCPASS" "$KC"
security set-keychain-settings "$KC"
security unlock-keychain -p "$KCPASS" "$KC"
security import yansi.p12 -k "$KC" -P "$P12PASS" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$KCPASS" "$KC" >/dev/null 2>&1
print -r -- "$KCPASS" > kcpass; chmod 600 kcpass key.pem
rm -f yansi.p12
security find-identity "$KC" | awk '/Yansi Local Signing/ {print $2; exit}' > identity
echo "created signing identity $(cat identity) in $KC"
