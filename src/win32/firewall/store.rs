//! The policy in the registry, where Windows keeps its own:
//!
//! - settings: DWORDs under `FirewallPolicy\StandardProfile`
//!   (`EnableFirewall`, `DefaultInboundAction`, `DefaultOutboundAction`
//!   (0 allow, 1 block), `DisableNotifications`, `DoNotAllowExceptions`);
//! - rules: rule strings (REG_SZ) under `FirewallPolicy\FirewallRules`,
//!   one value per rule.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::policy::{Action, Policy, Settings};
use super::rule_string;
use crate::win32::registry;

pub const POLICY_KEY: &str = registry::SHARED[0];
pub const PROFILE_KEY: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\StandardProfile";
pub const RULES_KEY: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\FirewallRules";

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;

/// A registry value: name, type, data (strings without their terminator).
pub type Value = (String, u32, Vec<u8>);

fn dword(values: &[Value], name: &str) -> Option<u32> {
    values
        .iter()
        .find(|(n, kind, data)| n.eq_ignore_ascii_case(name) && *kind == REG_DWORD && data.len() >= 4)
        .map(|(_, _, data)| u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

fn action(value: u32) -> Action {
    if value == 0 {
        Action::Allow
    } else {
        Action::Block
    }
}

/// The settings from `StandardProfile`'s values; what is missing is
/// Windows' default (on, block in, allow out, notify).
pub fn settings_from_values(values: &[Value]) -> Settings {
    let default = Settings::default();
    Settings {
        enabled: dword(values, "EnableFirewall").map_or(default.enabled, |v| v != 0),
        default_inbound: dword(values, "DefaultInboundAction").map_or(default.default_inbound, action),
        default_outbound: dword(values, "DefaultOutboundAction").map_or(default.default_outbound, action),
        block_all_inbound: dword(values, "DoNotAllowExceptions").map_or(default.block_all_inbound, |v| v != 0),
        notify: dword(values, "DisableNotifications").map_or(default.notify, |v| v == 0),
    }
}

/// `StandardProfile`'s values for the settings.
pub fn settings_to_values(settings: &Settings) -> [(&'static str, u32); 5] {
    let action = |a: Action| u32::from(a == Action::Block);
    [
        ("EnableFirewall", u32::from(settings.enabled)),
        ("DefaultInboundAction", action(settings.default_inbound)),
        ("DefaultOutboundAction", action(settings.default_outbound)),
        ("DisableNotifications", u32::from(!settings.notify)),
        ("DoNotAllowExceptions", u32::from(settings.block_all_inbound)),
    ]
}

/// The policy from the values of its two keys. Rule strings this
/// firewall cannot read are left out (and left alone in the registry).
pub fn policy_from_values(profile: &[Value], rules: &[Value]) -> Policy {
    Policy {
        settings: settings_from_values(profile),
        rules: rules
            .iter()
            .filter(|(_, kind, _)| *kind == REG_SZ || *kind == 2)
            .filter_map(|(name, _, data)| rule_string::parse(name, &String::from_utf8_lossy(data)))
            .collect(),
    }
}

/// What to write to `FirewallRules` to hold `policy`'s rules when it
/// holds `existing`: values to set, and values to delete (rules removed).
/// Values that are not rules this firewall reads stay.
pub fn rule_changes(policy: &Policy, existing: &[Value]) -> (Vec<(String, String)>, Vec<String>) {
    let mut set = Vec::new();
    for rule in &policy.rules {
        let text = rule_string::write(rule);
        let same = existing
            .iter()
            .any(|(name, _, data)| name.eq_ignore_ascii_case(&rule.id) && data.as_slice() == text.as_bytes());
        if !same {
            set.push((rule.id.clone(), text));
        }
    }
    let delete = existing
        .iter()
        .filter(|(name, kind, data)| {
            (*kind == REG_SZ || *kind == 2)
                && rule_string::parse(name, &String::from_utf8_lossy(data)).is_some()
                && !policy.rules.iter().any(|r| r.id.eq_ignore_ascii_case(name))
        })
        .map(|(name, _, _)| name.clone())
        .collect();
    (set, delete)
}

/// Where the policy is kept.
pub trait PolicyStore {
    fn load(&self) -> Policy;
    fn save(&mut self, policy: &Policy);
    /// Changes when the policy may have changed (saved by anyone).
    fn generation(&self) -> u64 {
        0
    }
}

/// The policy in the registry (every process sees a change at once).
#[derive(Clone, Copy, Debug, Default)]
pub struct RegistryStore;

impl PolicyStore for RegistryStore {
    fn load(&self) -> Policy {
        policy_from_values(&registry::values(PROFILE_KEY), &registry::values(RULES_KEY))
    }

    fn save(&mut self, policy: &Policy) {
        let existing = registry::values(PROFILE_KEY);
        for (name, value) in settings_to_values(&policy.settings) {
            if dword(&existing, name) != Some(value) {
                registry::set(PROFILE_KEY, name, REG_DWORD, &value.to_le_bytes());
            }
        }
        registry::create_key(RULES_KEY);
        let (set, delete) = rule_changes(policy, &registry::values(RULES_KEY));
        for name in delete {
            registry::delete_value(RULES_KEY, &name);
        }
        for (name, text) in set {
            registry::set_string(RULES_KEY, &name, text.as_bytes());
        }
        super::forget_cached(policy);
    }

    fn generation(&self) -> u64 {
        registry::shared_generation()
    }
}

/// A policy kept in memory (tests, and callers that save elsewhere).
#[derive(Clone, Debug, Default)]
pub struct MemoryStore {
    pub policy: Policy,
    pub saves: usize,
}

impl PolicyStore for MemoryStore {
    fn load(&self) -> Policy {
        self.policy.clone()
    }

    fn save(&mut self, policy: &Policy) {
        self.policy = policy.clone();
        self.saves += 1;
    }

    fn generation(&self) -> u64 {
        self.saves as u64
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::policy::{Direction, Rule};
    use super::*;

    fn dword_value(name: &str, value: u32) -> Value {
        (name.into(), REG_DWORD, value.to_le_bytes().to_vec())
    }

    fn sz_value(name: &str, text: &str) -> Value {
        (name.into(), REG_SZ, text.as_bytes().to_vec())
    }

    #[test]
    fn settings_use_windows_values_and_defaults() {
        assert_eq!(settings_from_values(&[]), Settings::default());
        let settings = settings_from_values(&[
            dword_value("EnableFirewall", 0),
            dword_value("DefaultInboundAction", 0),
            dword_value("DefaultOutboundAction", 1),
            dword_value("DisableNotifications", 1),
            dword_value("DoNotAllowExceptions", 1),
        ]);
        assert_eq!(
            settings,
            Settings { enabled: false, default_inbound: Action::Allow, default_outbound: Action::Block, block_all_inbound: true, notify: false }
        );
        // Not a DWORD: the default.
        assert!(settings_from_values(&[sz_value("EnableFirewall", "0")]).enabled);
    }

    #[test]
    fn settings_round_trip_through_values() {
        for settings in [
            Settings::default(),
            Settings { enabled: false, default_inbound: Action::Allow, default_outbound: Action::Block, block_all_inbound: true, notify: false },
        ] {
            let values: Vec<Value> = settings_to_values(&settings).iter().map(|(n, v)| dword_value(n, *v)).collect();
            assert_eq!(settings_from_values(&values), settings);
        }
        assert_eq!(settings_to_values(&Settings::default())[1], ("DefaultInboundAction", 1));
    }

    #[test]
    fn rules_load_from_their_values() {
        let policy = policy_from_values(
            &[],
            &[
                sz_value("{A}", "v2.10|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort=80|App=C:\\A.EXE|Name=A|"),
                sz_value("{B}", "not a rule"),
                dword_value("{C}", 1),
            ],
        );
        assert_eq!(policy.rules.len(), 1);
        assert_eq!(policy.rules[0].id, "{A}");
        assert_eq!(policy.rules[0].program.as_deref(), Some("C:\\A.EXE"));
    }

    #[test]
    fn saving_writes_only_what_changed_and_keeps_foreign_values() {
        let kept = Rule::for_program("{A}", "A", "C:\\A.EXE", Direction::In, Action::Allow);
        let changed = Rule::for_program("{B}", "B", "C:\\B.EXE", Direction::In, Action::Block);
        let existing = vec![
            sz_value("{A}", &rule_string::write(&kept)),
            sz_value("{B}", "v2.10|Action=Allow|Active=TRUE|Dir=In|App=C:\\B.EXE|Name=B|"),
            sz_value("{Gone}", "v2.10|Action=Allow|Active=TRUE|Dir=Out|Name=Gone|"),
            sz_value("{Foreign}", "something else"),
        ];
        let policy = Policy { settings: Settings::default(), rules: vec![kept, changed.clone()] };
        let (set, delete) = rule_changes(&policy, &existing);
        assert_eq!(set, vec![("{B}".to_string(), rule_string::write(&changed))]);
        assert_eq!(delete, vec!["{Gone}".to_string()]);
        // Loading what was written gives the policy back.
        let mut after: Vec<Value> = existing.into_iter().filter(|(n, ..)| !delete.contains(n) && !set.iter().any(|(s, _)| s == n)).collect();
        after.extend(set.iter().map(|(n, t)| sz_value(n, t)));
        let mut loaded = policy_from_values(&[], &after);
        loaded.rules.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(loaded, policy);
    }
}
