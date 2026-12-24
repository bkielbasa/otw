//! The Network page of the Settings window, in five tabs: the card's
//! status; its addresses (automatic or set by hand) and name servers;
//! DNS over HTTPS for each name server (#526); the computer's name, the
//! hosts file and the DNS cache; the proxy.
//!
//! The addresses, DNS over HTTPS, the computer's name and the hosts file are the
//! computer's: they change once an administrator agreed ("Change
//! settings"). The proxy is the user's own (and, with an administrator's
//! rights, WinHTTP's default too); anyone may flush the DNS cache. The
//! page changes nothing itself: it gives [`Outcome`]s for the shell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::Draw;

use std::net::Ipv4Addr;

use super::form::{self, BUTTON_H, FIELD_H};
use super::{fit, Edit, Key, Mods};
use crate::platform::netcard::{CardConfig, CardStatus};
use crate::win32::gfx::Rect;
use crate::win32::netcfg::doh::{CardSetting, Mode as DohMode};
use crate::win32::netcfg::{self, ncsi::Connectivity, proxy::ProxySettings, Settings};
use crate::win32::theme;
use crate::win32::user::Painter;

const ROW: i32 = 22;
const LABEL: i32 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Status,
    Addresses,
    Dns,
    Names,
    Proxy,
}

pub const TABS: [Tab; 5] = [Tab::Status, Tab::Addresses, Tab::Dns, Tab::Names, Tab::Proxy];

impl Tab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Status => "Status",
            Self::Addresses => "Addresses",
            Self::Dns => "DNS",
            Self::Names => "Names",
            Self::Proxy => "Proxy",
        }
    }
}

/// The text fields, by what they hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Mask,
    Gateway,
    Dns1,
    Dns2,
    Suffix,
    Name,
    Server,
    Bypass,
    Script,
    /// The DNS tab's templates, for the preferred and the alternate server.
    Doh1,
    Doh2,
}

const FIELDS: usize = 12;

/// The DNS tab's choices for a server, as Settings words them.
pub const DOH_CHOICES: [(DohMode, &str); 3] = [(DohMode::Off, "Off"), (DohMode::On, "On"), (DohMode::OnWithFallback, "On, plain if it fails")];

/// How the proxy is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProxyMode {
    None,
    Manual,
    Script,
}

/// What a click or key asks the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Unlock,
    /// Keep and apply card `index`'s settings.
    Apply(usize, Settings),
    Rename(String),
    EditHosts,
    FlushDns,
    SaveProxy(ProxySettings),
    /// Keep DNS over HTTPS for the first card's name servers.
    SaveDoh(Vec<(Ipv4Addr, CardSetting)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Unlock,
    Tab(Tab),
    Dhcp(bool),
    DnsAuto(bool),
    Field(Field),
    /// Server `0` or `1`'s DNS-over-HTTPS choice.
    Doh(usize, DohMode),
    Apply,
    Rename,
    EditHosts,
    FlushDns,
    Proxy(ProxyMode),
    /// "Automatically detect settings" (WPAD, #528).
    AutoDetect,
    SaveProxy,
}

/// The proxy tab's switch.
pub const AUTO_DETECT_LABEL: &str = "Automatically detect settings";

pub struct Page {
    pub rect: Rect,
    pub unlocked: bool,
    pub tab: Tab,
    pub cards: Vec<CardStatus>,
    /// The first card's settings as kept, and as being edited.
    pub settings: Settings,
    pub dhcp: bool,
    pub dns_auto: bool,
    pub proxy: ProxyMode,
    /// "Automatically detect settings": WPAD's script first, whatever the
    /// mode (Windows keeps it beside the other settings).
    pub auto_detect: bool,
    pub fields: Vec<Edit>,
    pub focus: Option<Field>,
    pub computer: String,
    /// Entries in the hosts file, and names in the DNS cache.
    pub hosts: usize,
    pub cached: usize,
    pub message: Option<(String, bool)>,
    /// The DNS tab: the first card's name servers (two at most), how each
    /// is asked, and the template each has on the DoH list.
    pub doh_servers: Vec<Ipv4Addr>,
    pub doh: [DohMode; 2],
    pub doh_listed: [Option<String>; 2],
    /// What the internet check (`netcfg::ncsi`) last found (#1698: the
    /// taskbar said "connected" while nothing past the router answered).
    pub internet: Connectivity,
}

fn field_index(field: Field) -> usize {
    field as usize
}

fn text_of(address: Option<Ipv4Addr>) -> String {
    address.map(|a| a.to_string()).unwrap_or_default()
}

/// A typed address: None when empty, Err when it is not one.
fn address(text: &str, what: &str) -> Result<Option<Ipv4Addr>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse().map(Some).map_err(|_| format!("The {what} \"{text}\" is not an address (four numbers with dots)."))
}

impl Page {
    pub fn new(rect: Rect, unlocked: bool) -> Self {
        Self {
            rect,
            unlocked,
            tab: Tab::Status,
            cards: Vec::new(),
            settings: Settings::default(),
            dhcp: true,
            dns_auto: true,
            proxy: ProxyMode::None,
            auto_detect: false,
            fields: vec![Edit::default(); FIELDS],
            focus: None,
            computer: String::new(),
            hosts: 0,
            cached: 0,
            message: None,
            doh_servers: Vec::new(),
            doh: [DohMode::Off; 2],
            doh_listed: [None, None],
            internet: Connectivity::Unknown,
        }
    }

    /// The internet check's answer now; whether it changed.
    pub fn set_internet(&mut self, internet: Connectivity) -> bool {
        let changed = internet != self.internet;
        self.internet = internet;
        changed
    }

    /// The DNS tab as the card has it: each name server, its own setting
    /// (None: none) and the template on the list for it. A template field
    /// starts with the card's own template, else the listed one.
    pub fn show_doh(&mut self, servers: Vec<(Ipv4Addr, Option<CardSetting>, Option<String>)>) {
        self.doh_servers.clear();
        self.doh = [DohMode::Off; 2];
        self.doh_listed = [None, None];
        for (i, (server, setting, listed)) in servers.into_iter().take(2).enumerate() {
            self.doh_servers.push(server);
            self.doh[i] = setting.as_ref().map_or(DohMode::Off, |s| s.mode);
            let text = setting.and_then(|s| s.template).or_else(|| listed.clone()).unwrap_or_default();
            self.set_field([Field::Doh1, Field::Doh2][i], &text);
            self.doh_listed[i] = listed;
        }
    }

