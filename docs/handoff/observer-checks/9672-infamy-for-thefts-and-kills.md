# How much infamy does a theft or a kill give, and must someone see it?

Priority: P2
Needs: a save in Goodsprings with the reputation at 0, unattended; a fresh load for each run
Spec: #9672, [reputation.md](../../spec-notes/reputation.md) §2 and §3

NVForever adds 2 infamy for a theft, with every reputation the owner's factions name, and 30
for a kill, once for each of the victim's factions that names one (#9873), when anyone (for a
kill, anyone but the victim) detects the player at that moment, self-defence included; nothing
else gives infamy. In the original a kill in self-defence gave 2 (reputation.md §2). The 30 for a kill is [observed] once
([disguises.md](../../spec-notes/disguises.md), NCR); a murder at Cottonwood Cove gave 60
([observer-checks.md](../observer-checks.md), 203). The rest is [hypothesis].

`GetReputation RepNVGoodsprings 0` (infamy) before and 5 s after each act:

1. Steal one owned item in a store, detected by its owner (`GetDetected` 1). Take goods that
   lie there: ones placed and given an owner by script count as no theft
   [observed 2026-12-26: p61h_infamy_long_9672].
2. The same undetected.
3. Two items at once, and one item of high value: is the amount per item, per act or by value?
4. Kill a settler before a witness of no faction that did detect the player.
5. Let a settler attack first and kill it, detected: once more. It gave 2 infamy in the one
   run so far (reputation.md §2). Is the 2 for the kill or for a hit?
6. Hit one without killing it; pick an owned lock; trespass; each detected.

Answered, in reputation.md §2: a seen kill (30 for each of the victim's factions that names
the reputation, up to the scale), a kill the victim alone saw, an unseen kill.

The job p61l_infamy_store_and_kills_9672 (tools/capture/jobs/make_observer_o57_jobs.py; written,
not run) does 1 to 5 and the hit, in Chet's store and by the runway. It goes indoors by `coc`.

Report the change for each. Observer check
6091-companions-scripted-fights-and-console-reputation, step 4, asks the same of hostile Powder
Gangers.
