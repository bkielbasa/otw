//! OTW Firewall: which programs may make connections and accept them.
//!
//! The policy (settings and rules, `policy`) is kept in the registry where
//! Windows keeps its own (`store`, in Windows' rule-string format,
//! `rule_string`). The sockets layer asks this module before a program
//! connects or sends out of the computer, starts listening, or gets a
//! connection or datagram from another computer; traffic that stays on
//! the computer (127.0.0.0/8) is never stopped.
//!
//! When a program with no rule starts listening, its listening works but
//! what comes in from other computers is blocked while the user is asked
//! (a system prompt, `win32::prompt`, shown by the desktop shell). The
//! answer becomes an Allow or Block rule for the program, so the question
//! comes once. With no shell to ask (the Linux test runner), inbound stays
//! blocked, the default inbound action, and the log says so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod frames;
pub mod policy;
pub mod rule_string;
pub mod store;

use std::{
    cell::RefCell,
    net::{SocketAddr, SocketAddrV4},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

pub use policy::{decide, Action, Addresses, Decision, Direction, Policy, Ports, Protocol, Request, Rule, Settings, Transport};
pub use store::{MemoryStore, PolicyStore, RegistryStore};

use crate::win32::{prompt, registry};

thread_local! {
    /// The policy as last read, and the registry's shared generation then.
    static CACHE: RefCell<Option<(u64, Rc<Policy>)>> = const { RefCell::new(None) };
    /// A policy tests put in place of the registry's.
    static TEST_POLICY: RefCell<Option<Rc<Policy>>> = const { RefCell::new(None) };
}

/// The policy in force: read from the registry again only when it changed
/// there (by this process or another).
pub fn current() -> Rc<Policy> {
    if let Some(policy) = TEST_POLICY.with(|p| p.borrow().clone()) {
        return policy;
    }
    let generation = registry::shared_generation();
    if let Some((cached, policy)) = CACHE.with(|c| c.borrow().clone()) {
        if cached == generation {
            return policy;
        }
    }
    let policy = Rc::new(RegistryStore.load());
    // Reading may have taken another process's change (and so a newer
    // generation): the one seen before reading is the one it is good for.
    CACHE.with(|c| *c.borrow_mut() = Some((generation, policy.clone())));
    publish(generation, &policy);
    policy
}

/// The policy as last read by any thread, and the registry's shared
/// generation then: what decides connections before they are made
/// (`inbound_filter`), off the programs' threads.
static LATEST: Mutex<Option<(u64, Arc<Policy>)>> = Mutex::new(None);

/// Make `policy` (good for `generation`) the one `inbound_filter`s use,
/// unless a newer one is there already; the system's stealth follows the
/// firewall being on.
fn publish(generation: u64, policy: &Policy) {
    if publish_into(&LATEST, generation, policy) {
        #[cfg(not(feature = "std"))]
        std::net::set_stealth(policy.settings.enabled);
    }
}

/// Put `policy` in `slot` unless what is there is newer; whether it was.
fn publish_into(slot: &Mutex<Option<(u64, Arc<Policy>)>>, generation: u64, policy: &Policy) -> bool {
    let mut latest = slot.lock().unwrap_or_else(PoisonError::into_inner);
    let newer = latest.as_ref().is_none_or(|(seen, _)| *seen <= generation);
    if newer {
        *latest = Some((generation, Arc::new(policy.clone())));
    }
    newer
}

/// The policy `inbound_filter`s use.
fn latest() -> Option<Arc<Policy>> {
    LATEST.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|(_, policy)| policy.clone())
}

/// Whether the firewall lets a connection from `from` in to `program`
/// listening at `local` under `policy` (none read yet: no). The user is
/// not asked here: a program with no rule was asked about when it
/// started listening, and until the answer only Allow lets in.
pub fn admits(policy: Option<&Policy>, program: &str, transport: Transport, local: SocketAddrV4, from: SocketAddr) -> bool {
    let SocketAddr::V4(from) = from else {
        return true;
    };
    let request = request(program, Direction::In, transport, local, Some(from));
    if request.is_loopback() {
        return true;
    }
    let Some(policy) = policy else {
        return false;
    };
    let allowed = decide(policy, &request) == Decision::Allow;
    if !allowed {
        log_block(&request, "dropped before connecting");
    }
    allowed
}

