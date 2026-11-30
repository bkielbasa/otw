//! SMP, LE pairing, as the central (the host starts it): LE Secure
//! Connections (just works, numeric comparison, passkey shown here and
//! typed on the device) and legacy pairing (just works, passkey) for
//! older devices; then the keys the device hands out (its long term key
//! for legacy pairing, its identity), kept so that it reconnects after a
//! restart. The adapter does the elliptic curve maths (its P-256 key, the
//! Diffie-Hellman key); `crypto` the rest. Pure: tested by playing the
//! device's side.

use alloc::vec::Vec;

use super::crypto;
use super::Address;

// PDUs.
pub const PAIRING_REQUEST: u8 = 0x01;
pub const PAIRING_RESPONSE: u8 = 0x02;
pub const PAIRING_CONFIRM: u8 = 0x03;
pub const PAIRING_RANDOM: u8 = 0x04;
pub const PAIRING_FAILED: u8 = 0x05;
pub const ENCRYPTION_INFORMATION: u8 = 0x06;
pub const CENTRAL_IDENTIFICATION: u8 = 0x07;
pub const IDENTITY_INFORMATION: u8 = 0x08;
pub const IDENTITY_ADDRESS_INFORMATION: u8 = 0x09;
pub const SIGNING_INFORMATION: u8 = 0x0A;
pub const SECURITY_REQUEST: u8 = 0x0B;
pub const PUBLIC_KEY: u8 = 0x0C;
pub const DHKEY_CHECK: u8 = 0x0D;

// Failure reasons.
pub const CONFIRM_VALUE_FAILED: u8 = 0x04;
#[cfg(test)]
pub const PAIRING_NOT_SUPPORTED: u8 = 0x05;
pub const ENCRYPTION_KEY_SIZE: u8 = 0x06;
pub const UNSPECIFIED: u8 = 0x08;
pub const DHKEY_CHECK_FAILED: u8 = 0x0B;
pub const NUMERIC_COMPARISON_FAILED: u8 = 0x0C;

// IO capabilities.
const DISPLAY_ONLY: u8 = 0;
const DISPLAY_YES_NO: u8 = 1;
const KEYBOARD_ONLY: u8 = 2;
const NO_INPUT_NO_OUTPUT: u8 = 3;
const KEYBOARD_DISPLAY: u8 = 4;

// Authentication requirements.
const BONDING: u8 = 0x01;
const MITM: u8 = 0x04;
const SECURE_CONNECTIONS: u8 = 0x08;

// Keys handed out.
const ENC_KEY: u8 = 0x01;
const ID_KEY: u8 = 0x02;

/// What a pairing ends with: how to encrypt the link next time, and who
/// the device is if it changes its address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bond {
    pub ltk: [u8; 16],
    pub ediv: u16,
    pub rand: u64,
    /// The user checked a number (not just works).
    pub authenticated: bool,
    pub secure_connections: bool,
    /// Its identity resolving key, and identity address (type, address).
    pub irk: Option<[u8; 16]>,
    pub identity: Option<(u8, Address)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    JustWorks,
    NumericComparison,
    /// We show a passkey; the user types it on the device.
    PasskeyShown,
}

/// What the host does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send this PDU (on the SMP channel).
    Send(Vec<u8>),
    /// The adapter's P-256 public key is needed (`local_key`).
    LocalKey,
    /// Have the adapter compute the Diffie-Hellman key with this peer key
    /// (`dhkey`).
    DhKey([u8; 64]),
    /// Do both sides show this number? (`answer`)
    Confirm(u32),
    /// Show this passkey: the user types it on the device.
    Show(u32),
    /// Encrypt the link with this key (`encrypted` when done).
    Encrypt { ltk: [u8; 16], rand: u64, ediv: u16 },
    Done(Bond),
    Failed(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Response,
    /// (Secure Connections) waiting for the adapter's key, then the peer's.
    LocalKey,
    PeerKey,
    /// Waiting for the device's confirm value (in passkey round `round`).
    Confirm,
    Random,
    /// Waiting for the user to say the numbers match.
    UserConfirm,
    /// Waiting for the Diffie-Hellman key, then sending our check.
    Check,
    PeerCheck,
    Encryption,
    Keys,
    Done,
    Failed,
}

