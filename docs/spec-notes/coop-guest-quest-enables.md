# Co-op guest quest scripts and placed references

[design] The host controls which placed references are enabled. During a guest's
periodic quest scripts and their synchronous stage results, Enable, Disable,
EnableAlt (SnigOn) and DisableAlt (SnigOff) have no effect on placed references.
The guard also applies to quest MenuMode blocks dispatched for loading, VATS
and held pages. An activation triggered by a quest runs its callbacks and
OnActivate block outside the guard. The guard resumes when control returns to
the quest. Console commands, host scripts and solo scripts retain their usual
behavior.

In FalloutNV.esm, Wild Wasteland SCPT 000ED510 (a GameMode block) enables REFR 000ED563
while the player has the trait perk 000ED568 and disables it when the perk goes
[observed: `fnvtool script decompile --unit "FalloutNV.esm|SCPT 0x000ED510"` over
FalloutNV.esm]. When only the guest had the trait, its quest made 000ED563 appear on
the guest, and the host's digest correction put it back about 2.5 seconds later: the
fade-in alone is 2 s [observed: `guest.log` of pair run ww228b, 2026-12-13, on the
build before the guard: "reference 0x000ED563 present" 12:02:29.126, "gone"
12:02:31.650; an earlier note of this file said about 0.6 s, which that log does not
show].

The guard replaces the first version of this fix, which synced enables through the wire.
On that first build, granting the trait to the guest with `addperk` no longer made the
guest's world diverge from the host's [observed: pair runs ww228a (host has the trait)
and ww228b (guest has the trait), build ww228-7a8d2717e, both sides reading the same
enabler, marker, R.O.U.S. and rat state]. Automated coverage includes the guard's
command dispatch, side-menu quest execution and activation handling.

The guard itself was pair-run on build e4c845bde1 with only the guest holding the trait
[observed: two windows in Broc Flower Cave, two reads of the references 55 seconds
apart]. Host and guest both read 000ED563, its marker 00162B3F and the eleven R.O.U.S.
disabled, and the eleven Giant Rats enabled and alive. The host logged no desync for
any of those references.
