-- SPDX-License-Identifier: GPL-3.0-or-later
-- The smoke scenario codemod-v04-additions: every 0.4 interface of #6540, #7405, #9732,
-- #9735 and #9740 that one game can show, each answer logged.

-- The cold campfire by Goodsprings Source (scenario campfire-light-vanilla).
local CAMPFIRE = 0x000E9B02
local PLAYER = 0x14

local function said(what, ok, err)
    log.info(what .. ": " .. (err and ("refused " .. tostring(err.code)) or tostring(ok ~= nil)))
end

function on_init()
    log.info("words: " .. nvf.lang_v04.language() .. " / " .. nvf.lang_v04.translate("Stir the ashes"))
    said("perk", nvf.content_v04.define_perk({
        key = "ashes", name = "Ash Stirrer", min_level = 2,
        icon = "interface\\icons\\pipboyimages\\perks\\perk_better_healing.dds",
        requirements = { { actor_value = 5, at_least = 1 } }, coop_only = true,
    }))
    said("premade", nvf.split_premades_v04.register({
        name = "Smoke Test", special = { 5, 5, 5, 5, 5, 5, 10 }, tags = { 41, 43, 45 }, trait = "SmallFrame",
    }))
    said("premade with a taken name", nvf.split_premades_v04.register({
        name = "Current character", special = { 5, 5, 5, 5, 5, 5, 10 }, tags = { 41, 43, 45 },
    }))
    said("revive item", nvf.coop_revive_v04.set_revive_item(0x00015169))
    log.info("downed: " .. #nvf.coop_revive_v04.downed_peers())
    said("second action", nvf.second_action_v04.set(CAMPFIRE, nvf.lang_v04.translate("Stir the ashes")))
end

function on_second_action(target)
    log.info(string.format("pressed on %08X", target))
    local near = nvf.world_read_v04.refs_near(target, 4096, nil, 16)
    log.info("near: " .. tostring(near ~= nil and #near > 0))
    local size = nvf.screen_v04.size()
    log.info("screen: " .. tostring(size ~= nil and size.width > 0 and size.height > 0))
    local down, err = nvf.actor_control_v04.knock_down(PLAYER, { x = 0, y = -120, z = 60 })
    log.info("player down: " .. (err and tostring(err.code) or tostring(down)))
    storage.set("pressed", "through")
end