/// One pairing, from the central's side.
pub struct Pairing {
    state: State,
    /// Our address (type, address) and the device's.
    local: (u8, Address),
    remote: (u8, Address),
    preq: [u8; 7],
    pres: [u8; 7],
    method: Method,
    sc: bool,
    local_key: Option<[u8; 64]>,
    peer_key: Option<[u8; 64]>,
    dhkey: Option<[u8; 32]>,
    /// Our and their nonces, their confirm value.
    na: [u8; 16],
    nb: [u8; 16],
    cb: [u8; 16],
    passkey: u32,
    round: u8,
    /// Stage 1 done (and the user agreed): the check can be sent once the
    /// Diffie-Hellman key is there.
    stage1: bool,
    mackey: [u8; 16],
    bond: Bond,
    /// The keys still to come from the device.
    expected: u8,
}

fn random16(rng: &mut dyn FnMut() -> u64) -> [u8; 16] {
    let mut r = [0u8; 16];
    r[..8].copy_from_slice(&rng().to_le_bytes());
    r[8..].copy_from_slice(&rng().to_le_bytes());
    r
}

/// An address as f5 and f6 take it: the address, then its type.
fn a(address: (u8, Address)) -> [u8; 7] {
    crypto::address7(address.0, &address.1 .0)
}

fn x(key: &[u8; 64]) -> [u8; 32] {
    key[..32].try_into().unwrap_or([0; 32])
}

fn passkey_bytes(passkey: u32) -> [u8; 16] {
    let mut r = [0u8; 16];
    r[..4].copy_from_slice(&passkey.to_le_bytes());
    r
}

impl Pairing {
    /// Start pairing: our Pairing Request goes first. Addresses are
    /// (type: 0 public, 1 random; address).
    pub fn start(local: (u8, Address), remote: (u8, Address)) -> (Self, Action) {
        // Display and yes/no, no out-of-band data, bonding with MITM
        // protection and Secure Connections, 16-byte keys; we hand out
        // nothing, the device its long term key and identity.
        let preq = [PAIRING_REQUEST, DISPLAY_YES_NO, 0, BONDING | MITM | SECURE_CONNECTIONS, 16, 0, ENC_KEY | ID_KEY];
        let pairing = Self {
            state: State::Response,
            local,
            remote,
            preq,
            pres: [0; 7],
            method: Method::JustWorks,
            sc: false,
            local_key: None,
            peer_key: None,
            dhkey: None,
            na: [0; 16],
            nb: [0; 16],
            cb: [0; 16],
            passkey: 0,
            round: 0,
            stage1: false,
            mackey: [0; 16],
            bond: Bond { ltk: [0; 16], ediv: 0, rand: 0, authenticated: false, secure_connections: false, irk: None, identity: None },
            expected: 0,
        };
        (pairing, Action::Send(preq.to_vec()))
    }

    #[cfg(test)]
    pub fn method(&self) -> Method {
        self.method
    }

    pub fn finished(&self) -> bool {
        matches!(self.state, State::Done | State::Failed)
    }

    fn fail(&mut self, reason: u8, out: &mut Vec<Action>) {
        self.state = State::Failed;
        out.push(Action::Send(alloc::vec![PAIRING_FAILED, reason]));
        out.push(Action::Failed(reason));
    }

    /// The method for the device's IO capability (we display and ask yes
    /// or no).
    fn choose(sc: bool, their_io: u8, mitm: bool) -> Method {
        if !mitm {
            return Method::JustWorks;
        }
        match their_io {
            KEYBOARD_ONLY => Method::PasskeyShown,
            DISPLAY_YES_NO | KEYBOARD_DISPLAY if sc => Method::NumericComparison,
            KEYBOARD_DISPLAY => Method::PasskeyShown,
            DISPLAY_ONLY | DISPLAY_YES_NO | NO_INPUT_NO_OUTPUT => Method::JustWorks,
            _ => Method::JustWorks,
        }
    }

