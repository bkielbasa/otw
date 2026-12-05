//! PKCS#7 / CMS SignedData as Authenticode and RFC 3161 time stamps use
//! it, X.509 certificates' fields that the APIs hand out (issuer, serial
//! number, subject, validity), and names as `CertGetNameString` shows
//! them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::der::{self, Tlv};

/// OIDs (their DER contents).
pub mod oids {
    pub const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
    pub const DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];
    pub const CONTENT_TYPE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x03];
    pub const MESSAGE_DIGEST: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x04];
    pub const SIGNING_TIME: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x05];
    pub const COUNTER_SIGNATURE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x06];
    /// id-ct-TSTInfo.
    pub const TST_INFO: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x01, 0x04];
    /// SPC_INDIRECT_DATA_OBJID, 1.3.6.1.4.1.311.2.1.4.
    pub const SPC_INDIRECT_DATA: &[u8] = &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x04];
    /// szOID_RFC3161_counterSign, 1.3.6.1.4.1.311.3.3.1.
    pub const RFC3161_COUNTER_SIGN: &[u8] = &[0x2B, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x03, 0x03, 0x01];
    pub const SHA1: &[u8] = &[0x2B, 0x0E, 0x03, 0x02, 0x1A];
    pub const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
    pub const SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
    pub const SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
    pub const RSA_ENCRYPTION: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
    pub const SHA256_WITH_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
    pub const SHA384_WITH_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];
    pub const SHA512_WITH_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D];
    pub const EC_PUBLIC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
    pub const ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
    pub const ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
    pub const ECDSA_SHA512: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04];
}

/// The hashes Authenticode uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub fn from_oid(oid: &[u8]) -> Option<Self> {
        Some(match oid {
            oids::SHA1 => Hash::Sha1,
            oids::SHA256 => Hash::Sha256,
            oids::SHA384 => Hash::Sha384,
            oids::SHA512 => Hash::Sha512,
            _ => return None,
        })
    }

    pub fn hasher(self) -> Hasher {
        use sha2::Digest;
        match self {
            Hash::Sha1 => Hasher::Sha1(crate::win32::cryptapi::Sha1::new()),
            Hash::Sha256 => Hasher::Sha256(sha2::Sha256::new()),
            Hash::Sha384 => Hasher::Sha384(sha2::Sha384::new()),
            Hash::Sha512 => Hasher::Sha512(sha2::Sha512::new()),
        }
    }

    pub fn digest(self, data: &[u8]) -> Vec<u8> {
        let mut hasher = self.hasher();
        hasher.update(data);
        hasher.finish()
    }
}

pub enum Hasher {
    Sha1(crate::win32::cryptapi::Sha1),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
}

impl Hasher {
    pub fn update(&mut self, data: &[u8]) {
        use sha2::Digest;
        match self {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha384(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
        }
    }

    pub fn finish(self) -> Vec<u8> {
        use sha2::Digest;
        match self {
            Hasher::Sha1(h) => h.finish().to_vec(),
            Hasher::Sha256(h) => h.finalize().to_vec(),
            Hasher::Sha384(h) => h.finalize().to_vec(),
            Hasher::Sha512(h) => h.finalize().to_vec(),
        }
    }
}

/// How a SignerInfo names its certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignerId<'a> {
    /// The issuer's name (the whole Name element) and the serial number
    /// (the INTEGER's contents, big-endian).
    IssuerSerial { issuer: &'a [u8], serial: &'a [u8] },
    /// `[0]` subjectKeyIdentifier.
    KeyId(&'a [u8]),
}

/// One signer.
#[derive(Clone, Debug)]
pub struct SignerInfo<'a> {
    pub raw: &'a [u8],
    pub version: u32,
    pub id: SignerId<'a>,
    /// The digest algorithm's OID, and the whole AlgorithmIdentifier.
    pub digest_algorithm: &'a [u8],
    pub digest_algorithm_raw: &'a [u8],
    /// The `[0]` authenticated attributes, whole.
    pub signed_attributes: Option<Tlv<'a>>,
    pub signature_algorithm: &'a [u8],
    pub signature_algorithm_raw: &'a [u8],
    pub signature: &'a [u8],
    /// The `[1]` unauthenticated attributes, whole.
    pub unsigned_attributes: Option<Tlv<'a>>,
}

