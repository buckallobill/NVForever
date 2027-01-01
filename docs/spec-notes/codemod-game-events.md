# Code mod gameplay notifications

[design] An authoritative detonation produces one event for subscribers, independently
of the number of victims. In co-op only the host simulation emits events.
Guest effects and water splashes are excluded. Unknown weapon and shooter IDs
use zero. A placed explosion's own reference does not identify a shooter.
A mod projectile with a positive impact radius also detonates. Its event uses
zero for the absent explosion record, weapon and force. Its splash hits share
the impact point as their centre. The queue uses the existing event limit and
ownership rules.

[design] Only a subscribed pre-damage callback can read the additional origin record.
Each point can be absent. A known blast centre belongs to the explosion, while
source and victim positions use available actor positions with reference fallbacks.
The host clears the record before propagating a guest error.

[design] An explicit local Pip-Boy selection sets one pending bit on the registered
station. Repeated picks coalesce. Switching off never creates a pick. Only its current
owner can consume it. Rollback restores a consumed bit on a surviving station.
A rejected function result restores its reads. A Luau warning restores only
the failing callback's picks so the next audio callback can retry immediately.
A trap rolls back the whole audio pass.
Queued travel discards pending input before scripts run. Load, station removal
and owner retirement also discard it.