/// What the system asks before a connection from another computer is
/// made to `program`'s listener at `local`: the policy in force then,
/// as the programs last read it (`keep_current` keeps that fresh), not
/// the registry (the system asks off the program's thread).
pub fn inbound_filter(program: &str, transport: Transport, local: SocketAddrV4) -> InboundFilter {
    let program = String::from(program);
    Arc::new(move |from| {
        // Tests put their policy in place on their own thread.
        #[cfg(test)]
        if let Some(policy) = TEST_POLICY.with(|p| p.borrow().clone()) {
            return admits(Some(&policy), &program, transport, local, from);
        }
        admits(latest().as_deref(), &program, transport, local, from)
    })
}

/// See `inbound_filter`.
pub type InboundFilter = Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>;

/// Read the policy again if it changed, for `inbound_filter`s: called
/// while a program waits for connections.
pub fn keep_current() {
    if TEST_POLICY.with(|p| p.borrow().is_none()) {
        current();
    }
}

/// Read the policy again next time (`saved` was just saved).
pub(crate) fn forget_cached(saved: &Policy) {
    CACHE.with(|c| *c.borrow_mut() = None);
    publish(registry::shared_generation(), saved);
}

/// Use `policy` instead of the registry's on this thread (`None`: the
/// registry's again). For tests.
pub fn set_test_policy(policy: Option<Policy>) {
    TEST_POLICY.with(|p| *p.borrow_mut() = policy.map(Rc::new));
}

/// Who asks the user.
pub trait Prompter {
    /// Whether anyone can be asked.
    fn available(&self) -> bool;
    /// Ask whether `program` may accept connections; returns the prompt.
    fn ask(&mut self, program: &str) -> u64;
    /// The answer to a prompt, once: 0 allow, 1 keep blocking.
    fn answer(&mut self, id: u64) -> Option<usize>;
}

/// The file name of a program path.
pub fn program_name(program: &str) -> &str {
    program.rsplit(['\\', '/']).next().filter(|n| !n.is_empty()).unwrap_or(program)
}

/// The prompt's caption, text and answers, as Windows words them.
pub fn prompt_texts(program: &str) -> (String, String, [&'static str; 2]) {
    let name = program_name(program);
    (
        String::from("OTW Firewall"),
        format!(
            "OTW Firewall has blocked some features of {name}.\n{name} wants to accept connections from other computers on the network. Allow it to?"
        ),
        ["Allow access", "Keep blocking"],
    )
}

/// The desktop's prompts (`win32::prompt`).
pub struct SystemPrompter;

impl Prompter for SystemPrompter {
    fn available(&self) -> bool {
        prompt::host_attached()
    }

    fn ask(&mut self, program: &str) -> u64 {
        prompt::on_answer(apply_answers);
        let (title, text, choices) = prompt_texts(program);
        // Allowing changes the policy for everyone: an administrator's
        // rights are asked for first (Keep blocking needs none).
        prompt::post_change(&title, &text, program_name(program), program, choices)
    }

    fn answer(&mut self, id: u64) -> Option<usize> {
        prompt::take_answer(id)
    }
}

fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Tcp => "TCP",
        Transport::Udp => "UDP",
    }
}

fn log_block(request: &Request<'_>, why: &str) {
    let (arrow, remote) = match (request.direction, request.remote) {
        (Direction::In, Some(remote)) => ("from", remote.to_string()),
        (Direction::Out, Some(remote)) => ("to", remote.to_string()),
        (_, None) => ("listening", String::from("any")),
    };
    eprintln!(
        "[firewall] blocked {} {} {} on {} {arrow} {remote} ({why})",
        match request.direction {
            Direction::In => "inbound",
            Direction::Out => "outbound",
        },
        transport_name(request.transport),
        request.program,
        request.local,
    );
}

/// The firewall's decisions for the running programs, and the prompts it
/// is waiting on.
#[derive(Debug, Default)]
pub struct Gate {
    /// Programs asked about (normalized path), the path, and the prompt.
    asked: Vec<(String, String, u64)>,
    /// Programs the log was told could not be asked about.
    told: Vec<String>,
}

