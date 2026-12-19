-- Clockwise yaw turns local +Y into the wall. The face looks along -Y:
-- north wall 0 faces south, east 90 west, south 180 north, west -90 east.
-- Face at +1.1, back at +3.8. Offset the origin into the room by
-- 3.8 * BoardFrame.k (~3.81) from the vanilla wall plane.
local boards = {
    -- East side of the partition at x=16, between posters at -483 and -347.
    { "GSProspectorSaloonInterior", 19.81, -414, 3576, -90 },
    -- North wall y=1008, down the aisle between the two casino tables.
    { "BCSaloonInterior", 1578, 1004.19, 11512, 0 },
    -- North wall y=3392, between the poster at 2400 and column at 2531.
    { "FreesideAtomicWrangler", 2464, 3388.19, 13712, 0 },
    -- North wall y=2703.5, west of the posters and bench, over the mat aisle.
    { "MojaveOutpostBarracks01", 2100, 2699.69, 9448, 0 },
}

-- Original-mod locations [observed: the original Five Finger Fillet plugin's knife
-- refs]. z is the original table top (place() adds the 23 the origin sits above the surface).
-- Yaw points from the table out to the open side where the player stands (clockwise
-- from north: east 90, south 180, west -90). The engine takes the stage yaw from the
-- player's own heading, so the knife's yaw only sets how the knife lies [observed].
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
