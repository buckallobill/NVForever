-- SPDX-License-Identifier: GPL-3.0-or-later
-- The two bases used in the match-face-created-people scenario.
local donor = 0x0010FD30
local scout, left, right
local elapsed = 0

function on_init()
    events.subscribe("tick")
    scout = assert(content.define_npc({
        key = "scout", name = "Smoke Scout", clone_from = 0x00104C78, face_from = donor,
    }))
end

function on_event(kind, event)
    if kind ~= "tick" or not scout then return end
    elapsed += event.dt
    if elapsed < 3 then return end
    if not left then
        local p = refs.position(refs.player())
        local function spawn(base, dx)
            return assert(content.spawn_world_ref({
                base = base, position = { x = p.x + dx, y = p.y + 110, z = p.z },
                rotation = { x = 0, y = 0, z = math.pi },
            })).ref_id
        end
        left = spawn(scout.form_id, -40)
        right = spawn(donor, 40)
        return
    end
    if not refs.is_3d_loaded(left) or not refs.is_3d_loaded(right) then return end
    script.call("SetRestrained", left, {1})
    script.call("SetRestrained", right, {1})
    assert(left ~= right and scout.form_id ~= donor)
    assert(refs.base(left) == scout.form_id and refs.base(right) == donor)
    assert(actors.race(left) == actors.race(right))
    assert(actors.is_female(left) == actors.is_female(right))
    log.info("distinct bases with matching race and sex")
    scout = nil
end
