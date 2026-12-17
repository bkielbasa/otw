//! When a card may ask DHCP for a lease (#41).
//!
//! The kernel starts its TCP/IP stack before drive C: is read, so the
//! card's saved settings (`Tcpip\Parameters\Interfaces\{guid}`) reach it
//! only when the library applies them at the start of the desktop
//! (`netcfg::start`). Until then DHCP is held: a card the user set by hand
//! never asks for a lease it would not use (a lease on a network whose
//! DHCP server conflicts or is absent), and one set to DHCP asks as soon
//! as its settings are known.

/// What decides whether the DHCP client runs.
#[derive(Debug)]
pub struct DhcpHold {
    /// The saved settings have been applied (or found to need no change).
    settings_applied: bool,
    /// The addresses come from DHCP (else they were set by hand).
    automatic: bool,
}

impl DhcpHold {
    /// At start-up: nothing is known of the settings, so DHCP is held.
    pub const fn new() -> Self {
        Self { settings_applied: false, automatic: true }
    }

    /// The addresses are set by hand (`automatic` false) or by DHCP.
    pub fn set_automatic(&mut self, automatic: bool) {
        self.automatic = automatic;
    }

    /// The saved settings have been applied: DHCP is no longer held for
    /// them.
    pub fn settings_applied(&mut self) {
        self.settings_applied = true;
    }

    /// Whether the saved settings are known (applied): before, a card
    /// sends nothing, a DHCPINFORM (#638) included.
    pub fn settings_known(&self) -> bool {
        self.settings_applied
    }

    /// Whether the DHCP client runs (and sends its requests) now.
    pub fn runs(&self) -> bool {
        self.settings_applied && self.automatic
    }
}

#[cfg(test)]
mod tests {
    use super::DhcpHold;

    #[test]
    fn dhcp_is_held_until_the_saved_settings_are_applied() {
        let hold = DhcpHold::new();
        assert!(!hold.runs(), "the stack starts before drive C: is read");
    }

    #[test]
    fn a_card_set_by_hand_never_asks_for_a_lease() {
        let mut hold = DhcpHold::new();
        // The library applies the saved static settings, then says it is done.
        hold.set_automatic(false);
        assert!(!hold.runs());
        hold.settings_applied();
        assert!(!hold.runs());
    }

    #[test]
    fn a_card_set_to_dhcp_asks_once_its_settings_are_known() {
        let mut hold = DhcpHold::new();
        assert!(!hold.settings_known(), "no DHCPINFORM either (#638)");
        hold.settings_applied();
        assert!(hold.runs());
        assert!(hold.settings_known());
    }

    #[test]
    fn settings_changed_later_start_and_stop_the_client() {
        let mut hold = DhcpHold::new();
        hold.set_automatic(false);
        hold.settings_applied();
        hold.set_automatic(true);
        assert!(hold.runs(), "back to DHCP in Settings");
        hold.set_automatic(false);
        assert!(!hold.runs(), "an address set by hand");
    }
}
