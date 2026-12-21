//! Bounded execution (fuel + host interrupt) hostile tests.
//! Termination must be uncatchable by JS try/catch/finally, must cover every
//! entry point (eval, callback, microtask job), and the engine must run the
//! next script normally once the host clears/re-arms the bound.
use lumen::{Completion, Engine, Termination};
use std::sync::atomic::Ordering;

fn terminated(e: &Engine) -> Termination {
    e.terminated().expect("expected bounded-execution termination")
}

#[test]
fn fuel_stops_infinite_loop_uncatchable() {
    let mut e = Engine::new();
    e.set_fuel(Some(100_000));
    // try/catch/finally must not observe or swallow termination; the finally
    // assignment must not run either.
    let _c = e
        .eval(
            "globalThis.fin = 0; try { while (true) {} } catch (x) { globalThis.fin = 1; } finally { globalThis.fin = 2; }",
            false,
        )
        .unwrap();
    assert_eq!(terminated(&e), Termination::FuelExhausted);
    e.set_fuel(None);
    match e.eval("globalThis.fin", false).unwrap() {
        Completion::Value(v) => assert_eq!(v, "0"),
        _ => panic!("next script must run after clearing fuel"),
    }
}

#[test]
fn fuel_covers_microtask_jobs() {
    let mut e = Engine::new();
    e.set_fuel(Some(200_000));
    // The script itself finishes; the infinite loop is in a promise job.
    // Jobs draw from the same budget — no per-entry reset.
    let _c = e
        .eval(
            "Promise.resolve().then(() => { while (true) {} }); 1",
            false,
        )
        .unwrap();
    assert_eq!(terminated(&e), Termination::FuelExhausted);
}

#[test]
fn fuel_covers_nested_callbacks() {
    let mut e = Engine::new();
    e.set_fuel(Some(200_000));
    let _c = e
        .eval(
            "function spin() { while (true) {} } [1].forEach(spin);",
            false,
        )
        .unwrap();
    assert_eq!(terminated(&e), Termination::FuelExhausted);
}

#[test]
fn interrupt_from_another_thread() {
    let mut e = Engine::new();
    let handle = e.interrupt_handle();
    let setter = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        handle.store(true, Ordering::Relaxed);
    });
    let _c = e.eval("while (true) {}", false).unwrap();
    assert_eq!(terminated(&e), Termination::Interrupted);
    setter.join().unwrap();
    // Sticky: re-entry without clearing terminates again immediately.
    let _c = e.eval("1 + 2", false).unwrap();
    assert_eq!(terminated(&e), Termination::Interrupted);
    e.clear_interrupt();
    match e.eval("1 + 2", false).unwrap() {
        Completion::Value(v) => assert_eq!(v, "3"),
        _ => panic!("next script must run after clearing interrupt"),
    }
}

#[test]
fn unbounded_by_default_and_budget_observable() {
    let mut e = Engine::new();
    assert_eq!(e.fuel_remaining(), None);
    match e
        .eval(
            "let s = 0; for (let i = 0; i < 10000; i++) s += i; s",
            false,
        )
        .unwrap()
    {
        Completion::Value(v) => assert_eq!(v, "49995000"),
        _ => panic!("unbounded run must complete"),
    }
    e.set_fuel(Some(1_000_000));
    match e.eval("1 + 2", false).unwrap() {
        Completion::Value(v) => assert_eq!(v, "3"),
        _ => panic!("small script within budget must complete"),
    }
    let left = e.fuel_remaining().unwrap();
    assert!(left < 1_000_000, "fuel must be charged, left={left}");
}

#[test]
fn snapshot_checkpoint_skipped_after_termination() {
    // Deterministic host checkpoint: the snapshot body queues a microtask
    // that would set a flag, then spins. Fuel terminates the body, so the
    // post-entry checkpoint must not run the queued job (same guard as eval).
    let mut e = Engine::new();
    let blob = lumen::compile_snapshot(
        "globalThis.jobRan = 0; Promise.resolve().then(() => { globalThis.jobRan = 1; }); while (true) {}",
    )
    .unwrap();
    e.set_fuel(Some(100_000));
    let _c = e.eval_snapshot(&blob, false).unwrap();
    assert_eq!(terminated(&e), Termination::FuelExhausted);
    e.set_fuel(None);
    match e.eval("globalThis.jobRan", false).unwrap() {
        Completion::Value(v) => assert_eq!(v, "0", "queued job must not run after termination"),
        _ => panic!("next script must run after clearing fuel"),
    }
}

#[test]
fn module_checkpoint_skipped_after_termination() {
    let mut e = Engine::new();
    e.set_fuel(Some(100_000));
    let _c = e
        .eval_module(
            "globalThis.jobRan = 0; Promise.resolve().then(() => { globalThis.jobRan = 1; }); while (true) {}",
            "entry",
            |_, _| None,
        )
        .unwrap();
    assert_eq!(terminated(&e), Termination::FuelExhausted);
    e.set_fuel(None);
    match e.eval("globalThis.jobRan", false).unwrap() {
        Completion::Value(v) => assert_eq!(v, "0", "queued job must not run after termination"),
        _ => panic!("next script must run after clearing fuel"),
    }
}

#[test]
fn collect_garbage_reclaims_cycles() {
    let mut e = Engine::new();
    e.eval(
        "globalThis.keep = null; (() => { let a = {}; a.self = a; let b = { a }; a.b = b; })();",
        false,
    )
    .unwrap();
    let reclaimed = e.collect_garbage();
    assert!(reclaimed >= 2, "cycle objects reclaimed, got {reclaimed}");
}