impl Gate {
    pub const fn new() -> Self {
        Self { asked: Vec::new(), told: Vec::new() }
    }

    /// A program starts listening (`request.remote` none). It always
    /// may, as on Windows: what the firewall blocks is what comes from
    /// other computers (`inbound`), which the program is not told about.
    /// Returns whether that can get in yet (no: blocked by a rule, or the
    /// user is being asked).
    pub fn listen(&mut self, policy: &Policy, prompter: &mut dyn Prompter, request: &Request<'_>) -> bool {
        match decide(policy, request) {
            Decision::Allow => true,
            Decision::Block => {
                log_block(request, "connections from other computers will be dropped");
                false
            }
            Decision::Ask => {
                self.ask(prompter, request);
                false
            }
        }
    }

    /// A connection or datagram from another computer. Returns whether it
    /// gets to the program.
    pub fn inbound(&mut self, policy: &Policy, prompter: &mut dyn Prompter, request: &Request<'_>) -> bool {
        match decide(policy, request) {
            Decision::Allow => true,
            Decision::Block => {
                log_block(request, "rule or setting");
                false
            }
            Decision::Ask => {
                self.ask(prompter, request);
                log_block(request, "waiting for the user's answer");
                false
            }
        }
    }

    /// A datagram from another computer to a socket that does not listen
    /// (and did not send there): as `inbound`, but never asked about.
    pub fn unsolicited(&mut self, policy: &Policy, request: &Request<'_>) -> bool {
        match decide(policy, request) {
            Decision::Allow => true,
            Decision::Block => {
                log_block(request, "rule or setting");
                false
            }
            Decision::Ask => {
                log_block(request, "not asked for");
                false
            }
        }
    }

    /// A connection or datagram to another computer.
    pub fn outbound(&mut self, policy: &Policy, request: &Request<'_>) -> bool {
        match decide(policy, request) {
            Decision::Allow => true,
            _ => {
                log_block(request, "rule or setting");
                false
            }
        }
    }

    /// Ask about the program once (none of this without anyone to ask).
    fn ask(&mut self, prompter: &mut dyn Prompter, request: &Request<'_>) {
        let key = policy::normalize_program(request.program);
        if self.asked.iter().any(|(asked, ..)| *asked == key) {
            return;
        }
        if !prompter.available() {
            if !self.told.contains(&key) {
                eprintln!(
                    "[firewall] no desktop to ask whether {} may accept connections: blocking them (the default inbound action)",
                    request.program
                );
                self.told.push(key);
            }
            return;
        }
        let id = prompter.ask(request.program);
        self.asked.push((key, request.program.into(), id));
    }

    /// Whether the user is being asked about `program`.
    pub fn asking(&self, program: &str) -> bool {
        let key = policy::normalize_program(program);
        self.asked.iter().any(|(asked, ..)| *asked == key)
    }

    /// The answers that came: (program, what the user chose).
    pub fn take_answers(&mut self, prompter: &mut dyn Prompter) -> Vec<(String, Action)> {
        let mut answers = Vec::new();
        self.asked.retain(|(_, program, id)| match prompter.answer(*id) {
            Some(choice) => {
                answers.push((program.clone(), if choice == 0 { Action::Allow } else { Action::Block }));
                false
            }
            None => true,
        });
        answers
    }
}

/// Put the user's answer about `program` in the policy: an inbound rule
/// for it, any protocol and port (it replaces earlier such rules).
pub fn record_answer(policy: &mut Policy, program: &str, action: Action) {
    policy.rules.retain(|r| {
        !(r.direction == Direction::In
            && r.program.as_deref().is_some_and(|p| policy::same_program(p, program))
            && r.local_ports.is_empty()
            && r.remote_ports.is_empty()
            && r.remote_addresses.is_empty()
            && r.protocol == Protocol::Any)
    });
    let id = policy.new_id();
    policy.rules.push(Rule::for_program(&id, program_name(program), program, Direction::In, action));
}

/// The gate shared by every process (and the desktop, which answers).
static GATE: Mutex<Gate> = Mutex::new(Gate::new());

