-- Proposed wall positions in game units, yaw clockwise in degrees into the wall.
-- One per vanilla cell. Check the engine's two rays before shipping.
local boards = {
    -- Continue the bar's east wall south past the stools, looking west across the aisle.
    { "GSProspectorSaloonInterior", -22, -767, 3564, 90 },
    -- Big Horn north wall, offset west of the main seating cluster.
    { "BCSaloonInterior", 1456, 1002, 11514, 0 },
    -- Wrangler north bay, leave the floor south of it for the thrower.
    { "FreesideAtomicWrangler", 2448, 2619, 13705, 0 },
    -- Barracks east partition, aiming away from the central tables.
    { "MojaveOutpostBarracks01", 2429, 2016, 9460, 90 },
    -- Vikki and Vance north perimeter, west of the seating area.
    { "VikkiAndVance", 2688, 4861, 7430, 0 },
    -- Mess hall west wall, shift along the bay to leave the aisle clear.
    { "NellisHangar2", -1188, -1536, 108, -90 },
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
