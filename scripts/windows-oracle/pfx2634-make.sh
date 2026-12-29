#!/usr/bin/env bash
# The PKCS #12 files pfx2634.c reads (#2634), made with openssl from
# throwaway keys: `pfx2634-make.sh FOLDER`. The password is `otw` but where
# the name says otherwise. One that cannot be made here is left out.
set -u
export LC_ALL=C.UTF-8 MSYS_NO_PATHCONV=1
mkdir -p "$1" && cd "$1" || exit 1

openssl version
openssl req -x509 -newkey rsa:1024 -nodes -keyout ca.key -out ca.pem -subj "/CN=otw2634 ca" -days 7300 -sha256 2>/dev/null
openssl req -newkey rsa:1024 -nodes -keyout leaf.key -out leaf.csr -subj "/CN=otw2634 leaf" 2>/dev/null
openssl x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 7300 -sha256 -out leaf.pem 2>/dev/null
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout ec.key -out ec.pem -subj "/CN=otw2634 ec" -days 7300 -sha256 2>/dev/null

leaf=(-inkey leaf.key -in leaf.pem)
des=(-keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1)
aes=(-keypbe AES-256-CBC -certpbe AES-256-CBC -macalg sha256)
printf 'otw' > otw.txt
printf 'za\xc5\xbc\xc3\xb3\xc5\x82\xc4\x87' > uni.txt

# make NAME PASSWORD OPTIONS... (the password's file, or `empty`)
make() {
  local name=$1 password=file:$2.txt
  [ "$2" = empty ] && password=pass:
  shift 2
  openssl pkcs12 -export "$@" -passout "$password" -out "$name.pfx" 2>err.txt || { echo "not made: $name"; rm -f "$name.pfx"; }
}

make des otw "${leaf[@]}" "${des[@]}" -name "OTW 2634"
make aes otw "${leaf[@]}" "${aes[@]}" -name "OTW 2634"
make aes128 otw "${leaf[@]}" -keypbe AES-128-CBC -certpbe AES-128-CBC -macalg sha1
make sha384 otw "${leaf[@]}" -keypbe AES-192-CBC -certpbe AES-192-CBC -macalg sha384
make sha512 otw "${leaf[@]}" -keypbe AES-256-CBC -certpbe AES-256-CBC -macalg sha512
make rc2 otw "${leaf[@]}" -legacy -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-RC2-40 -macalg sha1
make rc4 otw "${leaf[@]}" -legacy -keypbe PBE-SHA1-RC4-128 -certpbe PBE-SHA1-RC4-128 -macalg sha1
make des2 otw "${leaf[@]}" -legacy -keypbe PBE-SHA1-2DES -certpbe PBE-SHA1-2DES -macalg sha1
make chain otw "${leaf[@]}" "${des[@]}" -certfile ca.pem -name leafname -caname caname
make ec otw -inkey ec.key -in ec.pem "${aes[@]}"
make certonly otw -nokeys -in leaf.pem "${des[@]}"
make keyonly otw -nocerts -inkey leaf.key "${des[@]}"
make plain otw "${leaf[@]}" -keypbe NONE -certpbe NONE -macalg sha1
make plaincert otw "${leaf[@]}" -keypbe AES-256-CBC -certpbe NONE -macalg sha256
make nomac otw "${leaf[@]}" "${des[@]}" -nomac
make nomacplain otw "${leaf[@]}" -keypbe NONE -certpbe NONE -nomac
make empty empty "${leaf[@]}" "${des[@]}"
make emptyaes empty "${leaf[@]}" "${aes[@]}"
make unides uni "${leaf[@]}" "${des[@]}"
make uniaes uni "${leaf[@]}" "${aes[@]}"
make pbmac1 otw "${leaf[@]}" "${aes[@]}" -pbmac1_pbkdf2
# Of its keys only the PKCS #12 files are left.
rm -f ./*.key ./*.csr ./*.srl ./*.txt ./*.pem
ls -la
