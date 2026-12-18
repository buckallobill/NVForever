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

-- [observed: FalloutNV.esm, PowerShell binary read of CELL children REFR
-- NAME/DATA and base OBND]. Diner tops are 55 above origin, casino tops 56.
-- Aim towards the open edge, keeping the gap row inside the tabletop.
local knives = {
    -- 001083AA dinertable04NV (-451.67,-284.84,3456), east edge.
    { "GSProspectorSaloonInterior", -438, -285, 3511, 90 },
    -- 0011934A NVCasinoTableC (1455.04,850.5,11392), west between chairs.
    { "BCSaloonInterior", 1417, 850, 11448, -90 },
    -- 001614F2 NVCasinoTableC (2171,2182,13593), west opposite chairs.
    { "FreesideAtomicWrangler", 2133, 2182, 13649, -90 },
    -- 000A558C DinerTable02 (2860.34,3404.8,7296), east side.
    { "VikkiAndVance", 2874, 3405, 7351, 90 },
    -- 0014D44E dinertable04NV (2199,1842,9328), north side.
    { "MojaveOutpostBarracks01", 2199, 1855, 9383, 0 },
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