fn gate() -> std::sync::MutexGuard<'static, Gate> {
    GATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Store the answers the user gave (as rules in the registry).
pub fn apply_answers() {
    let answers = gate().take_answers(&mut SystemPrompter);
    if answers.is_empty() {
        return;
    }
    let mut store = RegistryStore;
    let mut policy = store.load();
    for (program, action) in answers {
        eprintln!("[firewall] the user chose to {} connections to {program}", if action == Action::Allow { "allow" } else { "block" });
        record_answer(&mut policy, &program, action);
    }
    store.save(&policy);
}

fn request(program: &str, direction: Direction, transport: Transport, local: SocketAddrV4, remote: Option<SocketAddrV4>) -> Request<'_> {
    Request { program, direction, transport, local, remote }
}

/// `program` starts listening on `local` (asking the user about it when
/// there is no rule): whether what comes from other computers can get in.
pub fn check_listen(program: &str, transport: Transport, local: SocketAddrV4) -> bool {
    let request = request(program, Direction::In, transport, local, None);
    if request.is_loopback() {
        return true;
    }
    apply_answers();
    let policy = current();
    gate().listen(&policy, &mut SystemPrompter, &request)
}

/// Whether a connection or datagram from `remote` gets to `program`.
pub fn check_inbound(program: &str, transport: Transport, local: SocketAddrV4, remote: SocketAddrV4) -> bool {
    let request = request(program, Direction::In, transport, local, Some(remote));
    if request.is_loopback() {
        return true;
    }
    apply_answers();
    let policy = current();
    gate().inbound(&policy, &mut SystemPrompter, &request)
}

/// Whether a datagram from `remote` gets to a socket of `program`'s that
/// does not listen and did not send there.
pub fn check_unsolicited(program: &str, transport: Transport, local: SocketAddrV4, remote: SocketAddrV4) -> bool {
    let request = request(program, Direction::In, transport, local, Some(remote));
    if request.is_loopback() {
        return true;
    }
    let policy = current();
    gate().unsolicited(&policy, &request)
}

