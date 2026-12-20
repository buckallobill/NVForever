-- Clockwise yaw turns local +Y into the wall. The face looks along -Y:
-- north wall 0 faces south, east 90 west, south 180 north, west -90 east.
-- Face at +1.1, back at +3.8. Offset the origin into the room by
-- 3.8 * BoardFrame.k (~3.81) from the vanilla wall plane.
-- Original-mod locations [observed: the original Darts plugin's placements]. Each
-- origin is the original's moved 2.0 units toward the wall (the original sat 5.8 off
-- the wall plane, ours 3.81), along the board's back direction (sin yaw, cos yaw).
local boards = {
    -- Original location. North wall (+Y is the back), original origin (90.3, 106.1).
    { "GSProspectorSaloonInterior", 90.3, 108.1, 3563.7, 0 },
    -- Original location. North wall y=1008, original origin y=1002.2. Same spot as
    -- vanilla BulletinBoard03 0x00119349 and the target 0x0011989D (see on_init).
    { "BCSaloonInterior", 1340.8, 1004.2, 11513.9, 0 },
    -- Original location. West wall, face looking east; original origin (-1187.7, -1658.2),
    -- back direction (-0.9995, -0.0314) at yaw -91.8.
    { "NellisHangar2", -1189.70, -1658.26, 107.5, -91.8 },
    -- Original location. North wall (+Y is the back), original origin y=2619.0.
    { "FreesideAtomicWrangler", 2562.7, 2621.0, 13705.2, 0 },
    -- Original location. North wall (+Y is the back), original origin y=-544.5.
    { "QJOffice", 2169.8, -542.5, 18805.7, 0 },
}

local knives = {
    -- Original location. dinertable01NV (-422.4,-579.9), booths north and south of it:
    -- the open side is east.
    { "GSProspectorSaloonInterior", -379.1, -576.6, 3511.3, 90 },
    -- Original location. East end of a long table (bottles and glasses run west);
    -- stools stand along its south side.
    { "MojaveOutpostBarracks01", 2191.5, 2072.0, 9404.0, 180 },
    -- Original location. NVCasinoTableC (1695.5,842.7): the knife is on the rim between
    -- the chairs at south and west, so the player stands out that way (bearing 205).
    { "BCSaloonInterior", 1677.1, 803.8, 11448.2, 205 },
    -- Original location. North edge of the bar top (items run south from y=1961);
    -- open floor to the north.
    { "FreesideAtomicWrangler", 2623.1, 1961.1, 13666.6, 0 },
    -- Original location. West edge of the bar top; the stools stand on the west.
    { "VikkiAndVance", 2817.0, 4646.3, 7374.3, -90 },
}

local function place(object, rows, pitch, height)
    for _, row in ipairs(rows) do
        local cell = forms.by_editor_id(row[1])
        if cell then
            local ref, err = content.spawn_world_ref({
                base = object.form_id, cell = cell,
                position = { x = row[2], y = row[3], z = row[4] + height },
                rotation = { x = pitch, y = 0, z = math.rad(row[5]) }, scale = 1,
            })
            if not ref then
                log.warn(row[1] .. ": " .. tostring(err and err.message))
            end
        else
            log.warn("Minigame cell missing: " .. row[1])
        end
    end
end

function on_init()
    -- Our Big Horn board overlaps the vanilla bulletin board and target, as in the
    -- original mod. script.call("Disable", ref, {0}) needs the game.write permission.
    -- [unverified at runtime: whether these refs resolve at on_init and stay disabled
    -- across cell reloads]
    for _, id in ipairs({ 0x00119349, 0x0011989D }) do
        local _, err = script.call("Disable", id, { 0 })
        if err then
            log.warn("Disable " .. string.format("%08X", id) .. ": " .. tostring(err.message))
        end
    end
    local board = assert(content.define_world_object({
        key = "dartboard", kind = "activator", name = "Dartboard",
        model = "assets/dartboard.glb",
    }))
    place(board, boards, 0, 0)
    local knife = assert(content.define_world_object({
        key = "fillet_knife", kind = "activator", name = "Five Finger Fillet",
        model = [[meshes\weapons\1handmelee\combatknife.nif]],
    }))
    -- WeapKnifeCombat OBND extends to +25 Y. Pitch +90 sends +Y down,
    -- leaving two units of blade embedded [design].
    place(knife, knives, math.rad(90), 23)
end
