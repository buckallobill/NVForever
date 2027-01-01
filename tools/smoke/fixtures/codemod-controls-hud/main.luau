-- SPDX-License-Identifier: GPL-3.0-or-later
-- The smoke scenario codemod-controls-hud. Until the first light toggle, which this mod
-- takes, it holds fire and hides the crosshair. From then on it asks for nothing.

local PLAYER = 0x14
-- The 10mm rounds the scenario gives the player.
local AMMO = 0x00004241
-- Ticks the crosshair has been held off before its state is read.
local SETTLED = 30

local holding = true
local hidden_ticks = 0
local crosshair_told = false
local carried = 0
local shot_told = false

function on_init()
    events.subscribe("tick")
end

local function hold()
    assert(input.hold_fire())
    assert(hud_overlay.hide_crosshair())
    hidden_ticks += 1
    if hidden_ticks > SETTLED and not crosshair_told then
        local mark = assert(hud_overlay.crosshair())
        if mark.visible then
            crosshair_told = true
            log.info("crosshair hidden, the game's own still counts as shown")
        end
    end
end

function on_event(kind)
    if kind ~= "tick" then
        return
    end
    local rounds = inventory.count(PLAYER, AMMO)
    if not holding then
        if rounds < carried and not shot_told then
            shot_told = true
            log.info(string.format("fire let go: %d round left the gun", carried - rounds))
        end
        return
    end
    -- The rounds may arrive after the first tick.
    carried = math.max(carried, rounds)
    hold()
    local fired, label = input.take_light_toggle()
    assert(fired ~= nil, "the light toggle was refused")
    if fired then
        holding = false
        log.info(string.format("fire held: %d of %d rounds left the gun", carried - rounds, carried))
        log.info("light toggle taken from " .. tostring(label))
    end
end