/// An attribute: its OID and its values (each a whole element).
#[derive(Clone, Debug)]
pub struct Attribute<'a> {
    pub oid: &'a [u8],
    pub values: Vec<Tlv<'a>>,
}

/// The attributes in a `[0]`/`[1]` SET.
pub fn attributes<'a>(set: &Tlv<'a>) -> Vec<Attribute<'a>> {
    let mut out = Vec::new();
    let mut reader = set.children();
    while let Some(attribute) = reader.next(der::SEQUENCE) {
        let mut fields = attribute.children();
        let (Some(oid), Some(values)) = (fields.next(der::OID), fields.next(der::SET)) else { continue };
        let mut values_reader = values.children();
        let mut values = Vec::new();
        while let Some(value) = values_reader.next_any() {
            values.push(value);
        }
        out.push(Attribute { oid: oid.value, values });
    }
    out
}

impl<'a> SignerInfo<'a> {
    pub fn parse(tlv: &Tlv<'a>) -> Option<Self> {
        let mut fields = tlv.children();
        let version = fields.next(der::INTEGER)?.value.last().copied().unwrap_or(0) as u32;
        let id = if let Some(serial) = fields.next(der::SEQUENCE) {
            let mut parts = serial.children();
            let issuer = parts.next(der::SEQUENCE)?.raw;
            let serial = parts.next(der::INTEGER)?.value;
            SignerId::IssuerSerial { issuer, serial }
        } else {
            SignerId::KeyId(fields.next(0x80)?.value)
        };
        let digest = fields.next(der::SEQUENCE)?;
        let signed_attributes = fields.optional(der::context(0));
        let signature_algorithm = fields.next(der::SEQUENCE)?;
        let signature = fields.next(der::OCTET_STRING)?.value;
        let unsigned_attributes = fields.optional(der::context(1));
        Some(Self {
            raw: tlv.raw,
            version,
            id,
            digest_algorithm: digest.children().next(der::OID)?.value,
            digest_algorithm_raw: digest.raw,
            signed_attributes,
            signature_algorithm: signature_algorithm.children().next(der::OID)?.value,
            signature_algorithm_raw: signature_algorithm.raw,
            signature,
            unsigned_attributes,
        })
    }

    pub fn signed(&self) -> Vec<Attribute<'a>> {
        self.signed_attributes.as_ref().map(attributes).unwrap_or_default()
    }

    pub fn unsigned(&self) -> Vec<Attribute<'a>> {
        self.unsigned_attributes.as_ref().map(attributes).unwrap_or_default()
    }

    /// The first value of a signed attribute.
    pub fn signed_value(&self, oid: &[u8]) -> Option<Tlv<'a>> {
        self.signed().into_iter().find(|a| a.oid == oid)?.values.into_iter().next()
    }

    /// What the signature is over: the signed attributes as a SET (their
    /// `[0]` tag made the SET's).
    pub fn signed_bytes(&self) -> Option<Vec<u8>> {
        let attributes = self.signed_attributes?;
        let mut bytes = attributes.raw.to_vec();
        bytes[0] = der::SET;
        Some(bytes)
    }
}

/// A SignedData.
#[derive(Clone, Debug)]
pub struct SignedData<'a> {
    /// The whole ContentInfo.
    pub raw: &'a [u8],
    pub content_type: &'a [u8],
    /// The content's element (inside `[0] EXPLICIT`): for Authenticode a
    /// SpcIndirectDataContent SEQUENCE, for a time stamp an OCTET STRING
    /// holding a TSTInfo. Its contents are what the signer digests.
    pub content: Option<Tlv<'a>>,
    /// The certificates (each whole).
    pub certificates: Vec<&'a [u8]>,
    pub signers: Vec<SignerInfo<'a>>,
}