    /// A PDU from the device.
    pub fn receive(&mut self, pdu: &[u8], rng: &mut dyn FnMut() -> u64) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(&code) = pdu.first() else { return out };
        if code == PAIRING_FAILED {
            self.state = State::Failed;
            out.push(Action::Failed(pdu.get(1).copied().unwrap_or(UNSPECIFIED)));
            return out;
        }
        match (self.state, code) {
            (State::Response, PAIRING_RESPONSE) => {
                let Ok(pres) = <[u8; 7]>::try_from(pdu.get(..7).unwrap_or(&[])) else {
                    self.fail(UNSPECIFIED, &mut out);
                    return out;
                };
                self.pres = pres;
                if pres[4] < 7 {
                    self.fail(ENCRYPTION_KEY_SIZE, &mut out);
                    return out;
                }
                self.sc = pres[3] & SECURE_CONNECTIONS != 0;
                let mitm = pres[3] & MITM != 0 || self.preq[3] & MITM != 0;
                self.method = Self::choose(self.sc, pres[1], mitm);
                self.bond.secure_connections = self.sc;
                self.bond.authenticated = self.method != Method::JustWorks;
                // The keys the device hands out (with Secure Connections,
                // not its long term key: both sides derive it).
                self.expected = pres[6] & (ENC_KEY | ID_KEY) & self.preq[6];
                if self.sc {
                    self.expected &= !ENC_KEY;
                }
                if self.method == Method::PasskeyShown {
                    self.passkey = (rng() % 1_000_000) as u32;
                    out.push(Action::Show(self.passkey));
                }
                if self.sc {
                    match self.local_key {
                        Some(key) => self.send_key(key, &mut out),
                        None => {
                            self.state = State::LocalKey;
                            out.push(Action::LocalKey);
                        }
                    }
                } else {
                    // Legacy: the temporary key is the passkey (or zero).
                    self.na = random16(rng);
                    out.push(Action::Send(self.legacy_confirm()));
                    self.state = State::Confirm;
                }
            }
            (State::PeerKey, PUBLIC_KEY) => {
                let Ok(key) = <[u8; 64]>::try_from(pdu.get(1..65).unwrap_or(&[])) else {
                    self.fail(UNSPECIFIED, &mut out);
                    return out;
                };
                // Our own key reflected back is an attack.
                if Some(key) == self.local_key {
                    self.fail(DHKEY_CHECK_FAILED, &mut out);
                    return out;
                }
                self.peer_key = Some(key);
                out.push(Action::DhKey(key));
                self.state = State::Confirm;
                if self.method == Method::PasskeyShown {
                    self.passkey_round(rng, &mut out);
                }
            }
            (State::Confirm, PAIRING_CONFIRM) => {
                let Some(cb) = pdu.get(1..17) else {
                    self.fail(UNSPECIFIED, &mut out);
                    return out;
                };
                self.cb.copy_from_slice(cb);
                if self.sc && self.method != Method::PasskeyShown {
                    self.na = random16(rng);
                }
                out.push(Action::Send([&[PAIRING_RANDOM][..], &self.na].concat()));
                self.state = State::Random;
            }
            (State::Random, PAIRING_RANDOM) => {
                let Some(nb) = pdu.get(1..17) else {
                    self.fail(UNSPECIFIED, &mut out);
                    return out;
                };
                self.nb.copy_from_slice(nb);
                self.random(rng, &mut out);
            }
            (State::PeerCheck, DHKEY_CHECK) => {
                let expected = self.check(false);
                if pdu.get(1..17) != Some(&expected[..]) {
                    self.fail(DHKEY_CHECK_FAILED, &mut out);
                    return out;
                }
                self.state = State::Encryption;
                out.push(Action::Encrypt { ltk: self.bond.ltk, rand: 0, ediv: 0 });
            }
            (State::Keys, ENCRYPTION_INFORMATION) => {
                if let Some(ltk) = pdu.get(1..17) {
                    self.bond.ltk.copy_from_slice(ltk);
                }
            }
            (State::Keys, CENTRAL_IDENTIFICATION) => {
                if let (Some(ediv), Some(rand)) = (pdu.get(1..3), pdu.get(3..11)) {
                    self.bond.ediv = u16::from_le_bytes([ediv[0], ediv[1]]);
                    self.bond.rand = u64::from_le_bytes(rand.try_into().unwrap_or([0; 8]));
                }
                self.expected &= !ENC_KEY;
                self.keys_done(&mut out);
            }
            (State::Keys, IDENTITY_INFORMATION) => {
                if let Some(irk) = pdu.get(1..17) {
                    self.bond.irk = Some(irk.try_into().unwrap_or([0; 16]));
                }
            }
            (State::Keys, IDENTITY_ADDRESS_INFORMATION) => {
                if let (Some(&kind), Some(address)) = (pdu.get(1), pdu.get(2..8)) {
                    self.bond.identity = Some((kind, Address(address.try_into().unwrap_or([0; 6]))));
                }
                self.expected &= !ID_KEY;
                self.keys_done(&mut out);
            }
            (State::Keys, SIGNING_INFORMATION) => {}
            (State::Done | State::Failed, _) => {}
            // Out of order, or not something a central takes.
            _ => self.fail(UNSPECIFIED, &mut out),
        }
        out
    }

    fn send_key(&mut self, key: [u8; 64], out: &mut Vec<Action>) {
        self.state = State::PeerKey;
        out.push(Action::Send([&[PUBLIC_KEY][..], &key].concat()));
    }

    /// The adapter's public key (X then Y, little-endian).
    pub fn local_key(&mut self, key: [u8; 64]) -> Vec<Action> {
        self.local_key = Some(key);
        let mut out = Vec::new();
        if self.state == State::LocalKey {
            self.send_key(key, &mut out);
        }
        out
    }

    /// The adapter computed the Diffie-Hellman key (None: it could not).
    pub fn dhkey(&mut self, key: Option<[u8; 32]>) -> Vec<Action> {
        let mut out = Vec::new();
        match key {
            Some(key) => {
                self.dhkey = Some(key);
                self.send_check(&mut out);
            }
            None => self.fail(DHKEY_CHECK_FAILED, &mut out),
        }
        out
    }

    /// The user's answer to `Confirm`.
    pub fn answer(&mut self, yes: bool) -> Vec<Action> {
        let mut out = Vec::new();
        if self.state != State::UserConfirm {
            return out;
        }
        if !yes {
            self.fail(NUMERIC_COMPARISON_FAILED, &mut out);
            return out;
        }
        self.stage1 = true;
        self.state = State::Check;
        self.send_check(&mut out);
        out
    }

    /// The link is encrypted (or failed to be).
    pub fn encrypted(&mut self, on: bool) -> Vec<Action> {
        let mut out = Vec::new();
        if self.state != State::Encryption {
            return out;
        }
        if !on {
            self.state = State::Failed;
            out.push(Action::Failed(UNSPECIFIED));
            return out;
        }
        self.state = State::Keys;
        self.keys_done(&mut out);
        out
    }

    fn keys_done(&mut self, out: &mut Vec<Action>) {
        if self.expected == 0 {
            self.state = State::Done;
            out.push(Action::Done(self.bond.clone()));
        }
    }

    // ── Legacy pairing ──

    fn tk(&self) -> [u8; 16] {
        passkey_bytes(if self.method == Method::PasskeyShown { self.passkey } else { 0 })
    }

    fn legacy_confirm(&self) -> Vec<u8> {
        let c = crypto::c1(&self.tk(), &self.na, &self.preq, &self.pres, self.local.0, self.remote.0, &self.local.1 .0, &self.remote.1 .0);
        [&[PAIRING_CONFIRM][..], &c].concat()
    }

    // ── Secure Connections ──

    fn keys(&self) -> ([u8; 32], [u8; 32]) {
        (x(&self.local_key.unwrap_or([0; 64])), x(&self.peer_key.unwrap_or([0; 64])))
    }

    /// The passkey's bit for this round, as f4 takes it.
    fn passkey_z(&self) -> u8 {
        0x80 | ((self.passkey >> self.round) & 1) as u8
    }

    fn passkey_round(&mut self, rng: &mut dyn FnMut() -> u64, out: &mut Vec<Action>) {
        self.na = random16(rng);
        let (pka, pkb) = self.keys();
        let ca = crypto::f4(&pka, &pkb, &self.na, self.passkey_z());
        out.push(Action::Send([&[PAIRING_CONFIRM][..], &ca].concat()));
    }

    /// Both nonces are known: check the device's confirm value.
    fn random(&mut self, rng: &mut dyn FnMut() -> u64, out: &mut Vec<Action>) {
        if !self.sc {
            let c = crypto::c1(&self.tk(), &self.nb, &self.preq, &self.pres, self.local.0, self.remote.0, &self.local.1 .0, &self.remote.1 .0);
            if c != self.cb {
                return self.fail(CONFIRM_VALUE_FAILED, out);
            }
            let stk = crypto::s1(&self.tk(), &self.nb, &self.na);
            // Encrypted with the short term key, the device hands out its
            // long term key.
            self.state = State::Encryption;
            out.push(Action::Encrypt { ltk: stk, rand: 0, ediv: 0 });
            return;
        }
        let (pka, pkb) = self.keys();
        let z = if self.method == Method::PasskeyShown { self.passkey_z() } else { 0 };
        if crypto::f4(&pkb, &pka, &self.nb, z) != self.cb {
            return self.fail(CONFIRM_VALUE_FAILED, out);
        }
        match self.method {
            Method::PasskeyShown if self.round < 19 => {
                self.round += 1;
                self.state = State::Confirm;
                self.passkey_round(rng, out);
            }
            Method::NumericComparison => {
                self.state = State::UserConfirm;
                out.push(Action::Confirm(crypto::g2(&pka, &pkb, &self.na, &self.nb) % 1_000_000));
            }
            _ => {
                self.stage1 = true;
                self.state = State::Check;
                self.send_check(out);
            }
        }
    }

    /// Ea (ours, `true`) or Eb (the device's) for the DHKey check.
    fn check(&self, ours: bool) -> [u8; 16] {
        let r = if self.method == Method::PasskeyShown { passkey_bytes(self.passkey) } else { [0; 16] };
        let (a, b) = (a(self.local), a(self.remote));
        let io_a = [self.preq[1], self.preq[2], self.preq[3]];
        let io_b = [self.pres[1], self.pres[2], self.pres[3]];
        if ours {
            crypto::f6(&self.mackey, &self.na, &self.nb, &r, &io_a, &a, &b)
        } else {
            crypto::f6(&self.mackey, &self.nb, &self.na, &r, &io_b, &b, &a)
        }
    }

    fn send_check(&mut self, out: &mut Vec<Action>) {
        if self.state != State::Check || !self.stage1 {
            return;
        }
        let Some(dhkey) = self.dhkey else { return };
        let (mackey, ltk) = crypto::f5(&dhkey, &self.na, &self.nb, &a(self.local), &a(self.remote));
        self.mackey = mackey;
        self.bond.ltk = ltk;
        out.push(Action::Send([&[DHKEY_CHECK][..], &self.check(true)].concat()));
        self.state = State::PeerCheck;
    }
}