    /// What the DNS tab says for each server, or why it cannot be kept.
    /// A template as listed is the automatic one (kept as none of its own).
    pub fn typed_doh(&self) -> Result<Vec<(Ipv4Addr, CardSetting)>, String> {
        if self.doh_servers.is_empty() {
            return Err("The card has no name servers yet.".into());
        }
        let mut out = Vec::new();
        for (i, &server) in self.doh_servers.iter().enumerate() {
            let mode = self.doh[i];
            let text = self.field([Field::Doh1, Field::Doh2][i]).text.trim().to_string();
            let template = match mode {
                DohMode::Off => None,
                _ if text.is_empty() || Some(&text) == self.doh_listed[i].as_ref() => {
                    if self.doh_listed[i].is_none() {
                        return Err(format!("Type the DNS-over-HTTPS template of {server} (https://...)."));
                    }
                    None
                }
                _ if netcfg::doh::Template::parse(&text).is_none() => return Err(format!("{text} is not an https:// address.")),
                _ => Some(text),
            };
            out.push((server, CardSetting { mode, template }));
        }
        Ok(out)
    }

    pub fn field(&self, field: Field) -> &Edit {
        &self.fields[field_index(field)]
    }

    fn set_field(&mut self, field: Field, text: &str) {
        self.fields[field_index(field)] = Edit::new(text, false);
    }

    /// What the computer has now: the cards, the first card's settings
    /// (the fields show them, or what the card has from DHCP), the name,
    /// the proxy.
    pub fn show(&mut self, cards: Vec<CardStatus>, settings: Settings, computer: &str, proxy: &ProxySettings) {
        let card = cards.first().cloned().unwrap_or_default();
        self.dhcp = settings.config.dhcp;
        self.dns_auto = settings.config.dns.is_empty();
        let (address, prefix) = settings.config.address.or(card.address).map_or((None, None), |(a, p)| (Some(a), Some(p)));
        self.set_field(Field::Address, &text_of(address));
        self.set_field(Field::Mask, &text_of(prefix.map(netcfg::mask)));
        self.set_field(Field::Gateway, &text_of(settings.config.gateway.or(card.gateway)));
        let dns = if self.dns_auto { card.dns.clone() } else { settings.config.dns.clone() };
        self.set_field(Field::Dns1, &text_of(dns.first().copied()));
        self.set_field(Field::Dns2, &text_of(dns.get(1).copied()));
        self.set_field(Field::Suffix, &settings.suffix);
        self.set_field(Field::Name, computer);
        self.proxy = if proxy.enabled && proxy.server.is_some() {
            ProxyMode::Manual
        } else if proxy.autoconfig.is_some() {
            ProxyMode::Script
        } else {
            ProxyMode::None
        };
        self.auto_detect = proxy.auto_detect;
        self.set_field(Field::Server, proxy.server.as_deref().unwrap_or(""));
        self.set_field(Field::Bypass, proxy.bypass.as_deref().unwrap_or(""));
        self.set_field(Field::Script, proxy.autoconfig.as_deref().unwrap_or(""));
        self.computer = computer.to_string();
        self.settings = settings;
        self.cards = cards;
        self.focus = None;
    }

    /// The card's state only (each moment), the fields as they are.
    pub fn refresh(&mut self, cards: Vec<CardStatus>, cached: usize) -> bool {
        let changed = cards != self.cards || cached != self.cached;
        self.cards = cards;
        self.cached = cached;
        changed
    }

    /// The settings the Addresses tab's fields say, or why they cannot be.
    pub fn typed_settings(&self) -> Result<Settings, String> {
        let get = |f: Field| self.field(f).text.clone();
        let mut config = CardConfig { dhcp: self.dhcp, ..CardConfig::default() };
        if !self.dhcp {
            let ip = address(&get(Field::Address), "address")?.ok_or("Type the computer's address.")?;
            let mask = address(&get(Field::Mask), "subnet mask")?.ok_or("Type the subnet mask (such as 255.255.255.0).")?;
            let prefix = netcfg::prefix(mask).ok_or(format!("{mask} is not a subnet mask."))?;
            config.address = Some((ip, prefix));
            config.gateway = address(&get(Field::Gateway), "gateway")?;
        }
        if !self.dns_auto {
            for field in [Field::Dns1, Field::Dns2] {
                if let Some(server) = address(&get(field), "name server")? {
                    config.dns.push(server);
                }
            }
            if config.dns.is_empty() {
                return Err("Type a name server, or let DHCP give them.".into());
            }
        }
        let settings = Settings { config, suffix: get(Field::Suffix).trim().to_string() };
        settings.check()?;
        Ok(settings)
    }

    pub fn typed_proxy(&self) -> Result<ProxySettings, String> {
        let value = |f: Field| Some(self.field(f).text.trim().to_string()).filter(|t| !t.is_empty());
        let settings = match self.proxy {
            ProxyMode::None => ProxySettings::default(),
            ProxyMode::Manual => ProxySettings { enabled: true, server: value(Field::Server), bypass: value(Field::Bypass), ..ProxySettings::default() },
            ProxyMode::Script => ProxySettings { autoconfig: value(Field::Script).or_else(|| Some(String::new())), ..ProxySettings::default() },
        };
        let settings = ProxySettings { auto_detect: self.auto_detect, ..settings };
        if self.proxy == ProxyMode::Script && settings.autoconfig.as_deref() == Some("") {
            return Err("Type the setup script's address.".into());
        }
        settings.check()?;
        Ok(settings)
    }

    // ── Layout ───────────────────────────────────────────────────────────

    fn left(&self) -> i32 {
        self.rect.left + 18
    }

    fn top(&self) -> i32 {
        self.rect.top + 14
    }

    pub fn unlock_rect(&self) -> Rect {
        Rect::sized(self.rect.right - 18 - 150, self.top(), 150, BUTTON_H)
    }

    pub fn tab_rect(&self, tab: Tab) -> Rect {
        let index = TABS.iter().position(|&t| t == tab).unwrap_or(0) as i32;
        Rect::sized(self.left() + index * 98, self.top() + 44, 92, BUTTON_H)
    }

