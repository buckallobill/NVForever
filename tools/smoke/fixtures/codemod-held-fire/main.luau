-- SPDX-License-Identifier: GPL-3.0-or-later
-- The ammunition the scenario gives the player: each round that leaves takes one.
local ammo = nil
local holding = true
local before = nil
local since_release = nil
local said_fired = false
local light_taken = false

local function rounds()
    return inventory.count(refs.player(), ammo)
end

local function hold_step(dt)
    assert(input.hold_fire())
    assert(hud_overlay.hide_crosshair())
    local trigger = assert(input.control_state("Use"))
    if trigger.just_pressed then
        before = rounds()
        since_release = nil
        log.info("trigger down while gunfire is held")
    elseif trigger.just_released and before then
        since_release = 0
    end
    if not since_release then return end
    since_release += dt
    -- Half a second later any round of that press would have left.
    if since_release < 0.5 then return end
    if rounds() == before then
        log.info("no round left while gunfire was held")
    else
        log.warn("a round left while gunfire was held")
    end
    holding = false
end

function on_init()
    ammo = forms.resolve("FalloutNV.esm", 0x08ED03)
    events.subscribe("tick")
end

function on_event(kind, data)
    if kind ~= "tick" then return end
    if holding then
        hold_step(data.dt)
    elseif not said_fired and rounds() < before then
        said_fired = true
        log.info("a round left after gunfire was let go")
    end
    if not light_taken then
        local fired, label, hold = input.take_light_toggle()
        assert(fired ~= nil, "take_light_toggle failed")
        if fired then
            light_taken = true
            log.info(`light toggle taken: {label}, hold {hold}`)
        end
    end
end
