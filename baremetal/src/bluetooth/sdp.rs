//! SDP, the service discovery protocol, as much as a HID host needs: ask
//! a classic HID device for its report descriptor (the HID service's
//! descriptor list), across as many answers as it takes, and answer
//! devices that ask us (with nothing: OTW offers no services). Pure.

use alloc::vec::Vec;

const ERROR_RESPONSE: u8 = 0x01;
const SEARCH_ATTRIBUTE_REQUEST: u8 = 0x06;
const SEARCH_ATTRIBUTE_RESPONSE: u8 = 0x07;

/// The HID service class.
pub const HID_SERVICE: u16 = 0x1124;
/// HIDDescriptorList.
pub const HID_DESCRIPTOR_LIST: u16 = 0x0206;

/// A data element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Element {
    Nil,
    Unsigned(u64),
    Signed(i64),
    Uuid(Vec<u8>),
    Text(Vec<u8>),
    Bool(bool),
    Sequence(Vec<Element>),
    Alternative(Vec<Element>),
    Url(Vec<u8>),
}

impl Element {
    /// One element at the start of `bytes`, and what follows it.
    pub fn parse(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (&header, rest) = bytes.split_first()?;
        let (kind, size) = (header >> 3, header & 7);
        let (length, rest) = match size {
            0..=4 if kind == 0 => (0, rest),
            0..=4 => (1usize << size, rest),
            5 => (*rest.first()? as usize, &rest[1..]),
            6 => (u16::from_be_bytes([*rest.first()?, *rest.get(1)?]) as usize, &rest[2..]),
            _ => (u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize, &rest[4..]),
        };
        let value = rest.get(..length)?;
        let rest = &rest[length..];
        let number = || value.iter().fold(0u64, |n, &b| n << 8 | b as u64);
        let element = match kind {
            0 => Self::Nil,
            1 if length <= 8 => Self::Unsigned(number()),
            2 if length <= 8 => {
                let shift = 64 - 8 * length as u32;
                Self::Signed(((number() << shift) as i64) >> shift)
            }
            1 | 2 => Self::Unsigned(0),
            3 => Self::Uuid(value.to_vec()),
            4 => Self::Text(value.to_vec()),
            5 => Self::Bool(value.first().is_some_and(|&b| b != 0)),
            6 | 7 => {
                let mut items = Vec::new();
                let mut inner = value;
                while !inner.is_empty() {
                    let (item, next) = Self::parse(inner)?;
                    items.push(item);
                    inner = next;
                }
                if kind == 6 {
                    Self::Sequence(items)
                } else {
                    Self::Alternative(items)
                }
            }
            8 => Self::Url(value.to_vec()),
            _ => return None,
        };
        Some((element, rest))
    }

    fn items(&self) -> &[Element] {
        match self {
            Self::Sequence(items) | Self::Alternative(items) => items,
            _ => &[],
        }
    }
}

/// A ServiceSearchAttributeRequest for `attribute` of the services of
/// class `service` (16-bit UUIDs), continuing after `continuation`.
pub fn search_attribute_request(transaction: u16, service: u16, attribute: u16, continuation: &[u8]) -> Vec<u8> {
    let mut p = Vec::new();
    // The search pattern: a sequence of one 16-bit UUID.
    p.extend_from_slice(&[0x35, 3, 0x19]);
    p.extend_from_slice(&service.to_be_bytes());
    // Up to this many attribute bytes in an answer.
    p.extend_from_slice(&0x0200u16.to_be_bytes());
    // The attribute list: a sequence of one 16-bit ID.
    p.extend_from_slice(&[0x35, 3, 0x09]);
    p.extend_from_slice(&attribute.to_be_bytes());
    p.push(continuation.len() as u8);
    p.extend_from_slice(continuation);
    let mut pdu = Vec::with_capacity(5 + p.len());
    pdu.push(SEARCH_ATTRIBUTE_REQUEST);
    pdu.extend_from_slice(&transaction.to_be_bytes());
    pdu.extend_from_slice(&(p.len() as u16).to_be_bytes());
    pdu.extend_from_slice(&p);
    pdu
}