impl<'a> SignedData<'a> {
    /// A ContentInfo holding a SignedData.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let info = der::parse(bytes)?;
        if info.tag != der::SEQUENCE {
            return None;
        }
        let mut fields = info.children();
        if fields.next(der::OID)?.value != oids::SIGNED_DATA {
            return None;
        }
        let signed = fields.next(der::context(0))?.children().next(der::SEQUENCE)?;
        let mut fields = signed.children();
        fields.next(der::INTEGER)?;
        fields.next(der::SET)?;
        let encapsulated = fields.next(der::SEQUENCE)?;
        let mut inner = encapsulated.children();
        let content_type = inner.next(der::OID)?.value;
        let content = inner.optional(der::context(0)).and_then(|explicit| explicit.children().next_any());
        let mut certificates = Vec::new();
        if let Some(set) = fields.optional(der::context(0)) {
            let mut reader = set.children();
            while let Some(certificate) = reader.next_any() {
                // Only X.509 certificates (not attribute certificates).
                if certificate.tag == der::SEQUENCE {
                    certificates.push(certificate.raw);
                }
            }
        }
        fields.optional(der::context(1));
        let mut signers = Vec::new();
        let mut reader = fields.next(der::SET)?.children();
        while let Some(signer) = reader.next(der::SEQUENCE) {
            signers.push(SignerInfo::parse(&signer)?);
        }
        Some(Self { raw: info.raw, content_type, content, certificates, signers })
    }

    /// The certificate a signer names.
    pub fn signer_certificate(&self, id: &SignerId<'_>) -> Option<&'a [u8]> {
        self.certificates.iter().copied().find(|c| Certificate::parse(c).is_some_and(|c| c.matches(id)))
    }
}

/// The digest an Authenticode SpcIndirectDataContent states for the file:
/// its algorithm and value.
pub fn indirect_digest<'a>(content: &Tlv<'a>) -> Option<(&'a [u8], &'a [u8])> {
    let mut fields = content.children();
    fields.next(der::SEQUENCE)?; // SpcAttributeTypeAndOptionalValue
    let digest_info = fields.next(der::SEQUENCE)?;
    let mut digest = digest_info.children();
    let algorithm = digest.next(der::SEQUENCE)?.children().next(der::OID)?.value;
    Some((algorithm, digest.next(der::OCTET_STRING)?.value))
}

/// A certificate's fields.
#[derive(Clone, Debug)]
pub struct Certificate<'a> {
    pub raw: &'a [u8],
    pub serial: &'a [u8],
    /// The whole Name elements.
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    pub not_before: i64,
    pub not_after: i64,
    pub signature_algorithm: &'a [u8],
    /// SubjectPublicKeyInfo, whole.
    pub public_key_info: &'a [u8],
    pub key_id: Option<&'a [u8]>,
}

