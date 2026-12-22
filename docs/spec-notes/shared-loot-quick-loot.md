# Built-in Quick Loot in co-op

[documented] At `a387cb135d`, `engine/nvf-play/src/quick_loot.rs` (`follow`, `Shown::take`)
uses a separate list to move stacks. Only loose references send pickup events.
`engine/nvforever/src/coop/loot.rs` (`guest_reads` and its caller) tracks the full
container menu without a pickpocket model. See `docs/design/coop-social.md`, Shared loot.

[design] When the host shares loot, the guest must release a visible container or
body list before reading either take key. Keep the crosshair target so the same
Activate press can open the ordinary menu. Leave pockets, hosts and solo play alone.
