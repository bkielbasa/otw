#!/bin/bash
# Signs the test PEs with osslsigncode (run on mini2 in nix-shell -p osslsigncode).
set -e
cd "$(dirname "$0")"
mkdir -p signed
s() { # out in cert key hash
  osslsigncode sign -certs "$3" -ac pki/ca.pem -key "$4" -h "$5" -n "OTW test" -in "$2" -out "signed/$1"
}
s signed32.exe plain32.exe pki/signer.pem pki/signer.key sha256
s signed64.exe plain64.exe pki/signer.pem pki/signer.key sha256
s ecdsa64.exe plain64.exe pki/ecdsa.pem pki/ecdsa.key sha384
s expired32.exe plain32.exe pki/expired.pem pki/signer.key sha256
s server32.exe plain32.exe pki/server.pem pki/signer.key sha256
osslsigncode --version | head -1
for f in signed/*.exe; do echo "== $f"; osslsigncode verify -CAfile pki/root.pem -in "$f" 2>&1 | grep -E "digest|Signature verification|Number of|Message digest" | head -8; done
tar czf signed.tgz signed
base64 -w0 signed.tgz > signed.b64
echo; echo BEGIN64; cat signed.b64; echo; echo END64