impl<'a> Certificate<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let certificate = der::parse(bytes)?;
        let mut outer = certificate.children();
        let tbs = outer.next(der::SEQUENCE)?;
        let mut fields = tbs.children();
        fields.optional(der::context(0)); // version
        let serial = fields.next(der::INTEGER)?.value;
        let signature_algorithm = fields.next(der::SEQUENCE)?.children().next(der::OID)?.value;
        let issuer = fields.next(der::SEQUENCE)?.raw;
        let validity = fields.next(der::SEQUENCE)?;
        let mut times = validity.children();
        let not_before = der::time(&times.next_any()?)?;
        let not_after = der::time(&times.next_any()?)?;
        let subject = fields.next(der::SEQUENCE)?.raw;
        let public_key_info = fields.next(der::SEQUENCE)?.raw;
        fields.optional(0x81);
        fields.optional(0x82);
        let mut key_id = None;
        if let Some(extensions) = fields.optional(der::context(3)).and_then(|e| e.children().next(der::SEQUENCE)) {
            let mut reader = extensions.children();
            while let Some(extension) = reader.next(der::SEQUENCE) {
                let mut parts = extension.children();
                let Some(oid) = parts.next(der::OID) else { continue };
                parts.optional(der::BOOLEAN);
                // subjectKeyIdentifier, 2.5.29.14.
                if oid.value == [0x55, 0x1D, 0x0E] {
                    key_id = parts.next(der::OCTET_STRING).and_then(|v| der::parse(v.value)).map(|k| k.value);
                }
            }
        }
        Some(Self { raw: certificate.raw, serial, issuer, subject, not_before, not_after, signature_algorithm, public_key_info, key_id })
    }

    pub fn matches(&self, id: &SignerId<'_>) -> bool {
        match *id {
            SignerId::IssuerSerial { issuer, serial } => self.issuer == issuer && strip_zeros(self.serial) == strip_zeros(serial),
            SignerId::KeyId(key) => self.key_id == Some(key),
        }
    }

    /// The public key's algorithm OID.
    pub fn key_algorithm(&self) -> Option<&'a [u8]> {
        der::parse(self.public_key_info)?.children().next(der::SEQUENCE)?.children().next(der::OID).map(|o| o.value)
    }

    /// The public key's bits (the BIT STRING's contents without the
    /// unused-bits byte).
    pub fn public_key(&self) -> Option<&'a [u8]> {
        let mut fields = der::parse(self.public_key_info)?.children();
        fields.next(der::SEQUENCE)?;
        fields.next(der::BIT_STRING)?.value.get(1..)
    }
}

/// An INTEGER's contents without leading zero bytes (a positive serial
/// number may have one).
fn strip_zeros(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    &bytes[start..]
}

/// A Name's attributes in order: (OID, text).
pub fn name_attributes(name: &[u8]) -> Vec<(Vec<u8>, String)> {
    let mut out = Vec::new();
    let Some(name) = der::parse(name) else { return out };
    let mut rdns = name.children();
    while let Some(rdn) = rdns.next(der::SET) {
        let mut pairs = rdn.children();
        while let Some(pair) = pairs.next(der::SEQUENCE) {
            let mut parts = pair.children();
            let (Some(oid), Some(value)) = (parts.next(der::OID), parts.next_any()) else { continue };
            out.push((oid.value.to_vec(), der::string(&value).unwrap_or_default()));
        }
    }
    out
}

const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ORGANIZATIONAL_UNIT: &[u8] = &[0x55, 0x04, 0x0B];
const ORGANIZATION: &[u8] = &[0x55, 0x04, 0x0A];
const EMAIL: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x01];

/// CERT_NAME_SIMPLE_DISPLAY_TYPE: the first of the common name, the
/// organizational unit, the organization, the e-mail address that the
/// name has.
pub fn simple_display(name: &[u8]) -> String {
    let attributes = name_attributes(name);
    for wanted in [COMMON_NAME, ORGANIZATIONAL_UNIT, ORGANIZATION, EMAIL] {
        if let Some((_, text)) = attributes.iter().find(|(oid, _)| oid == wanted) {
            return text.clone();
        }
    }
    String::new()
}

/// CERT_NAME_ATTR_TYPE: the first attribute with this OID.
pub fn attribute(name: &[u8], oid: &[u8]) -> String {
    name_attributes(name).into_iter().find(|(o, _)| o == oid).map(|(_, t)| t).unwrap_or_default()
}

