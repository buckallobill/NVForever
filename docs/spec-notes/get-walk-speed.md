# GetWalkSpeed

[documented] The [GECK wiki entry](https://geckwiki.com/index.php?title=GetWalkSpeed)
is the source named by the checked-in catalogue (`schemas/script/functions.json`).
The catalogue describes opcode `0x108E` and condition `142` as returning the calling
actor's walk speed as a float.

[design] Recognize the calling actor through `FormId::PLAYER_REF` or the seeded actor
resolver (`Game::def_following`), covering placed `NPC_`, `CREA`, `LVLN`, and `LVLC`
references while returning `0.0` for non-actors, null (`0`), unknown, or missing
receivers. Clamp non-finite or negative `fMoveBaseSpeed` and result values to `0.0`.

[hypothesis] Compute walk speed as `fMoveBaseSpeed` (default `77.0` [observed: `FalloutNV.esm`
`GMST`, `docs/spec-notes/physics.md`]) multiplied by `Game::move_speed_mult` (`SpeedMult / 100`,
worn body armour speed share, and optional Agility speed tweak) and `Game::leg_speed_mult`
(crippled leg penalties). Exact original-game `GetWalkSpeed` return values (including whether
it reads a cached movement speed like `GetRunSpeed` in `docs/spec-notes/ext-last-core.md`,
whether stance/weapon-out/scale/sneak modifiers affect it, or how it behaves on non-actors)
have not been measured in the original game.
