//! The status and profile reports: what each running program and its threads are doing.

use super::*;

/// Log what each running program is doing (every ten seconds, from the
/// desktop; with OTW_TRACE_STATUS=1): calls by name since the last report,
/// each thread's last calls, and the latest.
pub fn report() {
    if otw_vm::platform::env::var("OTW_TRACE_STATUS").map_or(true, |v| v == "0") {
        return;
    }
    // (The list stays locked: a program that ends leaves it first, and
    // its Runner goes only after.)
    // The lines are written once the program's lock is given back (the
    // serial port is slow: its threads would wait for the lock meanwhile).
    let mut lines: Vec<String> = Vec::new();
    let runners = RUNNERS.lock().unwrap();
    for &runner in runners.iter() {
        let runner = unsafe { &*(runner as *const Runner) };
        // A lock held for good would hold the reports up for good: try
        // for a while, then say who holds it.
        let mut hold = None;
        for _ in 0..200 {
            if runner.lock.abandoned() {
                break;
            }
            hold = otw_vm::kernel::lock::Hold::try_urgent(&runner.lock);
            if hold.is_some() {
                break;
            }
            crate::sched::sleep_us(1000);
        }
        let Some(_hold) = hold else {
            if !runner.lock.abandoned() {
                lines.push(alloc::format!("OTW kernel: [threads] {}: its lock is {}", runner.name, runner.lock.holder_said()));
                if let Some(holder) = runner.lock.holder() {
                    lines.push(describe_task(holder.as_u64()));
                }
            }
            continue;
        };
        let mut recent = runner.recent_calls(6);
        recent.reverse();
        let mut counts: Vec<(String, u64)> = core::mem::take(&mut *runner.counts.borrow_mut()).into_iter().collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        let top: Vec<String> = counts.iter().map(|(n, c)| alloc::format!("{n} {c}")).collect();
        lines.push(alloc::format!("OTW kernel: [calls] {}", top.join(", ")));
        let mut times: Vec<(String, (u64, u64, u64))> = core::mem::take(&mut *runner.times.borrow_mut()).into_iter().collect();
        times.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
        let times: Vec<String> = times.iter().take(25).map(|(n, (c, total, max))| alloc::format!("{n} {}ms/{c} (max {}ms)", total / 1000, max / 1000)).collect();
        lines.push(alloc::format!("OTW kernel: [time] {}", times.join(", ")));
        let now = crate::apic::now_us();
        let threads: Vec<String> = runner
            .last_call
            .0
            .borrow()
            .iter()
            .filter(|(_, (names, _, _))| names.back().is_some_and(|n| n != "ThreadReturn"))
            .map(|(task, (names, at, calls))| {
                let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
                alloc::format!("{task}:{}@{}ms/{calls}", names.join(">"), (now - at) / 1000)
            })
            .collect();
        lines.push(alloc::format!("OTW kernel: [threads] {}", threads.join(" ")));
        // The stacks of threads blocked for a while: the return
        // addresses in program modules (module+offset) from their stack
        // pointer up.
        let modules: Vec<(String, u64, u64)> =
            runner.modules.borrow().iter().map(|m| (m.name.clone(), m.image_base as u64, m.size as u64)).collect();
        for (task, (_, at, _)) in runner.last_call.0.borrow().iter() {
            if now - at < 3_000_000 && otw_vm::platform::env::var_os("OTW_TRACE_STACKS").is_none() {
                continue;
            }
            let Some(&rsp) = runner.last_rsp.0.borrow().get(task) else { continue };
            let mut found: Vec<String> = Vec::new();
            let mut address = rsp & !7;
            while found.len() < 24 && address < rsp + 0x3000 {
                let mut word = [0u8; 8];
                if !runner.space.is_mapped(address & !(PAGE - 1)) || !runner.space.read(address, &mut word) {
                    break;
                }
                let value = u64::from_le_bytes(word);
                if let Some((name, base, _)) = modules.iter().find(|(_, base, size)| value > *base && value < base + size) {
                    found.push(alloc::format!("{name}+{:#x}", value - base));
                }
                address += 8;
            }
            lines.push(alloc::format!("OTW kernel: [stack] {task}: {}", found.join(" ")));
        }
        lines.push(alloc::format!(
            "OTW kernel: [status] {} calls, {} threads on CPUs; last: {}",
            runner.api_calls.get(),
            runner.workers.borrow().len(),
            recent.join(", ")
        ));
    }
    drop(runners);
    for line in lines {
        log!("{line}");
        crate::sched::yield_now();
    }
}

