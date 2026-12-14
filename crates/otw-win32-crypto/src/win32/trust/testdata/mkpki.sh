#!/bin/bash
# Test PKI for the Authenticode tests (not committed; the certificates are).
set -e
cd "$(dirname "$0")"
mkdir -p pki && cd pki
ext() { printf '%s\n' "$@" > ext.cnf; }
openssl genrsa -out root.key 2048 2>/dev/null
openssl req -x509 -new -key root.key -subj "/O=OTW Test/CN=OTW Test Code Signing Root" -sha256 -not_before 20250101000000Z -not_after 20450101000000Z \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" -out root.pem
openssl genrsa -out ca.key 2048 2>/dev/null
openssl req -new -key ca.key -subj "/O=OTW Test/CN=OTW Test Code Signing CA" -out ca.csr
ext "basicConstraints=critical,CA:TRUE,pathlen:0" "keyUsage=critical,keyCertSign,cRLSign" "extendedKeyUsage=codeSigning" "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid"
openssl x509 -req -in ca.csr -CA root.pem -CAkey root.key -set_serial 0x1001 -sha384 -not_before 20250101000000Z -not_after 20400101000000Z -extfile ext.cnf -out ca.pem
leaf() { # name keyfile cn eku notbefore notafter serial
  openssl req -new -key "$2" -subj "/C=US/O=OTW Test Corporation/CN=$3" -out "$1.csr"
  ext "basicConstraints=critical,CA:FALSE" "keyUsage=critical,digitalSignature" "extendedKeyUsage=$4" "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid"
  openssl x509 -req -in "$1.csr" -CA ca.pem -CAkey ca.key -set_serial "$7" -sha256 -not_before "$5" -not_after "$6" -extfile ext.cnf -out "$1.pem"
}
openssl genrsa -out signer.key 2048 2>/dev/null
leaf signer signer.key "OTW Test Signer" codeSigning 20250101000000Z 20400101000000Z 0x2001
openssl ecparam -name prime256v1 -genkey -noout -out ecdsa.key
leaf ecdsa ecdsa.key "OTW Test ECDSA Signer" codeSigning 20250101000000Z 20400101000000Z 0x2002
leaf expired signer.key "OTW Test Expired Signer" codeSigning 20200101000000Z 20210101000000Z 0x2003
leaf server signer.key "OTW Test Server" serverAuth 20250101000000Z 20400101000000Z 0x2004
cat ca.pem root.pem > chain.pem
