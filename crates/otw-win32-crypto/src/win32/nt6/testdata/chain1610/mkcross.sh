#!/usr/bin/env bash
# Test certificates for a chain with two ways up (#1655): a CA signed by a
# trusted root (xca) and the same CA, same name and key, cross-signed by a
# root nobody trusts (xcross, under xold), as public servers send a
# cross-signed intermediate along. Made for OTW's tests; the keys are
# thrown away (only the certificates are kept, as DER).
#
#   bash mkcross.sh OUT_FOLDER
#
# New keys make new certificates: copy OUT_FOLDER/*.der here, measure
# again on Windows (scripts/windows-oracle/chain1610.c, round r1655) and
# replace the kept output (chain1610-r1655-windows.txt).
set -e
out=${1:?the folder to write to}
mkdir -p "$out" && cd "$out"
ext() { printf '%s\n' "$@" > ext.cnf; }
root() { # name cn
  openssl genrsa -out "$1.key" 2048 2>/dev/null
  openssl req -x509 -new -key "$1.key" -subj "/O=OTW Test/CN=$2" -sha256 \
    -not_before 20200101000000Z -not_after 20450101000000Z \
    -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
    -addext "subjectKeyIdentifier=hash" -out "$1.pem"
}
root xroot "OTW Test Cross Root 1655"
root xold "OTW Test Old Root 1655"
openssl genrsa -out xca.key 2048 2>/dev/null
openssl req -new -key xca.key -subj "/O=OTW Test/CN=OTW Test Cross CA 1655" -out xca.csr
ext "basicConstraints=critical,CA:TRUE,pathlen:0" "keyUsage=critical,keyCertSign,cRLSign" "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid"
openssl x509 -req -in xca.csr -CA xroot.pem -CAkey xroot.key -set_serial 0x1655 -sha256 \
  -not_before 20200101000000Z -not_after 20400101000000Z -extfile ext.cnf -out xca.pem
openssl x509 -req -in xca.csr -CA xold.pem -CAkey xold.key -set_serial 0x1656 -sha256 \
  -not_before 20200101000000Z -not_after 20400101000000Z -extfile ext.cnf -out xcross.pem
openssl genrsa -out leaf.key 2048 2>/dev/null
openssl req -new -key leaf.key -subj "/O=OTW Test/CN=xserver.otw.test" -out xserver.csr
ext "basicConstraints=critical,CA:FALSE" "keyUsage=critical,digitalSignature,keyEncipherment" \
  "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid" "subjectAltName=DNS:xserver.otw.test" "extendedKeyUsage=serverAuth"
openssl x509 -req -in xserver.csr -CA xca.pem -CAkey xca.key -set_serial 0x2655 -sha256 \
  -not_before 20250101000000Z -not_after 20350101000000Z -extfile ext.cnf -out xserver.pem
for name in xroot xold xca xcross xserver; do
  openssl x509 -in "$name.pem" -outform DER -out "$name.der"
done
rm -f ./*.key ./*.csr ./*.pem ./*.srl ext.cnf
