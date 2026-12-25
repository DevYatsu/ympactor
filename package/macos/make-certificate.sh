#!/usr/bin/env bash
# Makes the certificate that signs the macOS releases, and saves it as repository secrets.
#
# macOS recognises an app by its certificate. With the same one for every release, users are not
# asked for their keychain again after each update. It does not replace a Developer ID: macOS
# still warns about the app when it is first downloaded.
#
# Run it once. Keep the folder private, and back it up: a lost certificate can't be made again.
# Running it again with the same folder saves the same certificate.
set -euo pipefail

folder="${1:?Usage: $0 <private folder outside the repository>}"
name="Ympactor"
# The one of macOS: other versions make files that its keychain can't read.
openssl=/usr/bin/openssl

umask 077
mkdir -p "$folder"
cd "$folder"

if [[ ! -f certificate.p12 ]]; then
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  cat > "$work/config" <<EOF
[req]
distinguished_name = subject
x509_extensions = extensions
prompt = no
[subject]
CN = $name
[extensions]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF
  "$openssl" rand -hex 24 > password.txt
  "$openssl" req -x509 -newkey rsa:2048 -nodes -days 7300 -config "$work/config" \
    -keyout "$work/key.pem" -out "$work/certificate.pem" 2>/dev/null
  "$openssl" pkcs12 -export -name "$name" -inkey "$work/key.pem" -in "$work/certificate.pem" \
    -passout file:password.txt -out "$work/certificate.p12"
  mv "$work/certificate.p12" certificate.p12
fi

cd - > /dev/null
base64 < "$folder/certificate.p12" | gh secret set DEV_ID_P12_BASE64
tr -d '\n' < "$folder/password.txt" | gh secret set DEV_ID_P12_PASSWORD
printf '%s' "$name" | gh secret set DEV_ID_IDENTITY_NAME
echo "Saved. The next release will be signed with the certificate in $folder"
