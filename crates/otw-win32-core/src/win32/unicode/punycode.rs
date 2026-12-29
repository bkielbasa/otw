//! Punycode, RFC 3492, over code points: a label's characters that ASCII
//! has, a hyphen, and the others as numbers in base 36 (#2622).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const BASE: u32 = 36;
const TMIN: u32 = 1;
const TMAX: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const BIAS: u32 = 72;
const FIRST: u32 = 128;

/// Section 6.1.
fn adapt(delta: u32, points: u32, first: bool) -> u32 {
    let mut delta = delta / if first { DAMP } else { 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > (BASE - TMIN) * TMAX / 2 {
        delta /= BASE - TMIN;
        k += BASE;
    }
    k + (BASE - TMIN + 1) * delta / (delta + SKEW)
}

fn threshold(k: u32, bias: u32) -> u32 {
    k.saturating_sub(bias).clamp(TMIN, TMAX)
}

fn digit(value: u32) -> u8 {
    b"abcdefghijklmnopqrstuvwxyz0123456789"[value as usize]
}

/// The encoding of `label`, ASCII; None when its numbers pass 32 bits.
pub fn encode(label: &[u32]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = label.iter().filter(|&&code| code < FIRST).map(|&code| code as u8).collect();
    let basic = out.len() as u32;
    if basic > 0 {
        out.push(b'-');
    }
    let (mut n, mut delta, mut bias, mut done) = (FIRST, 0u32, BIAS, basic);
    while (done as usize) < label.len() {
        let next = label.iter().copied().filter(|&code| code >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(done + 1)?)?;
        n = next;
        for &code in label {
            if code < n {
                delta = delta.checked_add(1)?;
            }
            if code != n {
                continue;
            }
            let mut q = delta;
            let mut k = BASE;
            loop {
                let t = threshold(k, bias);
                if q < t {
                    break;
                }
                out.push(digit(t + (q - t) % (BASE - t)));
                q = (q - t) / (BASE - t);
                k += BASE;
            }
            out.push(digit(q));
            bias = adapt(delta, done + 1, done == basic);
            delta = 0;
            done += 1;
        }
        delta = delta.checked_add(1)?;
        n += 1;
    }
    Some(out)
}

/// The characters `text` encodes, its ASCII ones in lower case if `lower`.
/// None for what encodes nothing, and, as Windows has it, for ASCII
/// characters with their hyphen and no number behind it.
pub fn decode(text: &[u16], lower: bool) -> Option<Vec<u32>> {
    let delimiter = text.iter().rposition(|&unit| unit == u16::from(b'-')).unwrap_or(0);
    let mut out = Vec::new();
    for &unit in &text[..delimiter] {
        let byte = u8::try_from(unit).ok().filter(u8::is_ascii)?;
        out.push(u32::from(if lower { byte.to_ascii_lowercase() } else { byte }));
    }
    let mut digits = text[if delimiter > 0 { delimiter + 1 } else { 0 }..].iter();
    if delimiter > 0 && digits.len() == 0 {
        return None;
    }
    let (mut n, mut i, mut bias) = (FIRST, 0u32, BIAS);
    while digits.len() > 0 {
        let (old, mut weight, mut k) = (i, 1u32, BASE);
        loop {
            let value = match u8::try_from(*digits.next()?).ok()? {
                c @ b'a'..=b'z' => u32::from(c - b'a'),
                c @ b'A'..=b'Z' => u32::from(c - b'A'),
                c @ b'0'..=b'9' => u32::from(c - b'0') + 26,
                _ => return None,
            };
            i = i.checked_add(value.checked_mul(weight)?)?;
            let t = threshold(k, bias);
            if value < t {
                break;
            }
            weight = weight.checked_mul(BASE - t)?;
            k += BASE;
        }
        let points = out.len() as u32 + 1;
        bias = adapt(i - old, points, old == 0);
        n = n.checked_add(i / points)?;
        i %= points;
        char::from_u32(n)?;
        out.insert(i as usize, n);
        i += 1;
    }
    Some(out)
}

#[cfg(test)]
#[path = "punycode_tests.rs"]
mod tests;
