-- SPDX-License-Identifier: GPL-3.0-or-later
local delay = 0
local reported = false

function on_init()
    events.subscribe("tick")
end

function on_event(kind, data)
    if kind ~= "tick" then return end
    delay -= data.dt
    if delay > 0 then return end
    delay = 0.35

    local player = refs.player()
    local p = refs.position(player)
    local heading = refs.angle(player).z
    local x, y = math.sin(heading), math.cos(heading)
    local puff = {
        pos = {x=p.x+160*x-48*y, y=p.y+160*y+48*x, z=p.z+32},
        vel = {x=0,y=0,z=12}, color = {r=0.8,g=0.5,b=0.2},
        strength = 0.9, size = 34, lifetime = 1.5,
    }
    assert(vfx.emit_dust(puff))
    puff.pos = {x=p.x+160*x+48*y, y=p.y+160*y-48*x, z=p.z+32}
    puff.growth, puff.rise, puff.facing_light = 3, 18, true
    assert(vfx.emit_dust(puff))
    if not reported then
        log.info("both dust calls accepted")
        reported = true
    end
end
