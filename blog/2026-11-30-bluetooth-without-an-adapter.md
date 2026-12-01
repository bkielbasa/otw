---
title: "Writing a Bluetooth host with no Bluetooth adapter: sans-I/O, packet traces and SMP's byte-order trap"
date: 2026-11-30
issue: [13]
tags: [bluetooth, drivers, kernel, testing]
description: "How a sans-I/O Bluetooth host is tested with packet traces and published vectors, and how one byte-order rule keeps SMP's cryptography right."
---

OTW's kernel has a Bluetooth host stack: HCI over USB, L2CAP, Secure Simple
Pairing for classic devices, the Security Manager Protocol (SMP) with LE
Secure Connections and legacy pairing for LE devices, SDP, GATT, and HID
both classic (HIDP) and over LE (HOGP). Keyboards and mice paired over it
feed the same input path as USB and PS/2.

It was written without a Bluetooth adapter to test against. QEMU has no
emulated one, and the issue is honest about it: the stack has not yet been
tried with a real adapter, and that is tracked separately. This post is
about how you build something like that so that it is still checked, and
about the one place in SMP where it is easiest to be silently wrong.

## Sans-I/O: the whole host is pure

The host (`baremetal/src/bluetooth/`) is written **sans-I/O**: the HCI,
L2CAP, SMP, SDP, GATT and HIDP modules, the key store, the vendor firmware
parsers and the host itself take bytes in and give bytes out, and never
touch a USB endpoint. The kernel's USB class driver (an adapter is USB class
`E0/01/01`) moves those bytes: HCI commands on the control endpoint, events
on the interrupt endpoint, ACL data on the bulk endpoints, with packets put
together across transfers, one command at a time, and ACL flow control by
the adapter's buffer counts.

```mermaid
flowchart LR
    subgraph HOST["Bluetooth host: pure, bytes in and bytes out"]
        direction TB
        HCI["HCI"] --- L2CAP["L2CAP"]
        L2CAP --- SMP["SMP"]
        L2CAP --- SDP["SDP"]
        L2CAP --- GATT["GATT / HOGP"]
        L2CAP --- HIDP["HIDP"]
        KS["key store, firmware parsers"]
    end
    subgraph KERNEL["On bare metal"]
        USB["USB class driver E0/01/01"]
        AD["adapter"]
        USB -- "HCI commands: control endpoint" --> AD
        AD -- "events: interrupt endpoint" --> USB
        USB <-- "ACL data: bulk endpoints" --> AD
    end
    subgraph TESTS["On the build host"]
        TR["90 hand-built packet traces<br/>playing the device's side"]
    end
    HOST <-- bytes --> USB
    HOST <-- bytes --> TR
```

The kernel crate only builds for bare metal, so the test file
`tests/baremetal_bluetooth.rs` includes the same source files by path and
runs them on the build host:

```rust
#[path = "../baremetal/src/bluetooth/crypto.rs"]
mod crypto;
#[path = "../baremetal/src/bluetooth/firmware.rs"]
mod firmware;
...
```

Those tests are driven by **hand-built packet traces**: 90 of them, playing
the device's side of an exchange. SMP's own module says it directly: "Pure:
tested by playing the device's side."

## The adapter does the elliptic curve; the host does the rest

LE Secure Connections uses P-256 Diffie-Hellman. OTW does not implement
elliptic-curve arithmetic: modern controllers can generate a P-256 key pair
and compute the DH key on request, so the host asks the adapter for both.
Everything else is AES-based and lives in `crypto.rs`: AES-128, AES-CMAC
(RFC 4493), and SMP's functions built from them: `e`, `c1`, `s1`, `ah`,
`f4`, `f5`, `f6` and `g2`.

One small design choice there is worth copying. The AES S-box is not a
256-byte table pasted from a document; it is computed at compile time from
its definition (multiplicative inverse in GF(2^8), then the affine map), "so
that there is no hand-copied table to get wrong".

## The byte-order trap