    /// Where a tab's content starts.
    fn body(&self) -> i32 {
        self.top() + 44 + BUTTON_H + 22
    }

    fn field_left(&self) -> i32 {
        self.left() + LABEL
    }

    /// Row `n` of a tab's form.
    fn form_row(&self, n: i32) -> i32 {
        self.body() + n * (FIELD_H + 8)
    }

    pub fn choice_rect(&self, row: i32, second: bool, width: i32) -> Rect {
        Rect::sized(self.field_left() + if second { width + 6 } else { 0 }, self.form_row(row), width, BUTTON_H)
    }

    pub fn field_rect(&self, field: Field) -> Option<Rect> {
        let width = (self.rect.right - 18 - self.field_left()).min(260);
        let row = match (self.tab, field) {
            (Tab::Addresses, Field::Address) => 1,
            (Tab::Addresses, Field::Mask) => 2,
            (Tab::Addresses, Field::Gateway) => 3,
            (Tab::Addresses, Field::Dns1) => 5,
            (Tab::Addresses, Field::Dns2) => 6,
            (Tab::Addresses, Field::Suffix) => 7,
            (Tab::Names, Field::Name) => 0,
            (Tab::Proxy, Field::Server) => 1,
            (Tab::Proxy, Field::Bypass) => 2,
            (Tab::Proxy, Field::Script) => 3,
            (Tab::Dns, Field::Doh1) if !self.doh_servers.is_empty() => 2,
            (Tab::Dns, Field::Doh2) if self.doh_servers.len() > 1 => 5,
            _ => return None,
        };
        Some(Rect::sized(self.field_left(), self.form_row(row), width, FIELD_H))
    }

    /// The tab's button (Apply, Rename, Save).
    pub fn action_rect(&self) -> Rect {
        let row = match self.tab {
            Tab::Addresses => 8,
            Tab::Dns => 6,
            Tab::Names => 1,
            Tab::Proxy => 5,
            _ => 4,
        };
        Rect::sized(self.field_left(), self.form_row(row) + 4, 100, BUTTON_H)
    }

    pub fn edit_hosts_rect(&self) -> Rect {
        Rect::sized(self.field_left(), self.form_row(3), 130, BUTTON_H)
    }

    /// The proxy tab's "Automatically detect settings" switch.
    pub fn auto_detect_rect(&self) -> Rect {
        form::switch_rect(self.field_left(), self.form_row(4) + 4, AUTO_DETECT_LABEL)
    }

    pub fn flush_rect(&self) -> Rect {
        Rect::sized(self.field_left(), self.form_row(5), 130, BUTTON_H)
    }

    fn fields_of_tab(&self) -> &'static [Field] {
        match self.tab {
            Tab::Status => &[],
            Tab::Addresses => &[Field::Address, Field::Mask, Field::Gateway, Field::Dns1, Field::Dns2, Field::Suffix],
            Tab::Dns => &[Field::Doh1, Field::Doh2],
            Tab::Names => &[Field::Name],
            Tab::Proxy => &[Field::Server, Field::Bypass, Field::Script],
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if !self.unlocked && self.unlock_rect().contains(x, y) {
            return Some(Hit::Unlock);
        }
        if let Some(&tab) = TABS.iter().find(|&&t| self.tab_rect(t).contains(x, y)) {
            return Some(Hit::Tab(tab));
        }
        if let Some(&field) = self.fields_of_tab().iter().find(|&&f| self.field_rect(f).is_some_and(|r| r.contains(x, y))) {
            return Some(Hit::Field(field));
        }
        let action = self.action_rect().contains(x, y);
        match self.tab {
            Tab::Status => None,
            Tab::Addresses => {
                for second in [false, true] {
                    if self.choice_rect(0, second, 140).contains(x, y) {
                        return Some(Hit::Dhcp(!second));
                    }
                    if self.choice_rect(4, second, 140).contains(x, y) {
                        return Some(Hit::DnsAuto(!second));
                    }
                }
                action.then_some(Hit::Apply)
            }
            Tab::Dns => {
                for i in 0..self.doh_servers.len() {
                    for (j, (mode, _)) in DOH_CHOICES.iter().enumerate() {
                        if self.doh_choice_rect(i, j).contains(x, y) {
                            return Some(Hit::Doh(i, *mode));
                        }
                    }
                }
                (action && !self.doh_servers.is_empty()).then_some(Hit::Apply)
            }
            Tab::Names => {
                if self.edit_hosts_rect().contains(x, y) {
                    return Some(Hit::EditHosts);
                }
                if self.flush_rect().contains(x, y) {
                    return Some(Hit::FlushDns);
                }
                action.then_some(Hit::Rename)
            }
            Tab::Proxy => {
                for (i, mode) in [ProxyMode::None, ProxyMode::Manual, ProxyMode::Script].into_iter().enumerate() {
                    if Rect::sized(self.field_left() + i as i32 * 106, self.form_row(0), 100, BUTTON_H).contains(x, y) {
                        return Some(Hit::Proxy(mode));
                    }
                }
                if self.auto_detect_rect().contains(x, y) {
                    return Some(Hit::AutoDetect);
                }
                action.then_some(Hit::SaveProxy)
            }
        }
    }

    /// Whether a field can be typed in now.
    pub fn editable(&self, field: Field) -> bool {
        match field {
            Field::Address | Field::Mask | Field::Gateway => self.unlocked && !self.dhcp,
            Field::Dns1 | Field::Dns2 => self.unlocked && !self.dns_auto,
            Field::Suffix | Field::Name => self.unlocked,
            Field::Server | Field::Bypass => self.proxy == ProxyMode::Manual,
            Field::Script => self.proxy == ProxyMode::Script,
            Field::Doh1 => self.unlocked && self.doh[0] != DohMode::Off,
            Field::Doh2 => self.unlocked && self.doh[1] != DohMode::Off,
        }
    }