/// What an answer to `search_attribute_request` said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    /// Part of the attribute lists, and the continuation state to ask for
    /// the rest with (empty: that was all).
    Part { transaction: u16, bytes: Vec<u8>, continuation: Vec<u8> },
    Error { transaction: u16, code: u16 },
}

pub fn parse_response(pdu: &[u8]) -> Option<Response> {
    let transaction = u16::from_be_bytes([*pdu.get(1)?, *pdu.get(2)?]);
    let p = pdu.get(5..5 + u16::from_be_bytes([*pdu.get(3)?, *pdu.get(4)?]) as usize)?;
    match pdu[0] {
        SEARCH_ATTRIBUTE_RESPONSE => {
            let count = u16::from_be_bytes([*p.first()?, *p.get(1)?]) as usize;
            let bytes = p.get(2..2 + count)?.to_vec();
            let n = *p.get(2 + count)? as usize;
            let continuation = p.get(3 + count..3 + count + n)?.to_vec();
            Some(Response::Part { transaction, bytes, continuation })
        }
        ERROR_RESPONSE => Some(Response::Error { transaction, code: u16::from_be_bytes([*p.first()?, *p.get(1)?]) }),
        _ => None,
    }
}

/// The HID report descriptor in the attribute lists of a HID service
/// (all parts put together).
pub fn hid_descriptor(attribute_lists: &[u8]) -> Option<Vec<u8>> {
    let (lists, _) = Element::parse(attribute_lists)?;
    // Services, each a list of attribute ID, value pairs.
    for service in lists.items() {
        let items = service.items();
        for pair in items.chunks_exact(2) {
            if pair[0] != Element::Unsigned(HID_DESCRIPTOR_LIST as u64) {
                continue;
            }
            // A sequence of (type, descriptor) sequences: 0x22 a report
            // descriptor.
            for descriptor in pair[1].items() {
                if let [Element::Unsigned(0x22), Element::Text(bytes)] = descriptor.items() {
                    return Some(bytes.clone());
                }
            }
        }
    }
    None
}

