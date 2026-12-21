# Bounded execution: fuel + host interrupt (Phase 1)

Host contract for running untrusted JS with a hard work bound. Boa remains
the shipped default in the embedding browser; this is the safety veto that
must pass before any renderer integration is even discussed.

## API

```rust
engine.set_fuel(Some(1_000_000));        // arm budget (None = unbounded)
let _ = engine.eval(src, false);
if let Some(t) = engine.terminated() {   // FuelExhausted | Interrupted
    // host outcome — JS try/catch/finally never observed it
}
let handle = engine.interrupt_handle();  // Arc<AtomicBool>, set from any thread
engine.clear_interrupt();                // sticky flag: clear before re-entry
engine.collect_garbage();                // cycle collector, reclaimed count
```

## Contract

- **One budget, every entry point.** Eval, host callbacks, promise/microtask
  jobs, and generators all draw from the same fuel budget. There is no
  per-entry reset; a job scheduled by a script that already burned its
  budget terminates immediately.
- **Real work counter.** One unit per tree-walker statement/expression node;
  1024 units per 1024 bytecode-VM dispatches (cadence check, not pc-derived).
- **Uncatchable termination.** Termination is `Abrupt::Terminated`, not a JS
  throw: `try/catch` cannot observe it and `finally` does not run (running
  more JS after the bound would defeat it). It unwinds to the host, which
  reads `Engine::terminated()`. The microtask checkpoint is skipped after
  termination.
- **Interrupt is sticky.** Once set, every entry terminates until the host
  clears it — no silent resume.
- **JIT capped while armed.** Machine code has no cadence checks, so while
  fuel is armed or an interrupt is pending, tier selection caps at the
  bytecode VM / tree-walker (all JIT entry points guarded: compiled chunk,
  JIT-fast, identity-cached, unary-map, AOT-native). Phase 2 (backedge poll
  in JIT code) would lift this; until then bounded runs do not get JIT speed
  and benchmarks must say so.
- **Native ops are not preemptible.** A single long native call (e.g. a huge
  string/regexp operation) runs to completion; fuel only bounds JS-level
  work between native calls. Hosts needing a wall-clock bound must also use
  process isolation.
- **GC:** the cycle collector exists (trial deletion, auto past 100k live
  objects, `MAX_LIVE` 3M objects — a count, not bytes). `collect_garbage()`
  runs it on demand; `Engine` drop collects too. Qualified: collect-on-drop
  reclaims unreachable cycles at drop time only — it is **not** realm
  teardown (roots such as globals/closures/events/jobs are not proven
  released while the engine lives), and freed objects may not return RSS
  to the OS (allocator retention). Hosts must measure an RSS plateau over
  repeated recycle cycles, or use process recycle, before claiming
  teardown. Realm-teardown proof remains Phase 2.

## Not yet (Phase 2)

- JIT backedge interrupt/fuel poll (lift the tier cap).
- Byte-based memory limit (today: object-count `MAX_LIVE` only).
- Realm teardown proof (roots released + reclamation measured) vs
  process-recycle decision.
- Embed isolation hostile suite (FS/network/process reachability,
  prototype pollution into host, reentrant callback during termination).