/// The running programs for the test bridge's `stats` (#1787): id, name,
/// processor time and threads (counted without locks); system calls and
/// reserved address ranges with the program's lock, if it comes free
/// within 20 ms (None: busy, as a hung program's is).
pub fn process_rows() -> Vec<crate::bridge::encode::ProcessRow> {
    let runners = RUNNERS.lock().unwrap();
    let mut rows = Vec::new();
    for &runner in runners.iter() {
        let runner = unsafe { &*(runner as *const Runner) };
        let (user_us, kernel_us) = crate::load::process_times(runner.pid).unwrap_or((0, 0));
        let mut row = crate::bridge::encode::ProcessRow {
            pid: runner.pid,
            name: runner.name.clone(),
            user_us,
            kernel_us,
            calls: None,
            threads: runner.threads.left(),
            reserved: None,
        };
        let mut hold = None;
        for _ in 0..20 {
            if runner.lock.abandoned() {
                break;
            }
            hold = otw_vm::kernel::lock::Hold::try_urgent(&runner.lock);
            if hold.is_some() {
                break;
            }
            crate::sched::sleep_us(1000);
        }
        if hold.is_some() {
            row.calls = Some(runner.api_calls.get());
            row.reserved = Some(runner.reserved.borrow().iter().map(|&(start, end)| end - start).sum());
        }
        drop(hold);
        rows.push(row);
    }
    rows
}

/// What task `id` (a lock's holder) is doing, for the status report
/// (#472) and the line saying a program stopped responding (#1698).
pub fn describe_task(id: u64) -> String {
    let Some(d) = crate::sched::describe(id) else {
        return alloc::format!("OTW kernel: [threads]   task {id} is not running, ready or asleep (ended or given up)");
    };
    let call = if d.call == 0 { String::from("none") } else { otw_vm::kernel::iat::call_name(unsafe { &*(d.call as *const IatEntry) }) };
    let tag = crate::profile::name(d.tag);
    let stack: Vec<String> = d.stack.iter().map(|o| alloc::format!("{o:#x}")).collect();
    alloc::format!(
        "OTW kernel: [threads]   task {id} is {}, process {:#x}, in {call}, doing {tag:?}, {} kernel locks; kernel stack: {}",
        d.place,
        d.pid,
        d.locks,
        stack.join(" ")
    )
}

