# Visual code mod deadlines

[documented] Wasmtime 51.0.2 lets a store handle an expired epoch deadline
before it traps. `UpdateDeadline::Continue` sets a new deadline relative to the
current engine epoch. `UpdateDeadline::Interrupt` raises `Trap::Interrupt`.
See Wasmtime's `src/runtime/store.rs` (`Store::epoch_deadline_callback`,
`set_epoch_deadline`) and `src/runtime/vm/libcalls.rs` (`new_epoch`).

[design] Allow one renewal per visual tick, using the same 16 epochs as the
initial deadline. This gives a guest that was descheduled a chance to finish
without replaying its work or re-entering a trapped component. A continuously
running loop reaches the second deadline in about 16 ms with a 0.5 ms ticker.
Other traps still stop the visual tier immediately. The 1 ms admission target
and the frame budget are unchanged.
