# What do IsPluginInstalled and GetPluginVersion answer for "itr-nvse" with ITR NVSE 2.3.0?

Priority: P3
Needs: any save; unattended; ITR NVSE 2.3.0 installed (xNVSE 6.4.9).
Spec: #9040, docs/spec-notes/ext-version.md §5 (the `"itr-nvse"` row), §6.

NVForever reports `IsPluginInstalled "itr-nvse"` 1 and `GetPluginVersion "itr-nvse"`
20300 (`fnv_script::vm::jip::PLUGINS`) [observed, operator report: ext-itr.md records the
2026-12-04 `itr230` run as "`itr-nvse` 20300 (2.3.0)"; the raw rows of the steps
`itr230.meta.installed` and `itr230.meta.version` are not in the repository].

Run the first steps of `tools/capture/jip-probes/itr230.steps.json` (`itr230.meta.*`) and
report the two values. If you can, also report the answers for `"ITR NVSE"` and `"ITR"`
(another registered name would be 0 / -1), and the line ITR writes to `nvse.log` when it
loads (its registered name and version). If Trooper Uncut's `TrooperITRMessage` check
script is on hand, report the function, the name and the number it compares.