/// Whether `program` may connect or send to `remote`.
pub fn check_outbound(program: &str, transport: Transport, local: SocketAddrV4, remote: SocketAddrV4) -> bool {
    let request = request(program, Direction::Out, transport, local, Some(remote));
    if request.is_loopback() {
        return true;
    }
    let policy = current();
    gate().outbound(&policy, &request)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const APP: &str = "C:\\Program Files\\Server\\server.exe";

    #[derive(Default)]
    struct FakePrompter {
        available: bool,
        asked: Vec<String>,
        answers: Vec<(u64, usize)>,
    }

    impl Prompter for FakePrompter {
        fn available(&self) -> bool {
            self.available
        }
        fn ask(&mut self, program: &str) -> u64 {
            self.asked.push(program.into());
            self.asked.len() as u64
        }
        fn answer(&mut self, id: u64) -> Option<usize> {
            let at = self.answers.iter().position(|(a, _)| *a == id)?;
            Some(self.answers.remove(at).1)
        }
    }

    fn listen_request(program: &str) -> Request<'_> {
        Request { program, direction: Direction::In, transport: Transport::Tcp, local: "0.0.0.0:8080".parse().unwrap(), remote: None }
    }

    fn connection(program: &str, remote: &str) -> Request<'static> {
        let program: &'static str = Box::leak(program.to_string().into_boxed_str());
        Request { program, direction: Direction::In, transport: Transport::Tcp, local: "0.0.0.0:8080".parse().unwrap(), remote: Some(remote.parse().unwrap()) }
    }

    #[test]
    fn a_program_with_no_rule_listens_but_is_asked_about_once() {
        let mut gate = Gate::new();
        let mut prompter = FakePrompter { available: true, ..FakePrompter::default() };
        let policy = Policy::default();
        assert!(!gate.listen(&policy, &mut prompter, &listen_request(APP)));
        assert!(gate.asking(APP));
        // Meanwhile connections from other computers are dropped, and the
        // question is not asked again (any spelling of the path).
        assert!(!gate.inbound(&policy, &mut prompter, &connection(APP, "10.0.0.2:5000")));
        gate.listen(&policy, &mut prompter, &listen_request(&APP.to_ascii_uppercase()));
        assert_eq!(prompter.asked, vec![APP.to_string()]);
        // Loopback still gets through.
        assert!(gate.inbound(&policy, &mut prompter, &connection(APP, "127.0.0.1:5000")));
    }

    #[test]
    fn answers_become_rules_and_end_the_asking() {
        let mut gate = Gate::new();
        let mut prompter = FakePrompter { available: true, ..FakePrompter::default() };
        let mut policy = Policy::default();
        gate.listen(&policy, &mut prompter, &listen_request(APP));
        gate.listen(&policy, &mut prompter, &listen_request("C:\\OTHER.EXE"));
        assert!(gate.take_answers(&mut prompter).is_empty());
        prompter.answers = vec![(1, 0), (2, 1)];
        let answers = gate.take_answers(&mut prompter);
        assert_eq!(answers, vec![(APP.to_string(), Action::Allow), ("C:\\OTHER.EXE".to_string(), Action::Block)]);
        assert!(!gate.asking(APP));
        for (program, action) in answers {
            record_answer(&mut policy, &program, action);
        }
        assert!(gate.inbound(&policy, &mut prompter, &connection(APP, "10.0.0.2:5000")));
        assert!(!gate.listen(&policy, &mut prompter, &listen_request("C:\\OTHER.EXE")));
        assert_eq!(prompter.asked.len(), 2, "not asked again");
        assert_eq!(policy.rules[0].name, "server.exe");
        assert_eq!(policy.rules[0].direction, Direction::In);
    }

    #[test]
    fn a_new_answer_replaces_the_old_one() {
        let mut policy = Policy::default();
        record_answer(&mut policy, APP, Action::Block);
        record_answer(&mut policy, &APP.to_ascii_lowercase(), Action::Allow);
        assert_eq!(policy.rules.len(), 1);
        assert_eq!(policy.rules[0].action, Action::Allow);
        // Rules the user made with ports stay.
        let mut ported = Rule::for_program("{X}", "web", APP, Direction::In, Action::Block);
        ported.local_ports = vec![Ports::single(80)];
        policy.rules.push(ported);
        record_answer(&mut policy, APP, Action::Block);
        assert_eq!(policy.rules.len(), 2);
    }

    #[test]
    fn without_anyone_to_ask_inbound_stays_blocked() {
        let mut gate = Gate::new();
        let mut prompter = FakePrompter::default();
        let policy = Policy::default();
        assert!(!gate.listen(&policy, &mut prompter, &listen_request(APP)));
        assert!(!gate.inbound(&policy, &mut prompter, &connection(APP, "10.0.0.2:5000")));
        assert!(prompter.asked.is_empty());
        assert!(!gate.asking(APP));
    }

    #[test]
    fn unsolicited_datagrams_are_dropped_without_asking() {
        let mut gate = Gate::new();
        let policy = Policy::default();
        assert!(!gate.unsolicited(&policy, &connection(APP, "10.0.0.2:53")));
        assert!(!gate.asking(APP));
        let allowed = Policy { settings: Settings::default(), rules: vec![Rule::for_program("1", "a", APP, Direction::In, Action::Allow)] };
        assert!(gate.unsolicited(&allowed, &connection(APP, "10.0.0.2:53")));
    }

    #[test]
    fn block_rules_stop_listening_and_outbound() {
        let mut gate = Gate::new();
        let mut prompter = FakePrompter { available: true, ..FakePrompter::default() };
        let policy = Policy {
            settings: Settings::default(),
            rules: vec![
                Rule::for_program("1", "in", APP, Direction::In, Action::Block),
                Rule::for_program("2", "out", APP, Direction::Out, Action::Block),
            ],
        };
        // Listening is not refused (the program is not told), but nothing
        // from other computers gets in.
        assert!(!gate.listen(&policy, &mut prompter, &listen_request(APP)));
        assert!(!gate.inbound(&policy, &mut prompter, &connection(APP, "10.0.0.2:5000")));
        let out = Request { direction: Direction::Out, ..connection(APP, "93.184.216.34:80") };
        assert!(!gate.outbound(&policy, &out));
        assert!(gate.outbound(&policy, &Request { program: "C:\\B.EXE", ..out }));
        assert!(prompter.asked.is_empty());
    }

    #[test]
    fn the_prompt_is_worded_like_windows() {
        let (title, text, choices) = prompt_texts(APP);
        assert_eq!(title, "OTW Firewall");
        assert!(text.starts_with("OTW Firewall has blocked some features of server.exe"));
        assert_eq!(choices, ["Allow access", "Keep blocking"]);
        assert_eq!(program_name("C:\\A\\B.EXE"), "B.EXE");
        assert_eq!(program_name("B.EXE"), "B.EXE");
    }

    #[test]
    fn the_systems_filter_lets_in_only_what_the_policy_allows() {
        let local: SocketAddrV4 = "0.0.0.0:8080".parse().unwrap();
        let from = |text: &str| SocketAddr::V4(text.parse().unwrap());
        // No policy read yet: nothing from elsewhere; loopback always.
        assert!(!admits(None, APP, Transport::Tcp, local, from("10.0.2.2:5000")));
        assert!(admits(None, APP, Transport::Tcp, local, from("127.0.0.1:5000")));
        // The user being asked (no rule): dropped until the answer.
        let asking = Policy::default();
        assert!(!admits(Some(&asking), APP, Transport::Tcp, local, from("10.0.2.2:5000")));
        // Allowed program, but its port blocked by a rule: block wins.
        let mut policy = Policy::default();
        record_answer(&mut policy, APP, Action::Allow);
        assert!(admits(Some(&policy), APP, Transport::Tcp, local, from("10.0.2.2:5000")));
        let mut port = Rule::for_program("{P}", "port", "", Direction::In, Action::Block);
        port.program = None;
        port.local_ports = vec![Ports::single(8080)];
        policy.rules.push(port);
        assert!(!admits(Some(&policy), APP, Transport::Tcp, local, from("10.0.2.2:5000")));
        assert!(admits(Some(&policy), APP, Transport::Tcp, "0.0.0.0:8081".parse().unwrap(), from("10.0.2.2:5000")));
        // Firewall off: everything.
        let off = Policy { settings: Settings { enabled: false, ..Settings::default() }, rules: Vec::new() };
        assert!(admits(Some(&off), APP, Transport::Tcp, local, from("10.0.2.2:5000")));
        // The filter given to the system decides the same way.
        set_test_policy(Some(policy));
        let filter = inbound_filter(APP, Transport::Tcp, local);
        assert!(!filter(from("10.0.2.2:5000")));
        assert!(inbound_filter(APP, Transport::Tcp, "0.0.0.0:8081".parse().unwrap())(from("10.0.2.2:5000")));
        set_test_policy(None);
    }

    #[test]
    fn the_newest_policy_read_is_the_one_filters_use() {
        let slot = Mutex::new(None);
        let mut first = Policy::default();
        first.settings.notify = false;
        assert!(publish_into(&slot, 5, &first));
        // An older read (begun before another process's change) does not
        // replace a newer one; the same generation does (a save).
        assert!(!publish_into(&slot, 4, &Policy::default()));
        assert!(!slot.lock().unwrap().as_ref().unwrap().1.settings.notify);
        assert!(publish_into(&slot, 5, &Policy::default()));
        assert!(slot.lock().unwrap().as_ref().unwrap().1.settings.notify);
    }

    #[test]
    fn loopback_checks_need_no_policy() {
        // Allowed before any policy is read (no registry on this thread).
        set_test_policy(Some(Policy { settings: Settings { block_all_inbound: true, ..Settings::default() }, rules: Vec::new() }));
        assert!(check_listen(APP, Transport::Tcp, "127.0.0.1:80".parse().unwrap()));
        assert!(check_inbound(APP, Transport::Udp, "0.0.0.0:80".parse().unwrap(), "127.0.0.1:9".parse().unwrap()));
        assert!(!check_inbound(APP, Transport::Udp, "0.0.0.0:80".parse().unwrap(), "10.0.0.1:9".parse().unwrap()));
        set_test_policy(None);
    }
}
