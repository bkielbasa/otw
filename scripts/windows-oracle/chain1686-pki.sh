#!/usr/bin/env bash
# The test PKI of chain1610 round r1686 (#1686): roots, CAs and leaves
# whose certificatePolicies, policyMappings and policyConstraints differ,
# made with openssl into FOLDER (default pki1686) as NAME.der. Fresh keys
# each run, thrown away with the folder; nothing of it is kept. OTW's
# tests make certificates of the same shape themselves
# (crates/otw-win32-crypto/src/win32/nt6/chain_policy_tests.rs).
#
#   bash chain1686-pki.sh FOLDER
set -euo pipefail
out=${1:-pki1686}
mkdir -p "$out"
cd "$out"
# Git Bash on Windows would take "/O=..." for a path.
export MSYS_NO_PATHCONV=1
P1=2.23.140.1.2.1
P2=2.23.140.1.2.2
P3=2.23.140.1.2.3
ANY=2.5.29.32.0
ca='basicConstraints = critical, CA:true
keyUsage = critical, keyCertSign, cRLSign
subjectKeyIdentifier = hash'
leaf='basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:leaf.otw.test'
cat > ext.cnf <<EOF
[req]
distinguished_name = dn
[dn]
[pol1cps]
policyIdentifier = $P1
CPS.1 = "http://cps.otw.test/1686"
[root]
$ca
[root_p1]
$ca
certificatePolicies = $P1
[ca_p12]
$ca
certificatePolicies = @pol1cps, $P2
[ca_p1]
$ca
certificatePolicies = $P1
[ca_any]
$ca
certificatePolicies = $ANY
[ca_none]
$ca
[ca_map]
$ca
certificatePolicies = $P1
policyMappings = critical, $P1:$P3
[ca_req]
$ca
certificatePolicies = $ANY
policyConstraints = critical, requireExplicitPolicy:0
[leaf_p1]
$leaf
certificatePolicies = $P1
[leaf_p2]
$leaf
certificatePolicies = $P2
[leaf_p3]
$leaf
certificatePolicies = $P3
[leaf_p12]
$leaf
certificatePolicies = $P1, $P2
[leaf_any]
$leaf
certificatePolicies = $ANY
[leaf_none]
$leaf
EOF
# mk NAME ISSUER SECTION (ISSUER "self": self-signed)
mk() {
    local name=$1 issuer=$2 section=$3
    openssl ecparam -name prime256v1 -genkey -noout -out "$name.key"
    local subject="/O=OTW Test/CN=OTW Test Policy $name 1686"
    if [ "$issuer" = self ]; then
        openssl req -new -x509 -sha256 -key "$name.key" -subj "$subject" -days 3650 -config ext.cnf -extensions "$section" -out "$name.pem"
    else
        openssl req -new -sha256 -key "$name.key" -subj "$subject" -config ext.cnf -out "$name.csr"
        openssl x509 -req -sha256 -in "$name.csr" -CA "$issuer.pem" -CAkey "$issuer.key" -set_serial "0x$(openssl rand -hex 8)" -days 3650 \
            -extfile ext.cnf -extensions "$section" -out "$name.pem"
    fi
    openssl x509 -in "$name.pem" -outform DER -out "$name.der"
}
mk root self root
mk root-p1 self root_p1
mk ca-p12 root ca_p12
mk ca-p1 root ca_p1
mk ca-any root ca_any
mk ca-none root ca_none
mk ca-map root ca_map
mk ca-req root ca_req
mk ca-p12-rp root-p1 ca_p12
mk leaf-p1 ca-p12 leaf_p1
mk leaf-p12 ca-p1 leaf_p12
mk leaf-p1-any ca-any leaf_p1
mk leaf-any ca-p1 leaf_any
mk leaf-p2 ca-p1 leaf_p2
mk leaf-p1-none ca-none leaf_p1
mk leaf-none ca-p1 leaf_none
mk leaf-p3 ca-map leaf_p3
mk leaf-none-req ca-req leaf_none
mk leaf-p1-req ca-req leaf_p1
mk leaf-p12-rp ca-p12-rp leaf_p12
mk leaf-any-any ca-any leaf_any
rm -f ./*.key ./*.csr