    /// Server `server`'s choice `choice` on the DNS tab.
    pub fn doh_choice_rect(&self, server: usize, choice: usize) -> Rect {
        let row = if server == 0 { 1 } else { 4 };
        Rect::sized(self.field_left() + choice as i32 * 136, self.form_row(row), 130, BUTTON_H)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    fn submit(&mut self) -> Outcome {
        let result = match self.tab {
            Tab::Status => return Outcome::Nothing,
            Tab::Addresses if !self.unlocked => return Outcome::Unlock,
            Tab::Addresses => self.typed_settings().map(|s| Outcome::Apply(0, s)),
            Tab::Dns if !self.unlocked => return Outcome::Unlock,
            Tab::Dns => self.typed_doh().map(Outcome::SaveDoh),
            Tab::Names if !self.unlocked => return Outcome::Unlock,
            Tab::Names => {
                let name = self.field(Field::Name).text.trim().to_string();
                netcfg::check_computer_name(&name).map(|()| Outcome::Rename(name))
            }
            Tab::Proxy => self.typed_proxy().map(Outcome::SaveProxy),
        };
        match result {
            Ok(outcome) => {
                self.focus = None;
                outcome
            }
            Err(why) => {
                self.message = Some((why, true));
                Outcome::Redraw
            }
        }
    }

    pub fn click(&mut self, x: i32, y: i32) -> Outcome {
        let Some(hit) = self.hit(x, y) else {
            return Outcome::Nothing;
        };
        let machine = matches!(hit, Hit::Dhcp(_) | Hit::DnsAuto(_) | Hit::Doh(..) | Hit::Apply | Hit::Rename | Hit::EditHosts)
            || matches!(hit, Hit::Field(f) if matches!(f, Field::Address | Field::Mask | Field::Gateway | Field::Dns1 | Field::Dns2 | Field::Suffix | Field::Name | Field::Doh1 | Field::Doh2));
        if machine && !self.unlocked {
            return Outcome::Unlock;
        }
        match hit {
            Hit::Unlock => Outcome::Unlock,
            Hit::Tab(tab) => {
                self.tab = tab;
                self.focus = None;
                self.message = None;
                Outcome::Redraw
            }
            Hit::Dhcp(on) => {
                self.dhcp = on;
                // DHCP's name servers make sense only with its address.
                if !on && self.dns_auto {
                    self.dns_auto = false;
                }
                Outcome::Redraw
            }
            Hit::DnsAuto(on) => {
                self.dns_auto = on && self.dhcp;
                Outcome::Redraw
            }
            Hit::Doh(server, mode) => {
                self.doh[server] = mode;
                self.message = None;
                Outcome::Redraw
            }
            Hit::Field(field) => {
                if self.editable(field) {
                    self.focus = Some(field);
                }
                Outcome::Redraw
            }
            Hit::Proxy(mode) => {
                self.proxy = mode;
                Outcome::Redraw
            }
            Hit::AutoDetect => {
                self.auto_detect = !self.auto_detect;
                Outcome::Redraw
            }
            Hit::Apply | Hit::Rename | Hit::SaveProxy => self.submit(),
            Hit::EditHosts => Outcome::EditHosts,
            Hit::FlushDns => Outcome::FlushDns,
        }
    }

    /// The text box that has the keyboard, and where it is.
    pub fn text_box(&self) -> Option<(&Edit, Rect)> {
        let focus = self.focus?;
        Some((self.field(focus), self.field_rect(focus)?))
    }

    pub fn text_box_mut(&mut self) -> Option<&mut Edit> {
        let focus = self.focus?;
        Some(&mut self.fields[field_index(focus)])
    }

    pub fn key(&mut self, key: Key, mods: Mods) -> Outcome {
        let Some(focus) = self.focus else {
            return Outcome::Nothing;
        };
        match key {
            Key::Escape => {
                self.focus = None;
                Outcome::Redraw
            }
            Key::Tab => {
                let editable: Vec<Field> = self.fields_of_tab().iter().copied().filter(|&f| self.editable(f)).collect();
                if let Some(at) = editable.iter().position(|&f| f == focus) {
                    let n = editable.len();
                    self.focus = Some(editable[if mods.shift { (at + n - 1) % n } else { (at + 1) % n }]);
                }
                Outcome::Redraw
            }
            Key::Enter => self.submit(),
            key => {
                if self.fields[field_index(focus)].key(key, mods) {
                    self.message = None;
                    Outcome::Redraw
                } else {
                    Outcome::Nothing
                }
            }
        }
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub fn paint(&self, p: &mut Painter<'_>) {
        let r = self.rect;
        p.fill(r, theme::surface());
        let (left, top) = (self.left(), self.top());
        let width = r.right - 18 - left;
        p.utext(left, top, "Network", theme::text(), true);
        p.utext(left, top + 18, &fit("The network card, its addresses, names and the proxy.", width - 160), theme::text_dim(), false);
        if !self.unlocked {
            form::unlock_button(p, self.unlock_rect());
        }
        for tab in TABS {
            form::choice(p, self.tab_rect(tab), tab.label(), self.tab == tab, true);
        }
        match self.tab {
            Tab::Status => self.paint_status(p),
            Tab::Addresses => self.paint_addresses(p),
            Tab::Dns => self.paint_dns(p),
            Tab::Names => self.paint_names(p),
            Tab::Proxy => self.paint_proxy(p),
        }
        for &field in self.fields_of_tab() {
            if let Some(rect) = self.field_rect(field) {
                form::field(p, rect, self.field(field), self.focus == Some(field), self.editable(field));
            }
        }
        if let Some((message, failed)) = &self.message {
            form::note(p, left, self.action_rect().bottom + 12, width, message, *failed);
        }
    }

    fn label(&self, p: &mut Painter<'_>, row: i32, text: &str) {
        p.utext(self.left(), self.form_row(row) + 5, text, theme::text_dim(), false);
    }

    fn paint_status(&self, p: &mut Painter<'_>) {
        let (left, width) = (self.left(), self.rect.right - 18 - self.left());
        let mut y = self.body();
        let mut line = |p: &mut Painter<'_>, label: &str, value: &str| {
            p.utext(left, y, label, theme::text_dim(), false);
            p.utext(left + LABEL, y, &fit(value, width - LABEL), theme::text(), false);
            y += ROW;
        };
        let Some(card) = self.cards.first() else {
            line(p, "Network card", "None that OTW drives");
            line(p, "Computer name", &self.computer);
            return;
        };
        let m = card.mac;
        line(p, "Network card", &card.driver);
        line(p, "Hardware address", &format!("{:02X}-{:02X}-{:02X}-{:02X}-{:02X}-{:02X}", m[0], m[1], m[2], m[3], m[4], m[5]));
        let connection = match (card.link, card.address.is_some(), card.speed) {
            (false, _, _) => "No cable (link down)".to_string(),
            (true, false, _) => "Connected, waiting for an address".to_string(),
            (true, true, Some(speed)) => format!("Connected, {} Mbit/s", speed / 1_000_000),
            (true, true, None) => "Connected".to_string(),
        };
        line(p, "Status", &connection);
        let how = if card.dhcp { "from DHCP" } else { "set by hand" };
        match card.address {
            Some((address, prefix)) => {
                line(p, "IPv4 address", &format!("{address} ({how})"));
                line(p, "Subnet mask", &netcfg::mask(prefix).to_string());
            }
            None => line(p, "IPv4 address", "none yet"),
        }
        line(p, "Default gateway", &card.gateway.map_or("none".to_string(), |g| g.to_string()));
        let servers: Vec<String> = card.dns.iter().map(|s| s.to_string()).collect();
        line(p, "Name servers", &if servers.is_empty() { "none".to_string() } else { servers.join(", ") });
        if let Some(server) = card.dhcp_server.filter(|_| card.dhcp) {
            line(p, "DHCP server", &server.to_string());
        }
        line(p, "Frames", &format!("{} received, {} sent", card.received, card.sent));
        line(p, "Internet", &internet_text(&self.internet));
        line(p, "Computer name", &self.computer);
        if !self.settings.suffix.is_empty() {
            line(p, "DNS suffix", &self.settings.suffix);
        }
    }

    fn paint_addresses(&self, p: &mut Painter<'_>) {
        let enabled = self.unlocked;
        self.label(p, 0, "IP address");
        form::choice(p, self.choice_rect(0, false, 140), "Automatic (DHCP)", self.dhcp, enabled);
        form::choice(p, self.choice_rect(0, true, 140), "Set by hand", !self.dhcp, enabled);
        self.label(p, 1, "Address");
        self.label(p, 2, "Subnet mask");
        self.label(p, 3, "Default gateway");
        self.label(p, 4, "Name servers");
        form::choice(p, self.choice_rect(4, false, 140), "Automatic", self.dns_auto, enabled && self.dhcp);
        form::choice(p, self.choice_rect(4, true, 140), "These", !self.dns_auto, enabled);
        self.label(p, 5, "Preferred");
        self.label(p, 6, "Alternate");
        self.label(p, 7, "DNS suffix");
        form::button(p, self.action_rect(), "Apply", true, enabled);
    }

    fn paint_dns(&self, p: &mut Painter<'_>) {
        let width = self.rect.right - 18 - self.field_left();
        if self.doh_servers.is_empty() {
            self.label(p, 0, "Name servers");
            p.utext(self.field_left(), self.form_row(0) + 5, &fit("None yet: DHCP has not given any.", width), theme::text(), false);
            return;
        }
        for (i, server) in self.doh_servers.iter().enumerate() {
            let row = i as i32 * 3;
            self.label(p, row, if i == 0 { "Preferred server" } else { "Alternate server" });
            p.utext(self.field_left(), self.form_row(row) + 5, &server.to_string(), theme::text(), false);
            self.label(p, row + 1, "DNS over HTTPS");
            for (j, (mode, label)) in DOH_CHOICES.iter().enumerate() {
                form::choice(p, self.doh_choice_rect(i, j), label, self.doh[i] == *mode, self.unlocked);
            }
            self.label(p, row + 2, "Template");
        }
        form::button(p, self.action_rect(), "Apply", true, self.unlocked);
    }

    fn paint_names(&self, p: &mut Painter<'_>) {
        let width = self.rect.right - 18 - self.field_left();
        self.label(p, 0, "Computer name");
        form::button(p, self.action_rect(), "Rename", true, self.unlocked);
        self.label(p, 2, "Hosts file");
        let hosts = format!("{} ({} {})", netcfg::hosts::GUEST_PATH, self.hosts, if self.hosts == 1 { "name" } else { "names" });
        p.utext(self.field_left(), self.form_row(2) + 5, &fit(&hosts, width), theme::text(), false);
        form::button(p, self.edit_hosts_rect(), "Edit hosts file", false, self.unlocked);
        self.label(p, 4, "DNS cache");
        let cache = format!("{} {} remembered", self.cached, if self.cached == 1 { "name" } else { "names" });
        p.utext(self.field_left(), self.form_row(4) + 5, &fit(&cache, width), theme::text(), false);
        form::button(p, self.flush_rect(), "Flush DNS cache", false, true);
    }

    fn paint_proxy(&self, p: &mut Painter<'_>) {
        self.label(p, 0, "Proxy");
        for (i, (mode, label)) in [(ProxyMode::None, "None"), (ProxyMode::Manual, "Proxy server"), (ProxyMode::Script, "Setup script")].into_iter().enumerate() {
            form::choice(p, Rect::sized(self.field_left() + i as i32 * 106, self.form_row(0), 100, BUTTON_H), label, self.proxy == mode, true);
        }
        self.label(p, 1, "Server (host:port)");
        self.label(p, 2, "Not for");
        self.label(p, 3, "Script address");
        self.label(p, 4, "Detection");
        form::switch(p, self.auto_detect_rect(), self.auto_detect, true, AUTO_DETECT_LABEL);
        form::button(p, self.action_rect(), "Save", true, true);
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

use super::launch::LaunchRequest;
use super::{settings::Section, Pending, Shell};
use crate::win32::security::Token;

/// What the Status tab says of the internet check: whether names are
/// answered and the check's web page is reached past the router.
pub fn internet_text(internet: &Connectivity) -> String {
    match internet {
        Connectivity::Unknown => "Not checked yet".into(),
        Connectivity::Checking => "Checking…".into(),
        Connectivity::Internet => "Reached (names answered, the check's web page loaded)".into(),
        Connectivity::SignIn { .. } => "Not reached: the network needs you to sign in".into(),
        other => format!("Not reached: {}", other.advice().unwrap_or_default()),
    }
}

/// Whether the computer is on a network now: a card with a link and an
/// address (for the taskbar's icon). None: no card at all.
pub fn connected(cards: &[CardStatus]) -> Option<bool> {
    (!cards.is_empty()).then(|| cards.iter().any(|c| c.link && c.address.is_some()))
}

thread_local! {
    /// The cards as last asked (kernel seconds), for the taskbar, which
    /// paints often.
    static TRAY: std::cell::RefCell<Option<(std::time::Instant, Vec<CardStatus>)>> = const { std::cell::RefCell::new(None) };
}

/// The cards, asked at most once a second (the taskbar paints often).
pub(super) fn tray_cards() -> Vec<CardStatus> {
    let now = crate::shell::now();
    let fresh = TRAY.with(|t| t.borrow().as_ref().filter(|(at, _)| now.duration_since(*at) < std::time::Duration::from_secs(1)).map(|(_, c)| c.clone()));
    fresh.unwrap_or_else(|| {
        let cards = netcfg::cards();
        TRAY.with(|t| *t.borrow_mut() = Some((now, cards.clone())));
        cards
    })
}

/// Forget the cards asked about (tests, after changing them).
pub fn forget_tray() {
    TRAY.with(|t| *t.borrow_mut() = None);
}

impl Shell {
    fn hkcu(&self) -> String {
        self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\")
    }

    /// The Network page, as the computer is now.
    pub(super) fn show_network(&mut self) {
        let token = self.acting_token();
        let rights = token.elevated || token.is_legacy();
        let cards = netcfg::cards();
        let settings = cards.first().map(|c| netcfg::load(&netcfg::guid(&c.mac))).unwrap_or_default();
        // DNS over HTTPS for the name servers the card uses (as set, else
        // DHCP's), as the card and the DoH list have it.
        let doh: Vec<_> = cards
            .first()
            .map(|card| {
                let guid = netcfg::guid(&card.mac);
                let servers = if settings.config.dns.is_empty() { card.dns.clone() } else { settings.config.dns.clone() };
                let listed = |s: Ipv4Addr| netcfg::doh::entry(std::net::IpAddr::V4(s)).map(|e| e.template);
                servers.into_iter().take(2).map(|s| (s, netcfg::doh::card_setting(&guid, s), listed(s))).collect()
            })
            .unwrap_or_default();
        let proxy = ProxySettings::load_user(&self.hkcu());
        let computer = netcfg::computer_name();
        let hosts = netcfg::hosts::entries().len();
        let cached = netcfg::resolver::cached();
        let window = self.settings.as_mut().expect("open");
        let content = window.content_rect();
        let page = window.network.get_or_insert_with(|| Page::new(content, rights));
        page.unlocked |= rights;
        page.show(cards, settings, &computer, &proxy);
        page.hosts = hosts;
        page.cached = cached;
        page.show_doh(doh);
        page.set_internet(netcfg::ncsi::current());
    }

    pub(super) fn network_page(&mut self) -> Option<&mut Page> {
        self.settings.as_mut()?.network.as_mut()
    }

    /// An administrator agreed: the page takes changes.
    pub(super) fn unlock_network(&mut self) {
        self.show_section(Section::Network, false);
        if let Some(page) = self.network_page() {
            page.unlocked = true;
        }
    }

    fn network_said(&mut self, message: String, failed: bool) {
        let tab = self.network_page().map(|p| p.tab);
        self.show_network();
        if let Some(page) = self.network_page() {
            page.tab = tab.unwrap_or(Tab::Status);
            page.message = Some((message, failed));
        }
    }

    /// What the Network page asked for.
    pub(super) fn network_outcome(&mut self, outcome: Outcome) {
        let unlocked = self.settings.as_ref().and_then(|w| w.network.as_ref()).is_some_and(|p| p.unlocked);
        match outcome {
            Outcome::Nothing | Outcome::Redraw => {}
            Outcome::Unlock => self.elevate_then(Pending::Network, "Network settings", "OTW Network"),
            Outcome::Apply(..) | Outcome::Rename(_) | Outcome::EditHosts | Outcome::SaveDoh(_) if !unlocked => {}
            Outcome::SaveDoh(servers) => {
                let Some(card) = netcfg::cards().first().cloned() else {
                    return self.network_said("This computer has no network card OTW drives.".into(), true);
                };
                let guid = netcfg::guid(&card.mac);
                for (server, setting) in &servers {
                    netcfg::doh::save_card_setting(&guid, *server, setting);
                }
                netcfg::resolver::flush();
                self.network_said("DNS over HTTPS was set for the name servers.".into(), false);
            }
            Outcome::Apply(index, settings) => {
                let Some(card) = netcfg::cards().get(index).cloned() else {
                    return self.network_said("This computer has no network card OTW drives.".into(), true);
                };
                netcfg::save(&netcfg::guid(&card.mac), &settings);
                netcfg::resolver::flush();
                match netcfg::apply(index, &settings.config) {
                    Ok(()) => self.network_said("The settings were applied.".into(), false),
                    Err(why) => self.network_said(format!("The settings were kept, but {why}"), true),
                }
            }
            Outcome::Rename(name) => match netcfg::set_computer_name(&name) {
                Ok(()) => self.network_said(format!("This computer is now {}.", netcfg::computer_name()), false),
                Err(why) => self.network_said(why, true),
            },
            Outcome::EditHosts => {
                netcfg::hosts::ensure_file();
                let notepad = super::parse_path("\\WINDOWS\\NOTEPAD.EXE");
                let request = LaunchRequest {
                    name: "NOTEPAD.EXE".into(),
                    path: super::path_text(&notepad),
                    arguments: netcfg::hosts::GUEST_PATH.into(),
                    token: None,
                    start: Default::default(),
                };
                // Writing in C:\Windows takes an administrator's rights.
                self.elevate_then(Pending::Launch(request), "Notepad", "C:\\WINDOWS\\NOTEPAD.EXE");
                netcfg::hosts::forget();
            }
            Outcome::FlushDns => {
                let count = netcfg::resolver::flush();
                self.network_said(format!("The DNS cache was flushed ({count} {}).", if count == 1 { "name" } else { "names" }), false);
            }
            Outcome::SaveProxy(proxy) => {
                proxy.save_user(&self.hkcu());
                // An administrator's page sets WinHTTP's default too.
                let message = if unlocked {
                    netcfg::proxy::WinHttpDefault::of(&proxy).save();
                    "The proxy settings were saved, for you and as the computer's default."
                } else {
                    "Your proxy settings were saved."
                };
                self.network_said(message.into(), false);
            }
        }
    }

    /// Each moment: the card's state follows (a cable, a lease).
    pub(super) fn tick_network(&mut self) -> bool {
        if self.settings.as_ref().is_none_or(|w| w.section != Section::Network) {
            return false;
        }
        let (cards, cached, internet) = (netcfg::cards(), netcfg::resolver::cached(), netcfg::ncsi::current());
        self.network_page().is_some_and(|page| page.refresh(cards, cached) | page.set_internet(internet))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn card() -> CardStatus {
        CardStatus {
            driver: "virtio-net".into(),
            mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
            link: true,
            dhcp: true,
            address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
            gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
            dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
            dhcp_server: Some(Ipv4Addr::new(10, 0, 2, 2)),
            ..CardStatus::default()
        }
    }

    fn page(unlocked: bool) -> Page {
        let mut page = Page::new(Rect::new(203, 33, 837, 557), unlocked);
        page.show(vec![card()], Settings { config: CardConfig::automatic(), suffix: String::new() }, "OTW", &ProxySettings::default());
        page
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.left + r.width() / 2, r.top + r.height() / 2)
    }

    fn click(page: &mut Page, rect: impl Fn(&Page) -> Rect) -> Outcome {
        let (x, y) = center(rect(page));
        page.click(x, y)
    }

    fn retype(page: &mut Page, field: Field, text: &str) {
        page.focus = Some(field);
        page.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
        for ch in text.chars() {
            page.key(Key::Char(ch), Mods::default());
        }
    }

    #[test]
    fn the_status_tab_says_whether_the_internet_check_got_past_the_router() {
        use crate::win32::netcfg::ncsi::Limit;
        let mut page = page(true);
        assert_eq!(page.internet, Connectivity::Unknown);
        assert_eq!(internet_text(&page.internet), "Not checked yet");
        assert!(page.set_internet(Connectivity::Checking));
        assert!(!page.set_internet(Connectivity::Checking), "the same answer changes nothing");
        assert!(internet_text(&Connectivity::Internet).starts_with("Reached"));
        // A lease and frames both ways, but no name answered: said so
        // (the taskbar's "connected" is only a link and an address).
        let no_names = internet_text(&Connectivity::Local(Limit::NoNames));
        assert!(no_names.starts_with("Not reached") && no_names.contains("name servers"), "{no_names}");
        assert!(internet_text(&Connectivity::Local(Limit::NoWayOut)).contains("past the router"));
        assert!(internet_text(&Connectivity::SignIn { url: "http://portal".into() }).contains("sign in"));
        // Painted with the card's other facts.
        page.set_internet(Connectivity::Local(Limit::NoNames));
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        page.paint(&mut p);
    }

    #[test]
    fn the_fields_start_from_what_dhcp_gave() {
        let page = page(true);
        assert_eq!(page.field(Field::Address).text, "10.0.2.15");
        assert_eq!(page.field(Field::Mask).text, "255.255.255.0");
        assert_eq!(page.field(Field::Gateway).text, "10.0.2.2");
        assert_eq!(page.field(Field::Dns1).text, "10.0.2.3");
        assert!(page.dhcp && page.dns_auto);
        assert_eq!(page.typed_settings().unwrap(), Settings { config: CardConfig::automatic(), suffix: String::new() });
    }

    #[test]
    fn switching_to_a_static_address_takes_the_fields() {
        let mut page = page(true);
        assert_eq!(click(&mut page, |page| page.tab_rect(Tab::Addresses)), Outcome::Redraw);
        click(&mut page, |page| page.choice_rect(0, true, 140));
        assert!(!page.dhcp && !page.dns_auto, "a static address brings static name servers");
        retype(&mut page, Field::Address, "10.0.2.50");
        page.key(Key::Tab, Mods::default());
        assert_eq!(page.focus, Some(Field::Mask));
        retype(&mut page, Field::Dns2, "1.1.1.1");
        let Outcome::Apply(0, settings) = click(&mut page, |page| page.action_rect()) else { panic!("applied") };
        assert_eq!(
            settings.config,
            CardConfig {
                dhcp: false,
                address: Some((Ipv4Addr::new(10, 0, 2, 50), 24)),
                gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
                dns: vec![Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(1, 1, 1, 1)],
            }
        );
        // A mask that is none, a gateway elsewhere: refused, said why.
        retype(&mut page, Field::Mask, "255.0.255.0");
        assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Redraw);
        assert!(page.message.as_ref().unwrap().0.contains("not a subnet mask"));
        retype(&mut page, Field::Mask, "255.255.255.0");
        retype(&mut page, Field::Gateway, "192.168.1.1");
        page.key(Key::Enter, Mods::default());
        assert!(page.message.as_ref().unwrap().0.contains("not on the network"));
        // Back to DHCP.
        click(&mut page, |page| page.choice_rect(0, false, 140));
        click(&mut page, |page| page.choice_rect(4, false, 140));
        let Outcome::Apply(0, settings) = click(&mut page, |page| page.action_rect()) else { panic!("applied") };
        assert_eq!(settings.config, CardConfig::automatic());
    }

    #[test]
    fn the_computers_settings_wait_for_an_administrator() {
        let mut page = page(false);
        click(&mut page, |page| page.tab_rect(Tab::Addresses));
        assert_eq!(click(&mut page, |page| page.choice_rect(0, true, 140)), Outcome::Unlock);
        assert_eq!(click(&mut page, |page| page.field_rect(Field::Address).unwrap()), Outcome::Unlock);
        assert_eq!(click(&mut page, |page| page.action_rect()), Outcome::Unlock);
        click(&mut page, |page| page.tab_rect(Tab::Names));
        assert_eq!(click(&mut page, |page| page.edit_hosts_rect()), Outcome::Unlock);
        // The DNS cache and the proxy are anyone's.
        assert_eq!(click(&mut page, |page| page.flush_rect()), Outcome::FlushDns);
        click(&mut page, |page| page.tab_rect(Tab::Proxy));
        assert_eq!(click(&mut page, |page| page.action_rect()), Outcome::SaveProxy(ProxySettings::default()));
    }

    #[test]
    fn the_proxy_is_chosen_and_checked() {
        let mut page = page(false);
        page.tab = Tab::Proxy;
        page.proxy = ProxyMode::Manual;
        retype(&mut page, Field::Server, "proxy.lan");
        assert_eq!(page.submit(), Outcome::Redraw, "no port");
        retype(&mut page, Field::Server, "proxy.lan:3128");
        retype(&mut page, Field::Bypass, "<local>");
        assert_eq!(
            page.submit(),
            Outcome::SaveProxy(ProxySettings { enabled: true, server: Some("proxy.lan:3128".into()), bypass: Some("<local>".into()), autoconfig: None, auto_detect: false })
        );
        page.proxy = ProxyMode::Script;
        assert_eq!(page.submit(), Outcome::Redraw, "no script address");
        retype(&mut page, Field::Script, "http://wpad/wpad.dat");
        assert_eq!(page.submit(), Outcome::SaveProxy(ProxySettings { autoconfig: Some("http://wpad/wpad.dat".into()), ..ProxySettings::default() }));
    }

    #[test]
    fn automatic_detection_is_a_switch_saved_with_the_proxy() {
        // #528: "Automatically detect settings" goes with any mode, and
        // is shown as the user's settings have it.
        let mut page = page(false);
        click(&mut page, |page| page.tab_rect(Tab::Proxy));
        assert!(!page.auto_detect);
        assert_eq!(click(&mut page, |page| page.auto_detect_rect()), Outcome::Redraw);
        assert!(page.auto_detect);
        assert!(page.auto_detect_rect().bottom <= page.action_rect().top, "above Save");
        assert_eq!(click(&mut page, |page| page.action_rect()), Outcome::SaveProxy(ProxySettings { auto_detect: true, ..ProxySettings::default() }));
        page.proxy = ProxyMode::Script;
        retype(&mut page, Field::Script, "http://wpad/wpad.dat");
        assert_eq!(
            page.submit(),
            Outcome::SaveProxy(ProxySettings { autoconfig: Some("http://wpad/wpad.dat".into()), auto_detect: true, ..ProxySettings::default() })
        );
        assert_eq!(click(&mut page, |page| page.auto_detect_rect()), Outcome::Redraw);
        assert!(!page.auto_detect);
        let saved = ProxySettings { auto_detect: true, ..ProxySettings::default() };
        page.show(Vec::new(), Settings::default(), "OTW", &saved);
        assert!(page.auto_detect);
    }

    #[test]
    fn each_name_server_has_its_dns_over_https_choice() {
        // #526: off, on, or on with a plain fallback, for the card's
        // servers; the template as the DoH list has it unless typed.
        use crate::win32::netcfg::doh::{CardSetting, Mode};
        let cloudflare = Ipv4Addr::new(1, 1, 1, 1);
        let other = Ipv4Addr::new(192, 0, 2, 53);
        let mut page = page(false);
        page.show_doh(vec![(cloudflare, None, Some("https://cloudflare-dns.com/dns-query".into())), (other, None, None)]);
        assert_eq!(click(&mut page, |page| page.tab_rect(Tab::Dns)), Outcome::Redraw);
        assert_eq!(page.field(Field::Doh1).text, "https://cloudflare-dns.com/dns-query");
        // The computer's: an administrator's.
        assert_eq!(click(&mut page, |page| page.doh_choice_rect(0, 1)), Outcome::Unlock);
        page.unlocked = true;
        assert!(page.field_rect(Field::Doh1).is_some() && page.field_rect(Field::Doh2).is_some());
        assert!(page.doh_choice_rect(0, 2).right <= page.rect.right && page.doh_choice_rect(1, 2).bottom < page.field_rect(Field::Doh2).unwrap().top);
        assert_eq!(click(&mut page, |page| page.doh_choice_rect(0, 1)), Outcome::Redraw);
        assert_eq!(page.doh, [Mode::On, Mode::Off]);
        let Outcome::SaveDoh(saved) = click(&mut page, |page| page.action_rect()) else { panic!("saved") };
        assert_eq!(saved, vec![(cloudflare, CardSetting { mode: Mode::On, template: None }), (other, CardSetting::default())]);
        // A server not listed needs a template; one typed is kept.
        click(&mut page, |page| page.doh_choice_rect(1, 2));
        assert_eq!(page.submit(), Outcome::Redraw);
        assert!(page.message.as_ref().unwrap().0.contains("192.0.2.53"));
        retype(&mut page, Field::Doh2, "http://doh.example/q");
        assert_eq!(page.submit(), Outcome::Redraw, "https only");
        retype(&mut page, Field::Doh2, "https://doh.example/dns-query");
        assert_eq!(
            page.submit(),
            Outcome::SaveDoh(vec![
                (cloudflare, CardSetting { mode: Mode::On, template: None }),
                (other, CardSetting { mode: Mode::OnWithFallback, template: Some("https://doh.example/dns-query".into()) })
            ])
        );
        // Shown back as kept.
        page.show_doh(vec![(cloudflare, Some(CardSetting { mode: Mode::OnWithFallback, template: Some("https://doh.example/a".into()) }), None)]);
        assert_eq!((page.doh[0], page.field(Field::Doh1).text.as_str()), (Mode::OnWithFallback, "https://doh.example/a"));
        assert!(page.field_rect(Field::Doh2).is_none(), "one server");
        // No servers: nothing to keep.
        page.show_doh(Vec::new());
        assert_eq!(page.submit(), Outcome::Redraw);
    }

    #[test]
    fn a_name_is_checked_before_the_computer_is_renamed() {
        let mut page = page(true);
        page.tab = Tab::Names;
        retype(&mut page, Field::Name, "bad name");
        assert_eq!(page.submit(), Outcome::Redraw);
        retype(&mut page, Field::Name, "office-pc");
        assert_eq!(page.submit(), Outcome::Rename("office-pc".into()));
    }

    #[test]
    fn every_tab_fits_and_paints() {
        let mut page = page(false);
        let mut surface = crate::win32::gfx::Surface::new(840, 560, 24);
        for tab in TABS {
            page.tab = tab;
            assert!(page.action_rect().bottom + 30 < page.rect.bottom, "{tab:?}");
            let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
            let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            page.paint(&mut p);
        }
        // Without a card it says so.
        page.cards.clear();
        page.tab = Tab::Status;
        let clip = crate::win32::gfx::Region::from_rect(surface.bounds());
        let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        page.paint(&mut p);
    }
}