/// The X.500 key of an attribute (CertNameToStr).
fn x500_key(oid: &[u8]) -> Option<&'static str> {
    Some(match oid {
        COMMON_NAME => "CN",
        ORGANIZATIONAL_UNIT => "OU",
        ORGANIZATION => "O",
        EMAIL => "E",
        [0x55, 0x04, 0x06] => "C",
        [0x55, 0x04, 0x07] => "L",
        [0x55, 0x04, 0x08] => "S",
        [0x55, 0x04, 0x09] => "STREET",
        [0x55, 0x04, 0x0C] => "T",
        [0x55, 0x04, 0x2A] => "G",
        [0x55, 0x04, 0x2B] => "I",
        [0x55, 0x04, 0x04] => "SN",
        [0x55, 0x04, 0x05] => "SERIALNUMBER",
        [0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x19] => "DC",
        _ => return None,
    })
}

/// CERT_SIMPLE_NAME_STR (1), CERT_OID_NAME_STR (2), CERT_X500_NAME_STR
/// (3); CERT_NAME_STR_REVERSE_FLAG (0x0200_0000) reverses the order.
pub fn name_to_string(name: &[u8], format: u32) -> String {
    let mut attributes = name_attributes(name);
    if format & 0x0200_0000 != 0 {
        attributes.reverse();
    }
    let quote = |text: &str| {
        if text.is_empty() || text.contains([',', '+', '=', '"', '\n', '<', '>', '#', ';']) || text.starts_with(' ') || text.ends_with(' ') {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_string()
        }
    };
    let parts: Vec<String> = attributes
        .iter()
        .map(|(oid, text)| match format & 0xFF {
            1 => text.clone(),
            2 => format!("{}={}", der::oid_text(oid), quote(text)),
            _ => match x500_key(oid) {
                Some(key) => format!("{key}={}", quote(text)),
                None => format!("OID.{}={}", der::oid_text(oid), quote(text)),
            },
        })
        .collect();
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// Name: C=US, O=OTW Test Corporation, CN=OTW Test Signer.
    fn name() -> Vec<u8> {
        let rdn = |oid: &[u8], tag: u8, text: &str| {
            let mut pair = vec![der::OID, oid.len() as u8];
            pair.extend(oid);
            pair.extend([tag, text.len() as u8]);
            pair.extend(text.as_bytes());
            let mut sequence = vec![der::SEQUENCE, pair.len() as u8];
            sequence.extend(pair);
            let mut set = vec![der::SET, sequence.len() as u8];
            set.extend(sequence);
            set
        };
        let body = [
            rdn(&[0x55, 4, 6], der::PRINTABLE_STRING, "US"),
            rdn(ORGANIZATION, der::UTF8_STRING, "OTW Test Corporation"),
            rdn(COMMON_NAME, der::UTF8_STRING, "OTW Test Signer"),
        ]
        .concat();
        [vec![der::SEQUENCE, body.len() as u8], body].concat()
    }

    #[test]
    fn names_as_the_api_shows_them() {
        let name = name();
        assert_eq!(simple_display(&name), "OTW Test Signer");
        assert_eq!(attribute(&name, ORGANIZATION), "OTW Test Corporation");
        assert_eq!(name_to_string(&name, 3), "C=US, O=OTW Test Corporation, CN=OTW Test Signer");
        assert_eq!(name_to_string(&name, 3 | 0x0200_0000), "CN=OTW Test Signer, O=OTW Test Corporation, C=US");
        assert_eq!(name_to_string(&name, 1), "US, OTW Test Corporation, OTW Test Signer");
        assert_eq!(name_to_string(&name, 2), "2.5.4.6=US, 2.5.4.10=OTW Test Corporation, 2.5.4.3=OTW Test Signer");
    }

    #[test]
    fn hashes() {
        assert_eq!(Hash::Sha256.digest(b"abc")[..4], [0xBA, 0x78, 0x16, 0xBF]);
        assert_eq!(Hash::Sha384.digest(b"abc")[..4], [0xCB, 0x00, 0x75, 0x3F]);
        assert_eq!(Hash::Sha1.digest(b"abc")[..4], [0xA9, 0x99, 0x3E, 0x36]);
        assert_eq!(Hash::from_oid(oids::SHA512), Some(Hash::Sha512));
    }
}