/// The answer to a request a device makes of us: no services.
pub fn answer(request: &[u8]) -> Option<Vec<u8>> {
    let (&code, rest) = request.split_first()?;
    let transaction = [*rest.first()?, *rest.get(1)?];
    let mut pdu = Vec::new();
    match code {
        // ServiceSearch: no records.
        0x02 => {
            pdu.push(0x03);
            pdu.extend_from_slice(&transaction);
            pdu.extend_from_slice(&5u16.to_be_bytes());
            pdu.extend_from_slice(&[0, 0, 0, 0, 0]);
        }
        // ServiceSearchAttribute: an empty sequence.
        SEARCH_ATTRIBUTE_REQUEST => {
            pdu.push(SEARCH_ATTRIBUTE_RESPONSE);
            pdu.extend_from_slice(&transaction);
            pdu.extend_from_slice(&5u16.to_be_bytes());
            pdu.extend_from_slice(&[0, 2, 0x35, 0, 0]);
        }
        // Anything else: invalid record handle.
        _ => {
            pdu.push(ERROR_RESPONSE);
            pdu.extend_from_slice(&transaction);
            pdu.extend_from_slice(&2u16.to_be_bytes());
            pdu.extend_from_slice(&2u16.to_be_bytes());
        }
    }
    Some(pdu)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn data_elements_parse() {
        assert_eq!(Element::parse(&[0x09, 0x02, 0x06]), Some((Element::Unsigned(0x206), &[][..])));
        assert_eq!(Element::parse(&[0x10, 0xFF]), Some((Element::Signed(-1), &[][..])));
        assert_eq!(Element::parse(&[0x19, 0x11, 0x24, 7]), Some((Element::Uuid(vec![0x11, 0x24]), &[7][..])));
        assert_eq!(Element::parse(&[0x25, 2, b'h', b'i']), Some((Element::Text(b"hi".to_vec()), &[][..])));
        assert_eq!(Element::parse(&[0x35, 4, 0x08, 1, 0x28, 1]), Some((Element::Sequence(vec![Element::Unsigned(1), Element::Bool(true)]), &[][..])));
        // A 16-bit length.
        assert_eq!(Element::parse(&[0x36, 0, 2, 0x08, 5]), Some((Element::Sequence(vec![Element::Unsigned(5)]), &[][..])));
        // Cut short.
        assert_eq!(Element::parse(&[0x35, 9, 0x08]), None);
    }

    #[test]
    fn the_request_asks_for_the_hid_descriptor_list() {
        assert_eq!(
            search_attribute_request(1, HID_SERVICE, HID_DESCRIPTOR_LIST, &[]),
            [0x06, 0, 1, 0, 13, 0x35, 3, 0x19, 0x11, 0x24, 0x02, 0x00, 0x35, 3, 0x09, 0x02, 0x06, 0]
        );
        let request = search_attribute_request(2, HID_SERVICE, HID_DESCRIPTOR_LIST, &[0xAB, 0xCD]);
        assert_eq!(request[4], 15);
        assert_eq!(request[17..], [2, 0xAB, 0xCD]);
    }

    /// A HID service's attribute lists holding `descriptor`.
    fn lists(descriptor: &[u8]) -> Vec<u8> {
        let mut d = vec![0x08, 0x22, 0x25, descriptor.len() as u8];
        d.extend_from_slice(descriptor);
        let mut inner = vec![0x35, d.len() as u8];
        inner.extend(d);
        let mut list = vec![0x35, inner.len() as u8];
        list.extend(inner);
        let mut service = vec![0x09, 0x02, 0x06];
        service.extend(list);
        let mut service_seq = vec![0x35, service.len() as u8];
        service_seq.extend(service);
        let mut all = vec![0x35, service_seq.len() as u8];
        all.extend(service_seq);
        all
    }

    #[test]
    fn the_descriptor_comes_out_of_answers_in_parts() {
        let descriptor = [0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0xC0];
        let all = lists(&descriptor);
        let (first, second) = all.split_at(10);
        let answer = |part: &[u8], continuation: &[u8]| {
            let mut p = (part.len() as u16).to_be_bytes().to_vec();
            p.extend_from_slice(part);
            p.push(continuation.len() as u8);
            p.extend_from_slice(continuation);
            let mut pdu = vec![SEARCH_ATTRIBUTE_RESPONSE, 0, 1];
            pdu.extend_from_slice(&(p.len() as u16).to_be_bytes());
            pdu.extend(p);
            pdu
        };
        let Some(Response::Part { bytes: a, continuation, .. }) = parse_response(&answer(first, &[1, 2])) else { panic!() };
        assert_eq!(continuation, [1, 2]);
        let Some(Response::Part { bytes: b, continuation, .. }) = parse_response(&answer(second, &[])) else { panic!() };
        assert!(continuation.is_empty());
        let together: Vec<u8> = a.into_iter().chain(b).collect();
        assert_eq!(hid_descriptor(&together), Some(descriptor.to_vec()));
        assert_eq!(parse_response(&[ERROR_RESPONSE, 0, 3, 0, 2, 0, 3]), Some(Response::Error { transaction: 3, code: 3 }));
    }

    #[test]
    fn we_answer_with_no_services() {
        let request = search_attribute_request(7, 0x1200, 0x0001, &[]);
        let answer = answer(&request).unwrap();
        assert_eq!(answer, [SEARCH_ATTRIBUTE_RESPONSE, 0, 7, 0, 5, 0, 2, 0x35, 0, 0]);
        assert_eq!(super::answer(&[0x04, 0, 8, 0, 0]).unwrap()[0], ERROR_RESPONSE);
    }
}
