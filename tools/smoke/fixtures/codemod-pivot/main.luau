-- SPDX-License-Identifier: GPL-3.0-or-later
local UPPER = 1.2
local vehicle = nil
local elapsed = 0
local said_way = false
local said_stop = false

function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "arm", name = "Arm", asset = "assets/arm.gltf",
        drive_kind = "wheeled", mass = 400,
        half_extents = {x=32,y=24,z=12},
        wheels = {},
        seats = {{role="driver", local_pos={x=0,y=0,z=20}, exit_offset={x=60,y=0,z=20}}},
    }))
    events.subscribe("tick")
end

function on_event(kind, data)
    if kind ~= "tick" then return end
    elapsed += data.dt
    if elapsed < 5 or said_stop then return end
    if not vehicle then
        local player = refs.player()
        local p, heading = refs.position(player), refs.angle(player).z
        vehicle = assert(vehicles.spawn_vehicle("arm", {
            x = p.x + 260*math.sin(heading), y = p.y + 260*math.cos(heading), z = p.z + 30,
        }))
        return
    end
    -- The target lies past the stop, so the part must end at UPPER. Asking again with
    -- the same limits keeps the progress and returns the angle reached so far.
    local angle = assert(vehicles.set_pivot_target(vehicle, "arm", {
        pitch = true, lower = 0, upper = UPPER, rate = 0.3, target = 2,
    }))
    if not said_way and angle > 0.3 and angle < 0.9 then
        said_way = true
        log.info(string.format("arm on the way at %.3f", angle))
    elseif math.abs(angle - UPPER) < 0.001 then
        said_stop = true
        log.info(string.format("arm at its stop at %.3f", angle))
    end
end
