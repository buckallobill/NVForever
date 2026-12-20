# A co-op guest and a control panel that opens a door

Why a guest could not enter Vault 3, and what NVForever does about it.

## Facts

- Vault 3's door control pad is ACTI 0x000F2DF8 (placed as REFR 0x00176AAE), with the
  object script V03ControlPodScript (SCPT 0x000F2DF5). The placed pad is linked (XLKR) to
  the vault door REFR 0x000F26FD, which has the teleport data (XTEL). [observed:
  FalloutNV.esm records, read with `fnvtool esm decode --formid` for 0x000F2DF8 (ACTI),
  0x00176AAE (REFR, XLKR) and 0x000F26FD (REFR, XTEL), and `fnvtool script decompile --form
  0x000F2DF5` for the script's owner, 2026-12-05; the test
  `crates/fnv-game/tests/coop_guest_panel_data.rs` checks the same ids]
- The pad answers the player's press with its OnActivate block, which starts the handle's
  animation. The door itself is opened later, by the pad's GameMode block: once the
  animation has ended it activates the linked reference with the player as the activator,
  which takes the player through the door. [observed: the script's compiled blocks in
  FalloutNV.esm, read with `fnvtool script decompile --form 0x000F2DF5`, 2026-12-05]
- The GECK wiki says `<ref>.Activate <actionRef>` activates the calling reference with the
  named reference as the activator. [documented: https://geckwiki.com/index.php?title=Activate]

## Why a guest got stuck

A replication guest's game runs no world reference's script (a design of co-op: the host
runs the world). The guest's press ran the OnActivate block, but the GameMode block that
opens the door never ran. [design]

## What NVForever does

When a guest's own hand activation of a reference runs its OnActivate block, and the
reference's script has a GameMode block that calls `Activate` with the player on a local
reference variable and reads `GetLinkedRef`, the script runs in the guest's game for 10 s
(`Game::guest_own_refs`, the mechanism the guest's doctor uses), so the block opens the
door for the guest. The test is made on the compiled script, never on a name. The 10 s is
room for the handle's animation [design]. Items and spells such a script changes of the
guest stay the guest's own (`Game::guest_service`). Single player, and a co-op host, run
every world script as before and are unchanged. [design]