The Bluetooth Core specification (Vol 3, Part H, 2.2) defines `f4`, `f5`,
`f6` and `g2` on **big-endian** numbers, and prints its sample data that
way. But every value that goes over the air in an SMP PDU or into an HCI
command is **little-endian**. AES and CMAC themselves are specified in yet
another convention: the FIPS-197 and RFC 4493 byte order, byte 0 first.

Getting this wrong does not crash. It produces a different, perfectly
plausible 128-bit value, and pairing fails at the confirm or DHKey check
step with nothing to say why.

OTW settles it once, in the module documentation, and keeps it everywhere:

```rust
//! Byte order. `aes128` and `aes_cmac` are the plain primitives and use the
//! byte order of FIPS-197 and RFC 4493: byte 0 of the key, block and result is
//! the first byte those documents print.
//!
//! Every SMP function (`e`, `c1`, `s1`, `ah`, `f4`, `f5`, `f6`, `g2`) instead
//! takes and returns values the way SMP PDUs and HCI commands carry them:
//! little-endian, least significant byte first. [...] the reversal is
//! done inside. A value received in a PDU can be passed in as it is, and a
//! result can be put into a PDU or an HCI command as it is.
```

The reversal lives in one helper, `cmac_le`, which reverses key and message,
runs CMAC in RFC order, and reverses the result.

```mermaid
flowchart LR
    IN["key and message<br/>little-endian, as in a PDU"] --> R1["reverse key<br/>reverse message"]
    R1 --> CMAC["aes_cmac<br/>RFC 4493 byte order"]
    CMAC --> R2["reverse result"]
    R2 --> OUT["result little-endian,<br/>ready for a PDU or HCI command"]
    subgraph SPEC["most significant byte first, as the specification prints its samples"]
        CMAC
    end
```

Addresses get the same
treatment: for `f5` and `f6` an address is 7 bytes, the little-endian
address followed by its type, which read as one little-endian 56-bit number
is the specification's `type || address`.

## Pinned to the published vectors

Every primitive is tested against published vectors:

- AES-128 against FIPS-197 (Appendix B and C.1);
- AES-CMAC against all four examples of RFC 4493 (empty, 16, 40 and 64
  bytes);
- `ah`, `c1`, `s1`, `f4`, `f5`, `f6` and `g2` against the Core
  specification's sample data (Vol 3, Part H, Appendix D), written
  little-endian as Linux's `smp.c` self-test has them.

For example, `g2` with the specification's sample keys and nonces must give
`0x2f9ed5ba`; the six digits shown to the user for numeric comparison are
that value modulo 1,000,000.

Because the tests pass the sample data in PDU order and expect PDU order
back, they check the byte-order convention as much as the arithmetic.

## The rest of the stack

From the commit (a43db83): vendor firmware loading for Realtek (epatch
files) and older Intel adapters (`.sfi` files) from
`C:\ProgramData\OTW\Bluetooth\firmware`; inquiry and LE scans; resolvable
private addresses; SDP to fetch a classic HID device's report descriptor;
HOGP over GATT (report map, report references, notifications, boot protocol
as fallback). Reports become the same set-1 scan codes and pointer moves as
USB and PS/2. Paired devices and their keys are kept in
`C:\ProgramData\OTW\Bluetooth\devices.txt`, so classic devices page back in
after a restart and LE ones are found by a background scan and reconnected.
Settings has a "Bluetooth & devices" page that handles each prompt kind: a
number to compare, a passkey to type on the keyboard, or just agreeing.

## What it teaches

- **Protocol stacks can be tested without the radio.** A sans-I/O design
  turns every state machine into a function of bytes, and recorded or
  hand-built traces become unit tests.
- **Pick one byte order per layer and write it down.** In SMP the
  specification's notation, the wire format and the AES standards all
  disagree; a single documented rule plus one reversing helper keeps the
  confusion in one place.
- **Generate tables from definitions where you can.** A computed S-box
  cannot contain a typo.
- **Say what has not been tested.** All of this is checked against
  specifications, not against a real adapter yet, and the project tracks
  that as its own issue.
