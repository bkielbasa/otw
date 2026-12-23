//! The NIST curves of BCRYPT's ECDH (#1701): their names, blob magics and
//! parameters (BCRYPT_ECC_PARAMETER_HEADER and the curve's prime, a, b,
//! generator, order and cofactor, as Windows gives them in ECCParameters
//! and the full key blobs), and the arithmetic of the RustCrypto `p256`,
//! `p384` and `p521` crates: a private key's public point, a point's
//! check, the shared secret's x coordinate.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use p256::elliptic_curve::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::{EncodedPoint, FromEncodedPoint, ModulusSize, ToEncodedPoint};
use p256::elliptic_curve::{AffinePoint, CurveArithmetic, FieldBytes, FieldBytesSize, PublicKey, SecretKey};

/// A curve of BCRYPT's ECDH providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    P256,
    P384,
    P521,
}

pub const CURVES: [Curve; 3] = [Curve::P256, Curve::P384, Curve::P521];

// The curves' parameters as Windows' ECCParameters gives them (the
// standard NIST P-256, P-384 and P-521 of FIPS 186), header first.
const P256_PARAMS: &str = concat!(
    "01000000010000000000000020000000200000000100000000000000ffffffff00000001000000000000000000000000",
    "ffffffffffffffffffffffffffffffff00000001000000000000000000000000fffffffffffffffffffffffc5ac635d8",
    "aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b6b17d1f2e12c4247f8bce6e563a440f277037d81",
    "2deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5ffffffff",
    "00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc63255101",
);
const P384_PARAMS: &str = concat!(
    "01000000010000000000000030000000300000000100000000000000ffffffffffffffffffffffffffffffffffffffff",
    "fffffffffffffffffffffffeffffffff0000000000000000ffffffffffffffffffffffffffffffffffffffffffffffff",
    "fffffffffffffffffffffffeffffffff0000000000000000fffffffcb3312fa7e23ee7e4988e056be3f82d19181d9c6e",
    "fe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aefaa87ca22be8b05378eb1c71ef320ad746e1d3b62",
    "8ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab73617de4a96262c6f5d9e98bf9292dc29f8f41dbd",
    "289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5fffffffffffffffffffffffffffffffffffffffff",
    "ffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc5297301",
);
const P521_PARAMS: &str = concat!(
    "0100000001000000000000004200000042000000010000000000000001ffffffffffffffffffffffffffffffffffffff",
    "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff01ff",
    "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
    "fffffffffffffffffffffffffffffffc0051953eb9618e1c9a1f929a21a0b68540eea2da725b99b315f3b8b489918ef1",
    "09e156193951ec7e937b1652c0bd3bb1bf073573df883d2c34f1ef451fd46b503f0000c6858e06b70404e9cd9e3ecb66",
    "2395b4429c648139053fb521f828af606b4d3dbaa14b5e77efe75928fe1dc127a2ffa8de3348b3c1856a429bf97e7e31",
    "c2e5bd66011839296a789a3bc0045c8a5fb42c7d1bd998f54449579b446817afbd17273e662c97ee72995ef42640c550",
    "b9013fad0761353c7086a272c24088be94769fd1665001ffffffffffffffffffffffffffffffffffffffffffffffffff",
    "fffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e9138640901",
);

impl Curve {
    /// KeyLength, KeyStrength: the bits.
    pub fn bits(self) -> u32 {
        match self {
            Curve::P256 => 256,
            Curve::P384 => 384,
            Curve::P521 => 521,
        }
    }

    /// A coordinate's or the private key's bytes (cbKey).
    pub fn size(self) -> usize {
        match self {
            Curve::P256 => 32,
            Curve::P384 => 48,
            Curve::P521 => 66,
        }
    }