/// Whether a resolvable private address belongs to the device with this
/// identity resolving key.
pub fn resolves(irk: &[u8; 16], address: Address) -> bool {
    let b = address.0;
    // Resolvable: the top two bits are 01.
    if b[5] >> 6 != 0b01 {
        return false;
    }
    crypto::ah(irk, &[b[3], b[4], b[5]]) == [b[0], b[1], b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const CENTRAL: (u8, Address) = (0, Address([1, 2, 3, 4, 5, 6]));
    const DEVICE: (u8, Address) = (1, Address([0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xC6]));
    const KEY_A: [u8; 64] = [0xAA; 64];
    const KEY_B: [u8; 64] = [0xBB; 64];
    const DHKEY: [u8; 32] = [0xDD; 32];

    fn counter() -> impl FnMut() -> u64 {
        let mut n = 0u64;
        move || {
            n += 1;
            n * 0x0101_0101_0101_0101
        }
    }

    fn sent(actions: &[Action]) -> Vec<Vec<u8>> {
        actions.iter().filter_map(|a| if let Action::Send(p) = a { Some(p.clone()) } else { None }).collect()
    }

    fn response(io: u8, auth: u8) -> Vec<u8> {
        vec![PAIRING_RESPONSE, io, 0, auth, 16, 0, ENC_KEY | ID_KEY]
    }

    /// Our nonce in a Pairing Random we sent.
    fn nonce(actions: &[Action]) -> [u8; 16] {
        let p = sent(actions).into_iter().find(|p| p[0] == PAIRING_RANDOM).unwrap();
        p[1..17].try_into().unwrap()
    }

    /// The device's side of the identity keys.
    fn hand_out_identity(p: &mut Pairing, rng: &mut dyn FnMut() -> u64) -> Vec<Action> {
        let mut irk = vec![IDENTITY_INFORMATION];
        irk.extend_from_slice(&[0x77; 16]);
        assert!(p.receive(&irk, rng).is_empty());
        p.receive(&[IDENTITY_ADDRESS_INFORMATION, 0, 9, 8, 7, 6, 5, 4], rng)
    }

    #[test]
    fn the_request_asks_for_bonding_with_mitm_and_secure_connections() {
        let (_, action) = Pairing::start(CENTRAL, DEVICE);
        assert_eq!(action, Action::Send(vec![PAIRING_REQUEST, DISPLAY_YES_NO, 0, 0x0D, 16, 0, 3]));
    }

    #[test]
    fn methods_follow_the_io_capabilities() {
        assert_eq!(Pairing::choose(true, KEYBOARD_ONLY, true), Method::PasskeyShown);
        assert_eq!(Pairing::choose(true, NO_INPUT_NO_OUTPUT, true), Method::JustWorks);
        assert_eq!(Pairing::choose(true, DISPLAY_YES_NO, true), Method::NumericComparison);
        assert_eq!(Pairing::choose(false, DISPLAY_YES_NO, true), Method::JustWorks);
        assert_eq!(Pairing::choose(false, KEYBOARD_DISPLAY, true), Method::PasskeyShown);
        assert_eq!(Pairing::choose(true, KEYBOARD_ONLY, false), Method::JustWorks);
    }

    #[test]
    fn secure_connections_numeric_comparison() {
        let mut rng = counter();
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        // A device with a display and yes/no.
        let a = p.receive(&response(DISPLAY_YES_NO, BONDING | MITM | SECURE_CONNECTIONS), &mut rng);
        assert_eq!(a, [Action::LocalKey]);
        let a = p.local_key(KEY_A);
        assert_eq!(sent(&a), [[&[PUBLIC_KEY][..], &KEY_A].concat()]);
        let a = p.receive(&[&[PUBLIC_KEY][..], &KEY_B].concat(), &mut rng);
        assert_eq!(a, [Action::DhKey(KEY_B)]);
        assert!(p.dhkey(Some(DHKEY)).is_empty());
        // The device commits to its nonce, we send ours, it reveals.
        let nb = [0x5B; 16];
        let cb = crypto::f4(&x(&KEY_B), &x(&KEY_A), &nb, 0);
        let a = p.receive(&[&[PAIRING_CONFIRM][..], &cb].concat(), &mut rng);
        let na = nonce(&a);
        let a = p.receive(&[&[PAIRING_RANDOM][..], &nb].concat(), &mut rng);
        let number = crypto::g2(&x(&KEY_A), &x(&KEY_B), &na, &nb) % 1_000_000;
        assert_eq!(a, [Action::Confirm(number)]);
        // The user agrees: our check goes, the device's is verified.
        let a = p.answer(true);
        let (mackey, ltk) = crypto::f5(&DHKEY, &na, &nb, &super::a(CENTRAL), &super::a(DEVICE));
        let ea = crypto::f6(&mackey, &na, &nb, &[0; 16], &[DISPLAY_YES_NO, 0, 0x0D], &super::a(CENTRAL), &super::a(DEVICE));
        assert_eq!(sent(&a), [[&[DHKEY_CHECK][..], &ea].concat()]);
        let eb = crypto::f6(&mackey, &nb, &na, &[0; 16], &[DISPLAY_YES_NO, 0, BONDING | MITM | SECURE_CONNECTIONS], &super::a(DEVICE), &super::a(CENTRAL));
        let a = p.receive(&[&[DHKEY_CHECK][..], &eb].concat(), &mut rng);
        assert_eq!(a, [Action::Encrypt { ltk, rand: 0, ediv: 0 }]);
        // Encrypted: only the identity is handed out (the LTK is derived).
        assert!(p.encrypted(true).is_empty());
        let a = hand_out_identity(&mut p, &mut rng);
        let Some(Action::Done(bond)) = a.last() else { panic!("{a:?}") };
        assert_eq!(bond.ltk, ltk);
        assert!(bond.authenticated && bond.secure_connections);
        assert_eq!(bond.irk, Some([0x77; 16]));
        assert_eq!(bond.identity, Some((0, Address([9, 8, 7, 6, 5, 4]))));
        assert!(p.finished());
    }

    #[test]
    fn the_user_saying_no_fails_the_pairing() {
        let mut rng = counter();
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        p.local_key(KEY_A);
        p.receive(&response(KEYBOARD_DISPLAY, BONDING | MITM | SECURE_CONNECTIONS), &mut rng);
        p.receive(&[&[PUBLIC_KEY][..], &KEY_B].concat(), &mut rng);
        let nb = [0x5B; 16];
        p.receive(&[&[PAIRING_CONFIRM][..], &crypto::f4(&x(&KEY_B), &x(&KEY_A), &nb, 0)].concat(), &mut rng);
        p.receive(&[&[PAIRING_RANDOM][..], &nb].concat(), &mut rng);
        let a = p.answer(false);
        assert_eq!(a, [Action::Send(vec![PAIRING_FAILED, NUMERIC_COMPARISON_FAILED]), Action::Failed(NUMERIC_COMPARISON_FAILED)]);
    }

    #[test]
    fn secure_connections_passkey_takes_twenty_rounds() {
        let mut rng = counter();
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        p.local_key(KEY_A);
        // A keyboard: we show the passkey, the user types it there.
        let a = p.receive(&response(KEYBOARD_ONLY, BONDING | MITM | SECURE_CONNECTIONS), &mut rng);
        let Some(&Action::Show(passkey)) = a.first() else { panic!("{a:?}") };
        assert!(passkey < 1_000_000);
        assert_eq!(sent(&a)[0][0], PUBLIC_KEY);
        let mut a = p.receive(&[&[PUBLIC_KEY][..], &KEY_B].concat(), &mut rng);
        p.dhkey(Some(DHKEY));
        let nb = [0x42; 16];
        for round in 0..20u32 {
            // Our commitment for this bit, then the device's.
            let ours = sent(&a).into_iter().find(|s| s[0] == PAIRING_CONFIRM).unwrap();
            let z = 0x80 | ((passkey >> round) & 1) as u8;
            let a2 = p.receive(&[&[PAIRING_CONFIRM][..], &crypto::f4(&x(&KEY_B), &x(&KEY_A), &nb, z)].concat(), &mut rng);
            let na = nonce(&a2);
            assert_eq!(&ours[1..], crypto::f4(&x(&KEY_A), &x(&KEY_B), &na, z));
            a = p.receive(&[&[PAIRING_RANDOM][..], &nb].concat(), &mut rng);
        }
        // After the last round: our DHKey check.
        assert_eq!(sent(&a).last().unwrap()[0], DHKEY_CHECK);
        assert_eq!(p.method(), Method::PasskeyShown);
    }

    #[test]
    fn a_wrong_confirm_value_fails() {
        let mut rng = counter();
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        p.local_key(KEY_A);
        p.receive(&response(NO_INPUT_NO_OUTPUT, BONDING | SECURE_CONNECTIONS), &mut rng);
        p.receive(&[&[PUBLIC_KEY][..], &KEY_B].concat(), &mut rng);
        p.receive(&[&[PAIRING_CONFIRM][..], &[0; 16]].concat(), &mut rng);
        let a = p.receive(&[&[PAIRING_RANDOM][..], &[1; 16]].concat(), &mut rng);
        assert_eq!(a.last(), Some(&Action::Failed(CONFIRM_VALUE_FAILED)));
    }

    #[test]
    fn our_own_key_reflected_is_refused() {
        let mut rng = counter();
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        p.local_key(KEY_A);
        p.receive(&response(NO_INPUT_NO_OUTPUT, BONDING | SECURE_CONNECTIONS), &mut rng);
        let a = p.receive(&[&[PUBLIC_KEY][..], &KEY_A].concat(), &mut rng);
        assert_eq!(a.last(), Some(&Action::Failed(DHKEY_CHECK_FAILED)));
    }

    #[test]
    fn legacy_just_works_and_the_distributed_keys() {
        let mut rng = counter();
        let (mut p, preq) = Pairing::start(CENTRAL, DEVICE);
        let Action::Send(preq) = preq else { panic!() };
        // An older mouse: no Secure Connections.
        let pres = response(NO_INPUT_NO_OUTPUT, BONDING);
        let a = p.receive(&pres, &mut rng);
        let mconfirm = sent(&a)[0].clone();
        assert_eq!(mconfirm[0], PAIRING_CONFIRM);
        let tk = [0u8; 16];
        let srand = [0x33; 16];
        let preq: [u8; 7] = preq.try_into().unwrap();
        let pres: [u8; 7] = pres.try_into().unwrap();
        let sconfirm = crypto::c1(&tk, &srand, &preq, &pres, CENTRAL.0, DEVICE.0, &CENTRAL.1 .0, &DEVICE.1 .0);
        let a = p.receive(&[&[PAIRING_CONFIRM][..], &sconfirm].concat(), &mut rng);
        let mrand = nonce(&a);
        assert_eq!(&mconfirm[1..], crypto::c1(&tk, &mrand, &preq, &pres, CENTRAL.0, DEVICE.0, &CENTRAL.1 .0, &DEVICE.1 .0));
        let a = p.receive(&[&[PAIRING_RANDOM][..], &srand].concat(), &mut rng);
        assert_eq!(a, [Action::Encrypt { ltk: crypto::s1(&tk, &srand, &mrand), rand: 0, ediv: 0 }]);
        assert!(p.encrypted(true).is_empty());
        // Its long term key, then its identity.
        let mut info = vec![ENCRYPTION_INFORMATION];
        info.extend_from_slice(&[0x11; 16]);
        assert!(p.receive(&info, &mut rng).is_empty());
        let mut id = vec![CENTRAL_IDENTIFICATION, 0x34, 0x12];
        id.extend_from_slice(&0x0807060504030201u64.to_le_bytes());
        assert!(p.receive(&id, &mut rng).is_empty());
        let a = hand_out_identity(&mut p, &mut rng);
        let Some(Action::Done(bond)) = a.last() else { panic!("{a:?}") };
        assert_eq!((bond.ltk, bond.ediv, bond.rand), ([0x11; 16], 0x1234, 0x0807060504030201));
        assert!(!bond.authenticated && !bond.secure_connections);
    }

    #[test]
    fn the_device_refusing_ends_the_pairing() {
        let mut rng = counter();
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        assert_eq!(p.receive(&[PAIRING_FAILED, PAIRING_NOT_SUPPORTED], &mut rng), [Action::Failed(PAIRING_NOT_SUPPORTED)]);
        assert!(p.finished());
        // Short keys are refused.
        let (mut p, _) = Pairing::start(CENTRAL, DEVICE);
        let a = p.receive(&[PAIRING_RESPONSE, 3, 0, 1, 6, 0, 0], &mut rng);
        assert_eq!(a.last(), Some(&Action::Failed(ENCRYPTION_KEY_SIZE)));
    }

    #[test]
    fn resolvable_addresses_resolve_with_the_right_key() {
        let irk = [0x5A; 16];
        let prand = [0x01, 0x02, 0x43];
        let hash = crypto::ah(&irk, &prand);
        let address = Address([hash[0], hash[1], hash[2], prand[0], prand[1], prand[2]]);
        assert!(resolves(&irk, address));
        assert!(!resolves(&[0; 16], address));
        // Not a resolvable address (a static one).
        assert!(!resolves(&irk, Address([hash[0], hash[1], hash[2], 1, 2, 0xC3])));
    }
}