/// Where the CPUs' time went since the last report (OTW_PROFILE): idle,
/// program code by module and place, kernel work by call or task.
pub fn profile_report() {
    if !crate::profile::on() {
        return;
    }
    let (calls, contended) = crate::heap::take_counts();
    log!("OTW kernel: [profile] heap: {} blocks on the ordered free list; {calls} allocations and frees, {contended} found the heap's lock taken", crate::heap_blocks());
    // Who allocates: the sampled allocations by kernel work, and the
    // sizes each one asks for most.
    let (sites, lost) = crate::heap::take_sites();
    let every = crate::heap::SAMPLE_EVERY;
    let mut by_tag: BTreeMap<usize, (u64, Vec<(usize, u64)>)> = BTreeMap::new();
    for &(tag, class, n) in &sites {
        let entry = by_tag.entry(tag).or_default();
        entry.0 += n;
        entry.1.push((class, n));
    }
    let total: u64 = sites.iter().map(|s| s.2).sum();
    let mut tags: Vec<(usize, (u64, Vec<(usize, u64)>))> = by_tag.into_iter().collect();
    tags.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    let top: Vec<String> = tags
        .iter()
        .take(20)
        .map(|(tag, (n, sizes))| {
            let what = if *tag == 0 { "untagged" } else { crate::profile::name(*tag) };
            // `sites` came the most first: so do the sizes.
            let sizes: Vec<String> = sizes.iter().take(3).map(|(class, k)| alloc::format!("<={class} B {}%", k * 100 / n.max(&1))).collect();
            alloc::format!("{what} ~{} ({})", n * every, sizes.join(" "))
        })
        .collect();
    if total > 0 {
        log!("OTW kernel: [profile] heap allocations by work (~{} counted one in {every}, {lost} lost): {}", total * every, top.join(", "));
    }
    let samples = crate::profile::take();
    if samples.is_empty() {
        return;
    }
    let counts: Vec<u64> = otw_vm::win32::kobj::COUNTS.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
    log!(
        "OTW kernel: [profile] waits: {} notifications woke {} threads, {} woken by key, {} parks ({} woken)",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    // Sound: whether event-driven clients' events kept the device's
    // periods, 100 a second for each client playing (#2929).
    {
        let e: Vec<u64> = otw_vm::win32::audio::wasapi::EVENTS.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        if e[0] > 0 {
            log!(
                "OTW kernel: [profile] sound: {} events set for event-driven clients; the look that set one came {} us after its period's end on average, {} us at most; {} periods lost (nobody looked); they wrote {} times, {} ms of sound",
                e[0], e[1] / e[0], e[2], e[3], e[4], e[5] / 1000
            );
        }
    }
    for (what, counts) in [
        ("pipe data", &otw_vm::win32::kobj::PIPE_WAITS),
        ("completion packets", &otw_vm::win32::kobj::PORT_WAITS),
        ("process locks", &otw_vm::kernel::lock::LOCK_WAITS),
    ] {
        let c: Vec<u64> = counts.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        if c[0] > 0 {
            log!(
                "OTW kernel: [profile] {what}: {} taken, waited {} us on average, {} us at most; over 1 ms {}, over 5 ms {}, over 20 ms {}",
                c[0], c[1] / c[0], c[2], c[3], c[4], c[5]
            );
        }
    }
    {
        let n: Vec<u64> = LOCKLESS.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        let w: Vec<u64> = LOCKLESS_WAKES.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        if n[1..].iter().any(|&c| c > 0) {
            log!(
                "OTW kernel: [profile] calls without the lock: {} answered ({} WakeByAddress with nobody waiting); went the usual way: {} no entry, {} no TEB, {} off the stack, {} refused or someone to wake ({} WakeByAddress)",
                n[5], w[0], n[1], n[2], n[3], n[4], w[1]
            );
        }
    }
    // Each busy program's lock: how much of the time it was held (a lock
    // held nearly all the time makes threads wait however it is handed
    // over), and how its waiters fared.
    {
        static LAST: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
        let now = apic::now_us();
        let span = now.saturating_sub(LAST.swap(now, core::sync::atomic::Ordering::Relaxed)).max(1);
        let runners = RUNNERS.lock().unwrap();
        for &runner in runners.iter() {
            let runner = unsafe { &*(runner as *const Runner) };
            let holds = runner.lock.take_holds();
            let s = runner.lock.take_stats();
            if s.taken < 1000 {
                continue;
            }
            let top: Vec<String> = holds.iter().take(16).map(|(what, n, us)| alloc::format!("{what} {n}x {} ms", us / 1000)).collect();
            log!("OTW kernel: [profile] lock of {} (space {:#x}) held for: {}", runner.name, runner.space.root, top.join(", "));
            log!(
                "OTW kernel: [profile] lock of {} (space {:#x}): taken {}, held {}% of the time ({} us a hold); {} waited, {} us on average; {} slept, {} woken and beaten to it",
                runner.name,
                runner.space.root,
                s.taken,
                s.held_us * 100 / span,
                s.held_us / s.taken,
                s.contended,
                s.waited_us / s.contended.max(1),
                s.slept,
                s.beaten
            );
        }
    }
    // Each program's address space and modules: their names and places
    // only, under its lock (copying every export, tens of thousands of
    // names for xul.dll, held Firefox's lock a second per report: #91).
    let mut spaces: Vec<(u64, String, Vec<(String, u64, u64)>)> = Vec::new();
    {
        let runners = RUNNERS.lock().unwrap();
        for &runner in runners.iter() {
            let runner = unsafe { &*(runner as *const Runner) };
            // (Not for good: a program that keeps its lock is left out, #563.)
            let Some(_hold) = otw_vm::kernel::lock::Hold::look_within(&runner.lock, core::time::Duration::from_millis(200)).got() else { continue };
            let modules = runner.modules.borrow().iter().map(|m| (m.name.clone(), m.image_base as u64, m.size as u64)).collect();
            spaces.push((runner.space.root, runner.name.clone(), modules));
        }
    }
    // Where program code was sampled: (space, module) to its offsets.
    let mut sampled: BTreeMap<(usize, usize), Vec<u32>> = BTreeMap::new();
    let module_of = |space: u64, at: u64| -> Option<(usize, usize)> {
        let index = spaces.iter().position(|(root, _, _)| *root == space)?;
        let module = spaces[index].2.iter().position(|(_, base, size)| at >= *base && at < base + size)?;
        Some((index, module))
    };
    for s in samples.iter().filter(|s| s.kind == crate::profile::USER) {
        if let Some((space, module)) = module_of(s.space, s.at) {
            sampled.entry((space, module)).or_default().push((s.at - spaces[space].2[module].1) as u32);
        }
    }
    // The exports nearest those offsets: one pass over each sampled
    // module's exports, under its program's lock again (if it still runs,
    // with the module where it was).
    let mut names: BTreeMap<(usize, usize, u32), (u32, String)> = BTreeMap::new();
    {
        let runners = RUNNERS.lock().unwrap();
        for (&(space, module), rvas) in &sampled {
            let Some(runner) = runners.iter().map(|&r| unsafe { &*(r as *const Runner) }).find(|r| r.space.root == spaces[space].0) else { continue };
            let Some(_hold) = otw_vm::kernel::lock::Hold::look_within(&runner.lock, core::time::Duration::from_millis(200)).got() else { continue };
            let (name, base, _) = &spaces[space].2[module];
            let modules = runner.modules.borrow();
            let Some(loaded) = modules.iter().find(|m| m.image_base as u64 == *base && &m.name == name) else { continue };
            let image_base = loaded.image_base;
            let exports = loaded.exports_by_name.iter().map(|(name, &va)| (va.wrapping_sub(image_base), name.as_str()));
            for (rva, near) in rvas.iter().zip(otw_vm::kernel::symbols::nearest(exports, rvas)) {
                if let Some(near) = near {
                    names.insert((space, module, *rva), near);
                }
            }
        }
    }
    // Summed by what they were, as numbers (cheap), and named once per
    // place; stepping aside now and then for the desktop (`report`: a
    // format! per sample, in the desktop's loop, held its input up: #105).
    let total = samples.len() as u64;
    let mut idle = 0u64;
    let mut user = 0u64;
    // Program code: (module, offset in it), or (none, address).
    let mut program: BTreeMap<(Option<(usize, usize)>, u64), u64> = BTreeMap::new();
    // Kernel work: (tag, 0), or (0, task) when not tagged.
    let mut work: BTreeMap<(usize, u64), u64> = BTreeMap::new();
    // Kernel code outside tagged work: (task, address).
    let mut code: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    let mut steps = crate::report::Steps::new();
    for s in &samples {
        steps.step();
        match s.kind {
            crate::profile::IDLE => idle += 1,
            crate::profile::USER => {
                user += 1;
                let key = match module_of(s.space, s.at) {
                    Some((space, module)) => (Some((space, module)), s.at - spaces[space].2[module].1),
                    None => (None, s.at & !0xFF),
                };
                *program.entry(key).or_default() += 1;
            }
            crate::profile::KERNEL_CODE => *code.entry((s.task, s.at & !0xF)).or_default() += 1,
            _ => {
                let key = if crate::profile::name(s.at as usize).is_empty() { (0, s.task) } else { (s.at as usize, 0) };
                *work.entry(key).or_default() += 1;
            }
        }
    }
    let mut kernel: BTreeMap<String, u64> = BTreeMap::new();
    let mut by_module: BTreeMap<String, u64> = BTreeMap::new();
    let mut places: BTreeMap<String, u64> = BTreeMap::new();
    let mut kernel_code: BTreeMap<String, u64> = BTreeMap::new();
    for ((module, at), count) in program {
        steps.step();
        let (module_name, place) = match module {
            Some((space, module)) => {
                let name = &spaces[space].2[module].0;
                let rva = at as u32;
                let place = match names.get(&(space, module, rva)) {
                    Some((e, n)) if rva - e < 0x1000 => alloc::format!("{name}!{n}+{:#x}", rva - e),
                    _ => alloc::format!("{name}+{:#x}", rva & !0xFF),
                };
                (name.clone(), place)
            }
            None => (String::from("?"), alloc::format!("{at:#x}")),
        };
        *by_module.entry(module_name).or_default() += count;
        *places.entry(place).or_default() += count;
    }
    for ((tag, task), count) in work {
        let key = if tag == 0 { alloc::format!("[task {task}]") } else { String::from(crate::profile::name(tag)) };
        *kernel.entry(key).or_default() += count;
    }
    for ((task, at), count) in code {
        *kernel.entry(alloc::format!("[task {task}]")).or_default() += count;
        // (With OTW_PROFILE_RIPS, by place only: see them with the linker's map.)
        let key = if option_env!("OTW_PROFILE_RIPS").is_some() { alloc::format!("{at:#x}") } else { alloc::format!("{task}@{at:#x}") };
        *kernel_code.entry(key).or_default() += count;
    }
    let top = |map: BTreeMap<String, u64>, n: usize| -> String {
        let mut v: Vec<(String, u64)> = map.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.iter().take(n).map(|(k, c)| alloc::format!("{k} {:.1}%", *c as f64 * 100.0 / total as f64)).collect::<Vec<_>>().join(", ")
    };
    let kernel_total = total - idle - user;
    let lines = [
        alloc::format!(
            "OTW kernel: [profile] {} samples: idle {:.1}%, programs {:.1}%, kernel {:.1}%",
            total,
            idle as f64 * 100.0 / total as f64,
            user as f64 * 100.0 / total as f64,
            kernel_total as f64 * 100.0 / total as f64
        ),
        alloc::format!("OTW kernel: [profile] kernel: {}", top(kernel, 25)),
        alloc::format!("OTW kernel: [profile] kernel code (image offsets): {}", top(kernel_code, if option_env!("OTW_PROFILE_RIPS").is_some() { 400 } else { 80 })),
        alloc::format!("OTW kernel: [profile] modules: {}", top(by_module, 12)),
        alloc::format!("OTW kernel: [profile] places: {}", top(places, 25)),
    ];
    for line in lines {
        crate::sched::yield_now();
        log!("{line}");
    }
}