    /// The named provider's AlgorithmName (ECDH_P256 ...).
    pub fn algorithm(self) -> &'static str {
        match self {
            Curve::P256 => "ECDH_P256",
            Curve::P384 => "ECDH_P384",
            Curve::P521 => "ECDH_P521",
        }
    }

    /// The named provider's ECCCurveName.
    pub fn name(self) -> &'static str {
        match self {
            Curve::P256 => "nistP256",
            Curve::P384 => "nistP384",
            Curve::P521 => "nistP521",
        }
    }

    /// An ECCCurveName BCryptSetProperty takes for it (the case does not
    /// matter: "NISTP256" was taken; secP256r1 is the same curve).
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        CURVES.into_iter().find(|c| {
            let n = c.bits();
            lower == alloc::format!("nistp{n}") || lower == alloc::format!("secp{n}r1")
        })
    }

    /// BCRYPT_ECDH_PUBLIC_P256_MAGIC ('ECK1') and the private ('ECK2'),
    /// 'ECK3'/'ECK4' for P-384, 'ECK5'/'ECK6' for P-521.
    pub fn magic(self, private: bool) -> u32 {
        let base = match self {
            Curve::P256 => 0x314B_4345,
            Curve::P384 => 0x334B_4345,
            Curve::P521 => 0x354B_4345,
        };
        base + if private { 0x0100_0000 } else { 0 }
    }

    /// ECCParameters: BCRYPT_ECC_PARAMETER_HEADER and the parameters.
    pub fn parameters(self) -> Vec<u8> {
        let hex = match self {
            Curve::P256 => P256_PARAMS,
            Curve::P384 => P384_PARAMS,
            Curve::P521 => P521_PARAMS,
        };
        (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect()
    }

    /// A private key `d`'s public point (x, y); None for a `d` not in
    /// 1..n.
    pub fn public_of(self, d: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
        if d.len() != self.size() {
            return None;
        }
        match self {
            Curve::P256 => public_of::<p256::NistP256>(d),
            Curve::P384 => public_of::<p384::NistP384>(d),
            Curve::P521 => public_of::<p521::NistP521>(d),
        }
    }

    /// (x, y) a point of the curve (not the identity).
    pub fn on_curve(self, x: &[u8], y: &[u8]) -> bool {
        if x.len() != self.size() || y.len() != self.size() {
            return false;
        }
        match self {
            Curve::P256 => point::<p256::NistP256>(x, y).is_some(),
            Curve::P384 => point::<p384::NistP384>(x, y).is_some(),
            Curve::P521 => point::<p521::NistP521>(x, y).is_some(),
        }
    }

    /// The shared secret of `d` and the point (x, y): its x coordinate,
    /// big-endian; None for a `d` or point not of the curve.
    pub fn agree(self, d: &[u8], x: &[u8], y: &[u8]) -> Option<Vec<u8>> {
        let n = self.size();
        if d.len() != n || x.len() != n || y.len() != n {
            return None;
        }
        match self {
            Curve::P256 => agree::<p256::NistP256>(d, x, y),
            Curve::P384 => agree::<p384::NistP384>(d, x, y),
            Curve::P521 => agree::<p521::NistP521>(d, x, y),
        }
    }
}

fn public_of<C>(d: &[u8]) -> Option<(Vec<u8>, Vec<u8>)>
where
    C: CurveArithmetic,
    AffinePoint<C>: FromEncodedPoint<C> + ToEncodedPoint<C>,
    FieldBytesSize<C>: ModulusSize,
{
    let point = SecretKey::<C>::from_slice(d).ok()?.public_key().to_encoded_point(false);
    Some((point.x()?.to_vec(), point.y()?.to_vec()))
}

fn point<C>(x: &[u8], y: &[u8]) -> Option<PublicKey<C>>
where
    C: CurveArithmetic,
    AffinePoint<C>: FromEncodedPoint<C> + ToEncodedPoint<C>,
    FieldBytesSize<C>: ModulusSize,
{
    let encoded = EncodedPoint::<C>::from_affine_coordinates(FieldBytes::<C>::from_slice(x), FieldBytes::<C>::from_slice(y), false);
    Option::from(PublicKey::<C>::from_encoded_point(&encoded))
}

fn agree<C>(d: &[u8], x: &[u8], y: &[u8]) -> Option<Vec<u8>>
where
    C: CurveArithmetic,
    AffinePoint<C>: FromEncodedPoint<C> + ToEncodedPoint<C>,
    FieldBytesSize<C>: ModulusSize,
{
    let secret = SecretKey::<C>::from_slice(d).ok()?;
    let public = point::<C>(x, y)?;
    Some(diffie_hellman(secret.to_nonzero_scalar(), public.as_affine()).raw_secret_bytes().to_vec())
}
