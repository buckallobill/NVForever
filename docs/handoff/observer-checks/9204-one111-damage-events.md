# What do One111's damage events pass, and what does a changed number do?

Priority: P2
Needs: any save with the 1111 NVSE plugin installed, a probe plugin or the console with
script-runner support; a target with armour (DT above 0) and one without; a gun, a melee
weapon and a grenade. Unattended.
Spec: #9204, [ext-one111.md](../../spec-notes/ext-one111.md) §2.1

The function pages name eleven `One:On…` events and say which value is ready in which of
them, but the events have no pages. What NVForever chose is listed in §2.1 [hypothesis].

1. Register a handler with four parameters for each event. In each, record a running count,
   `GetSelfAlt`, the four arguments (type and form), numbers 0-9, additional numbers 0-5, the
   flags and the four references. Fire one ordinary shot, one critical, one power attack and
   one grenade at each target, then one shot at the player.
2. **Order and arguments:** the count per event; which argument is what; whether the calling
   reference is the actor hit, the attacker or none.
3. **`One:OnCritDamageCalc`** for a hit that is no critical; the critical events for the
   grenade; `One:OnDamageLimbCalc` and `One:OnHitLimbExpl` for it.
4. **Number 0** in each event against the Health lost (JIP GetHitHealthDamage), and number 1
   against the weapon's record. The unit of the critical chance and the DR; the values of
   additional 4 and 5, and of number 6 against the armour's condition before and after.
5. **Changes**, one at a time, on the same shot: number 0 doubled in `One:OnPreDamageCalc`, in
   `One:OnDamageCalcDTCalc` and in `One:OnDamageCalc`; number 1 doubled on a target whose
   armour stops the shot; number 9 set to 0 in each event that has one; numbers 4, 5 and 6
   doubled. The Health, limb condition and armour condition lost each time.
6. **Cancelling:** `SetFunctionValue 0`, then `SetFunctionValue 1`, in `One:OnPreDamageCalc`;
   whether `One:OnCancelHit` runs, when, and with which flags.
7. `One:OnHitApplyEnchantmentEffect` with a weapon that has an object effect: its place in the
   count, and what setting number 9 to 0 and to 1 does.
