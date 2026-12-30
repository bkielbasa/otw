#!/usr/bin/env bash
# The files of testdata/chains (#2969): a second test authority whose
# certificates carry their usages the way real publishers' do (a CA without
# extendedKeyUsage, a time stamp with a chain of its own), and the ones that
# must be refused. Usage: mkchains.sh SCRATCH (an empty folder; needs
# openssl, python3 and osslsigncode 2.8 or later). Keys stay in SCRATCH and
# are not kept; copy SCRATCH/out/* to testdata/chains.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cd "$1"
mkdir -p pki out
python3 "$here/mkpe.py" plain32.exe 32
python3 "$here/mkpe.py" plain64.exe 64
long="-not_before 20250101000000Z -not_after 20450101000000Z"
ca_long="-not_before 20190101000000Z -not_after 20450101000000Z"
past="-not_before 20200101000000Z -not_after 20210101000000Z"
# 2020-06-01: inside `past`.
stamp_time=1590969600

key() { openssl genrsa -out "pki/$1.key" 2048 2>/dev/null; }
# issue NAME CN ISSUER SERIAL DATES EXTENSION...
issue() {
  local name=$1 cn=$2 issuer=$3 serial=$4 dates=$5
  shift 5
  printf '%s\n' "$@" "subjectKeyIdentifier=hash" "authorityKeyIdentifier=keyid" > pki/ext.cnf
  key "$name"
  openssl req -new -key "pki/$name.key" -subj "/C=US/O=OTW Test Corporation/CN=$cn" -out "pki/$name.csr"
  # shellcheck disable=SC2086
  openssl x509 -req -in "pki/$name.csr" -CA "pki/$issuer.pem" -CAkey "pki/$issuer.key" -set_serial "$serial" -sha256 $dates -extfile pki/ext.cnf -out "pki/$name.pem" 2>/dev/null
}

key root
# shellcheck disable=SC2086
openssl req -x509 -new -key pki/root.key -subj "/O=OTW Test/CN=OTW Test Root 2" -sha256 $ca_long \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" -out pki/root.pem

ca="basicConstraints=critical,CA:TRUE,pathlen:0"
ca_use="keyUsage=critical,keyCertSign,cRLSign"
leaf="basicConstraints=critical,CA:FALSE"
leaf_use="keyUsage=critical,digitalSignature"
# CAs: without extendedKeyUsage (any usage), and with one that leaves the
# usage asked for out.
issue ca-any "OTW Test CA Without Usages" root 0x3001 "$ca_long" "$ca" "$ca_use"
issue ca-server "OTW Test CA For Servers" root 0x3002 "$ca_long" "$ca" "$ca_use" "extendedKeyUsage=serverAuth"
issue ca-stamps "OTW Test Time Stamp CA Without Usages" root 0x3003 "$ca_long" "$ca" "$ca_use"
issue ca-code "OTW Test CA For Code Only" root 0x3004 "$ca_long" "$ca" "$ca_use" "extendedKeyUsage=codeSigning"
# Signers.
issue signer "OTW Test Publisher" ca-any 0x4001 "$long" "$leaf" "$leaf_use" "extendedKeyUsage=codeSigning,1.3.6.1.4.1.55555.1"
issue past "OTW Test Past Publisher" ca-any 0x4002 "$past" "$leaf" "$leaf_use" "extendedKeyUsage=codeSigning"
issue plain "OTW Test Publisher Without Usages" ca-any 0x4003 "$long" "$leaf" "$leaf_use"
issue under-server "OTW Test Publisher Under Servers" ca-server 0x4004 "$long" "$leaf" "$leaf_use" "extendedKeyUsage=codeSigning"
# Time stampers (RFC 3161: the usage alone, critical).
issue stamper "OTW Test Time Stamper" ca-stamps 0x5001 "$ca_long" "$leaf" "$leaf_use" "extendedKeyUsage=critical,timeStamping"
issue stamper-code "OTW Test Time Stamper Under Code" ca-code 0x5002 "$ca_long" "$leaf" "$leaf_use" "extendedKeyUsage=critical,timeStamping"
cat pki/stamper.pem pki/ca-stamps.pem > pki/stamper-chain.pem
cat pki/stamper-code.pem pki/ca-code.pem > pki/stamper-code-chain.pem

# sign OUT IN SIGNER CA [more osslsigncode options]
sign() {
  local out=$1 in=$2 signer=$3 ca=$4
  shift 4
  osslsigncode sign -certs "pki/$signer.pem" -ac "pki/$ca.pem" -key "pki/$signer.key" -h sha256 -n "OTW test" "$@" -in "$in" -out "out/$out" >/dev/null
}
stamped() { # TSA: its chain file and key
  echo "-TSA-certs pki/$1-chain.pem -TSA-key pki/$1.key -TSA-time $stamp_time -time $stamp_time"
}
sign publisher64.exe plain64.exe signer ca-any
sign plain-leaf32.exe plain32.exe plain ca-any
sign under-server32.exe plain32.exe under-server ca-server
sign past32.exe plain32.exe past ca-any -time $stamp_time
# shellcheck disable=SC2046
sign past-stamped32.exe plain32.exe past ca-any $(stamped stamper)
# shellcheck disable=SC2046
sign past-stamped-under-code32.exe plain32.exe past ca-any $(stamped stamper-code)
cp pki/root.pem out/test-root2.pem
osslsigncode --version | head -1
ls -l out
