//! A stage that said no to an import is not asked again; one that said
//! yes is, and a call without a route asks every time (#2888): counted
//! asks, no clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `calls` calls of the import at `index`, each asking `stage`, which
/// says `answer`: what the calls heard, and how often the stage was
/// asked.
fn called(routes: &Routes, index: usize, stage: u8, calls: usize, answer: bool) -> (Vec<bool>, usize) {
    let asked = Cell::new(0);
    let heard = (0..calls)
        .map(|_| {
            let route = routes.of(index, 4);
            let open = route.open(stage, || {
                asked.set(asked.get() + 1);
                answer
            });
            routes.keep(index, &route);
            open
        })
        .collect();
    (heard, asked.get())
}

#[test]
fn a_stage_that_said_no_is_asked_once() {
    let routes = Routes::new();
    assert_eq!(called(&routes, 1, 5, 1000, false), (vec![false; 1000], 1));
    // Kept: whatever it would say now.
    assert_eq!(called(&routes, 1, 5, 3, true), (vec![false; 3], 0));
}

#[test]
fn a_stage_that_says_yes_is_asked_on_every_call() {
    let routes = Routes::new();
    assert_eq!(called(&routes, 1, 5, 10, true), (vec![true; 10], 10));
    // And its no, when it comes, is kept from then on.
    assert_eq!(called(&routes, 1, 5, 10, false), (vec![false; 10], 1));
}

#[test]
fn each_import_and_each_stage_has_its_own_answer() {
    let routes = Routes::new();
    assert_eq!(called(&routes, 0, 0, 2, false), (vec![false; 2], 1));
    assert_eq!(called(&routes, 0, 63, 2, false), (vec![false; 2], 1), "the last stage");
    assert_eq!(called(&routes, 0, 1, 2, true), (vec![true; 2], 2), "another stage of the import");
    assert_eq!(called(&routes, 3, 0, 2, true), (vec![true; 2], 2), "the stage, of another import");
    assert_eq!(routes.of(0, 4).no(), 1 | 1 << 63);
    assert_eq!(routes.of(3, 4).no(), 0);
}

#[test]
fn a_call_without_a_route_asks_every_time_and_keeps_nothing() {
    // The subsystem's own call.
    let route = Route::default();
    let asked = Cell::new(0);
    for _ in 0..5 {
        assert!(!route.open(2, || {
            asked.set(asked.get() + 1);
            false
        }));
    }
    assert_eq!((asked.get(), route.no()), (5, 0));
    // An import past the process's list, and a stage past a route's room.
    let routes = Routes::new();
    assert_eq!(called(&routes, 4, 2, 5, false), (vec![false; 5], 5));
    assert_eq!(called(&routes, 9, 2, 5, false), (vec![false; 5], 5));
    assert_eq!(called(&routes, 1, Route::STAGES, 5, false), (vec![false; 5], 5));
    assert_eq!(routes.of(1, 4).no(), 0);
}

#[test]
fn one_call_asks_a_stage_once_and_hears_the_same_again() {
    let route = Routes::new().of(0, 1);
    let asked = Cell::new(0);
    let ask = || {
        route.open(7, || {
            asked.set(asked.get() + 1);
            false
        })
    };
    assert_eq!((ask(), ask(), asked.get()), (false, false, 1));
}

#[test]
fn threads_add_to_an_imports_route_without_losing_each_others() {
    let routes = std::sync::Arc::new(Routes::new());
    let _ = routes.of(0, 2);
    let threads: Vec<_> = (0..8u8)
        .map(|thread| {
            let routes = routes.clone();
            std::thread::spawn(move || {
                for round in 0..200u8 {
                    let route = routes.of(1, 2);
                    let stage = thread * 8 + round % 8;
                    assert!(!route.open(stage, || false));
                    routes.keep(1, &route);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(routes.of(1, 2).no(), u64::MAX, "every stage any thread heard say no");
    assert_eq!(routes.of(0, 2).no(), 0);
}
