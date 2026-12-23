#!/usr/bin/env bash
# Test certificates for CertGetCertificateChain (#1610): a root, a CA under
# it and leaves of every kind the chain tests need. Made for OTW's tests;
# the keys are thrown away (only the certificates are kept, as DER).
#
#   bash mkchain.sh OUT_FOLDER
#
# New keys make new certificates: copy OUT_FOLDER/*.der here, measure
# again on Windows (scripts/windows-oracle/chain1610.c) and replace the
# kept output (chain1610-windows.txt).
set -e
out=${1:?the folder to write to}
mkdir -p "$out" && cd "$out"
ext() { printf '%s\n' "$@" > ext.cnf; }
openssl genrsa -out root.key 2048 2>/dev/null
openssl req -x509 -new -key root.key -subj "/O=OTW Test/CN=OTW Test Chain Root 1610" -sha256 \
  -not_before 20200101000000Z -not_after 20450101000000Z \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -addext "subjectKeyIdentifier=hash" -out root.pem
openssl genrsa -out ca.key 2048 2>/dev/null
openssl req -new -key ca.key -subj "/O=OTW Test/CN=OTW Test Chain CA 1610" -out ca.csr
ext "basicConstraints=critical,CA:TRUE,pathlen:0" "keyUsage=critical,keyCertSign,cRLSign" "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid"
openssl x509 -req -in ca.csr -CA root.pem -CAkey root.key -set_serial 0x1610 -sha256 \
  -not_before 20200101000000Z -not_after 20400101000000Z -extfile ext.cnf -out ca.pem
# A CA nobody is given: its leaves' chains stop short.
openssl genrsa -out lost.key 2048 2>/dev/null
openssl req -x509 -new -key lost.key -subj "/O=OTW Test/CN=OTW Test Missing CA 1610" -sha256 \
  -not_before 20200101000000Z -not_after 20450101000000Z \
  -addext "basicConstraints=critical,CA:TRUE" -addext "subjectKeyIdentifier=hash" -out lost.pem
openssl genrsa -out leaf.key 2048 2>/dev/null
leaf() { # name cn eku-or-none notbefore notafter serial [issuer [authority key id]]
  local issuer=${7:-ca} aki=${8:-keyid}
  openssl req -new -key leaf.key -subj "/O=OTW Test/CN=$2" -out "$1.csr"
  ext "basicConstraints=critical,CA:FALSE" "keyUsage=critical,digitalSignature,keyEncipherment" \
    "subjectKeyIdentifier=hash" "authorityKeyIdentifier=$aki" "subjectAltName=DNS:$2"
  [ "$3" != none ] && echo "extendedKeyUsage=$3" >> ext.cnf
  openssl x509 -req -in "$1.csr" -CA "$issuer.pem" -CAkey "$issuer.key" -set_serial "$6" -sha256 \
    -not_before "$4" -not_after "$5" -extfile ext.cnf -out "$1.pem"
}
leaf server server.otw.test serverAuth 20250101000000Z 20350101000000Z 0x2001
leaf client client.otw.test clientAuth 20250101000000Z 20350101000000Z 0x2002
leaf expired expired.otw.test serverAuth 20190101000000Z 20210101000000Z 0x2003
leaf future future.otw.test serverAuth 20300101000000Z 20350101000000Z 0x2004
leaf noeku noeku.otw.test none 20250101000000Z 20350101000000Z 0x2005
leaf orphan orphan.otw.test serverAuth 20250101000000Z 20350101000000Z 0x2006 lost
leaf oldclient oldclient.otw.test clientAuth 20190101000000Z 20210101000000Z 0x2007
# Without an authority key identifier, and with one naming the issuer's
# issuer and serial number instead of its key.
leaf noaki noaki.otw.test serverAuth 20250101000000Z 20350101000000Z 0x2008 ca none
leaf exactaki exactaki.otw.test serverAuth 20250101000000Z 20350101000000Z 0x2009 ca issuer:always
# A self-signed leaf (no CA).
openssl req -x509 -new -key leaf.key -subj "/O=OTW Test/CN=self.otw.test" -sha256 \
  -not_before 20250101000000Z -not_after 20350101000000Z \
  -addext "basicConstraints=critical,CA:FALSE" -addext "extendedKeyUsage=serverAuth" \
  -addext "subjectAltName=DNS:self.otw.test" -addext "subjectKeyIdentifier=hash" -out self.pem
for name in root ca server client expired future noeku orphan oldclient noaki exactaki self; do
  openssl x509 -in "$name.pem" -outform DER -out "$name.der"
done
# The server's certificate with its signature's last byte changed.
python3 -c "import sys; b = bytearray(open('server.der','rb').read()); b[-1] ^= 1; open('badsig.der','wb').write(b)"
rm -f ./*.key ./*.csr ./*.pem ./*.srl ext.cnf
