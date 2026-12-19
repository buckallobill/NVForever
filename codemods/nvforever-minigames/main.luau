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

function on_init()
    local board = assert(content.define_world_object({
        key = "dartboard", kind = "activator", name = "Dartboard",
        model = "assets/dartboard.glb",
    }))
    for _, row in ipairs(boards) do
        local cell = forms.by_editor_id(row[1])
        if cell then
            local ref, err = content.spawn_world_ref({
                base = board.form_id, cell = cell,
                position = { x = row[2], y = row[3], z = row[4] },
                rotation = { x = 0, y = 0, z = math.rad(row[5]) }, scale = 1,
            })
            if not ref then
                log.warn(row[1] .. ": " .. tostring(err and err.message))
            end
        else
            log.warn("Dartboard cell missing: " .. row[1])
        end
    end
end
