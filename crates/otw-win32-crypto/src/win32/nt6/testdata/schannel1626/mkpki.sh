#!/usr/bin/env bash
# Test certificates and the server's key for SChannel's client (#1626): a
# root, a CA under it and a server certificate for localhost under the CA,
# all ECDSA P-256 with SHA-256. Made for OTW's tests: the server's key is a
# test fixture (the in-process TLS server of `nt6/schannel_tests.rs` and the
# probe's `openssl s_server` use it); the root's and the CA's keys are
# thrown away.
#
#   bash mkpki.sh OUT_FOLDER
#
# New keys make new certificates: copy OUT_FOLDER/{root,ca,server,rsa}.der and
# {server,rsa}.key.der here, measure again on Windows
# (scripts/windows-oracle/schan1626.c) and replace the kept output.
set -e
out=${1:?the folder to write to}
mkdir -p "$out" && cd "$out"
key() { openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1.key" 2>/dev/null; }
key root
openssl req -x509 -new -key root.key -subj "/O=OTW Test/CN=OTW Test TLS Root 1626" -sha256 \
  -not_before 20200101000000Z -not_after 20450101000000Z \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -addext "subjectKeyIdentifier=hash" -out root.pem
key ca
openssl req -new -key ca.key -subj "/O=OTW Test/CN=OTW Test TLS CA 1626" -out ca.csr
printf '%s\n' "basicConstraints=critical,CA:TRUE,pathlen:0" "keyUsage=critical,keyCertSign,cRLSign" \
  "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid" > ext.cnf
openssl x509 -req -in ca.csr -CA root.pem -CAkey root.key -set_serial 0x1626 -sha256 \
  -not_before 20200101000000Z -not_after 20400101000000Z -extfile ext.cnf -out ca.pem
key server
openssl req -new -key server.key -subj "/O=OTW Test/CN=localhost" -out server.csr
printf '%s\n' "basicConstraints=critical,CA:FALSE" "keyUsage=critical,digitalSignature" \
  "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid" "extendedKeyUsage=serverAuth" \
  "subjectAltName=DNS:localhost,IP:127.0.0.1" > ext.cnf
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -set_serial 0x2626 -sha256 \
  -not_before 20250101000000Z -not_after 20350101000000Z -extfile ext.cnf -out server.pem
for name in root ca server; do
  openssl x509 -in "$name.pem" -outform DER -out "$name.der"
done
openssl pkcs8 -topk8 -nocrypt -in server.key -outform DER -out server.key.der
# A self-signed RSA server certificate for localhost (the RSA suites).
openssl genrsa -out rsa.key 2048 2>/dev/null
openssl req -x509 -new -key rsa.key -subj "/O=OTW Test/CN=localhost" -sha256 \
  -not_before 20250101000000Z -not_after 20350101000000Z \
  -addext "basicConstraints=critical,CA:FALSE" -addext "extendedKeyUsage=serverAuth" \
  -addext "subjectAltName=DNS:localhost" -out rsa.pem
openssl x509 -in rsa.pem -outform DER -out rsa.der
openssl pkcs8 -topk8 -nocrypt -in rsa.key -outform DER -out rsa.key.der
rm -f root.key ca.key rsa.key server.key ./*.pem ./*.csr ext.cnf ./*.srl
