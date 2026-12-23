---
title: "A TCP stack that shrinks its own receive window by rounding, then panics on the data it allowed"
date: 2026-12-23
issue: [1755]
tags: [networking, kernel, rust, debugging, testing]
description: "With window scaling, smoltcp 0.12 can advertise a right edge a few bytes lower than the one before, still accepts data up to the end of its buffer, and then panics on an unchecked sequence-number subtraction. A well-behaved server is enough to trigger it. The fix lives in the device layer, without patching the crate."
---

## The symptom

A 93 MiB HTTPS download on a real laptop stopped the whole operating system
at about 80 %:

```
panicked at smoltcp-0.12.0/src/wire/tcp.rs:81:13:
attempt to subtract sequence numbers with underflow

#5 <smoltcp::socket::tcp::Socket>::window_to_update
#6 <otw_kernel::net::Stack>::poll
```

The kernel uses [smoltcp](https://github.com/smoltcp-rs/smoltcp) as its
TCP/IP stack and aborts on panic, so one arithmetic check in a library took
the machine down. It had never happened in a virtual machine, and the
download had been running for over a minute.

## Where the subtraction is

Every poll, the socket asks whether it should send a window update. To
decide, it works out how much of the window it last advertised is still
unused:

```rust
fn last_scaled_window(&self) -> Option<u16> {
    let last_ack = self.remote_last_ack?;
    let next_ack = self.remote_seq_no + self.rx_buffer.len();
    let last_win = (self.remote_last_win as usize) << self.remote_win_shift;
    let last_win_adjusted = last_ack + last_win - next_ack;   // panics if negative
    ...
}
```

`last_ack + last_win` is the right edge of the window the peer was last
told about. `next_ack` is how far data has really arrived. Sequence-number
subtraction in smoltcp panics when the result would be negative, on the
assumption that data can never arrive beyond the advertised edge.

That assumption is wrong in 0.12, for two independent reasons.

## Reason one: data is accepted against the buffer, not the advertised edge

When a segment arrives, 0.12 accepts it if it fits in the free room of the
receive buffer. It does not compare against the edge it last advertised. As
long as the advertised edge only ever moves right, the two are the same
thing. They stop being the same the moment the advertised edge moves left.

## Reason two: window scaling moves the edge left by itself

The kernel's receive buffer is 256 KiB, so smoltcp negotiates a window shift
of 3: the 16-bit window field counts units of 8 bytes. The field is
`(capacity - len) >> 3`, rounded **down**. So the edge the peer sees is not
"start of buffer plus capacity" but that minus up to 7 bytes, depending on
how many bytes are in the buffer modulo 8.

Without TCP timestamps a full segment carries 1460 bytes, and
1460 ≡ 4 (mod 8). Take a buffer whose fill is a multiple of 8, so the
advertised edge is exactly the end of the buffer. One more segment arrives,
nothing is read in between, and the next ACK advertises an edge **4 bytes
lower** than the previous one.

The sender did nothing wrong: it was told it may send up to the old edge, and
it does. The segment that fills those last bytes fits in the buffer, so 0.12
accepts it. Now `next_ack` is 4 bytes past `last_ack + last_win`, and the next
poll panics.

```mermaid
sequenceDiagram
    participant S as Server
    participant T as smoltcp 0.12 (shift 3)
    Note over T: buffer 262144, fill ≡ 0 (mod 8)
    T->>S: ACK, window → right edge = E
    S->>T: 4 bytes
    Note over T: free room no longer a multiple of 8,<br/>window field rounds down
    T->>S: ACK, window → right edge = E − 4
    S->>T: data up to E (allowed by the first ACK)
    Note over T: fits the buffer: accepted<br/>next_ack = E, last edge = E − 4
    Note over T: poll: (E − 4) − E → panic
```

It needs the window to be nearly full, which means the program reads more
slowly than the network delivers. That is why it showed up late in a long
download on real hardware and never in short tests.

A second route reaches the same state: out-of-order data accepted under an
older, higher edge, which becomes contiguous when a hole fills after the
edge has moved down.

## Making it deterministic

A panic that needs a minute of real download is not something to debug on
the laptop. Driven directly with constructed segments, the library
reproduces it in four steps: fill the buffer to 1000 bytes short of
capacity in multiples of 8, send 4 bytes, let it ACK, send the remaining
996. The result is exactly the message from the laptop.

A randomised transfer (16 MB, random segment sizes, 2 % loss, reads at
random moments) hit it in two runs out of four. So this is not a rare
corner: any slow reader behind a scaled window is exposed.

## Upstream

| Version | State |
|---|---|
| 0.12.0 | accepts data up to the buffer's end; panics as above |
| 0.13.0 | rejects bytes outside the advertised window, which closes the first route; the unchecked subtraction is still there and the out-of-order route can still reach it |
| 0.14.0 | same as 0.13 for this code |
| main | the subtraction saturates; not in a release at the time of writing |

Updating was not a quick way out either: the newer releases need a newer
compiler edition and pull in new dependency versions, and they do not fully
close it.

## The fix: enforce the advertised window below the stack

The fields involved are private, so the caller cannot check them before
polling, and a kernel cannot catch the panic. But the stack sits on a device
trait the kernel implements, and every frame in both directions passes
through it. That is enough:

* on **transmit**, read each outgoing TCP header and remember, per
  connection, the highest ACK and the right edge it advertises (taking the
  shift from the SYN or SYN|ACK);
* on **receive**, drop any segment whose data would end beyond that edge. A
  segment that starts after the last ACK must also end `2^shift − 1` bytes
  short of the edge, because a later ACK may legitimately pull the edge back
  that far.

A dropped segment costs nothing but a retransmission: the sender resends it
once a window update arrives after the program reads. In the same
randomised transfers the guard dropped between 0 and 10 segments per 16 MB
and the data arrived intact, with no panic.

This is also the containment. Whatever a remote host sends, honest or
hostile, data beyond the advertised window never reaches the code that
cannot cope with it.

## What it teaches

* **A scaled window is quantised, and rounding down can move the edge
  left.** RFC 7323 tells receivers not to shrink the window for exactly
  this reason. If you compute the field as `free >> shift`, either round the
  free room so the edge never retreats or accept data against the edge you
  advertised, not against your buffer.
* **"Cannot be negative" needs a reason that survives the other end.**
  Unchecked arithmetic on values influenced by a peer is a remote crash in
  an abort-on-panic system. Saturate, or reject the input first.
* **You can fix a library from underneath.** When its state is private and
  you cannot patch or update it, the layer below it sees every packet. A
  small, pure filter there is testable on its own.
* **Read the stack trace before theorising about the hardware.** The first
  failure on a new network card invites blaming the driver. The trace
  pointed at pure protocol arithmetic, and the reproduction needed no
  hardware at all.
* **Slow readers are a test case.** Most network tests read as fast as
  they can, so the window never fills. A test that reads at awkward moments
  found this in seconds.
