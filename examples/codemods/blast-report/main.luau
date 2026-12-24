-- Logs every explosion, whether or not it hurt anybody. Explosions are told on the host.
local PLAYER = 0x14
local by_shooter = {}

local function where_is(axis)
    local ok, n = pcall(script.call, "GetPos", PLAYER, { axis })
    return ok and tonumber(n) or 0
end

function on_init()
    events_v02.subscribe("explosion")
end

function on_event_v02(kind, blast)
    if kind ~= "explosion" then
        return
    end
    -- shooter_key, not shooter: an id above 2^31 is lost as a table key.
    by_shooter[blast.shooter_key] = (by_shooter[blast.shooter_key] or 0) + 1
    local dx, dy, dz = blast.point.x - where_is("X"), blast.point.y - where_is("Y"), blast.point.z - where_is("Z")
    log.info(string.format(
        "explosion %d: damage %.0f, reach %.0f, %.0f units away, number %d of its shooter",
        blast.explosion, blast.damage, blast.radius, math.sqrt(dx * dx + dy * dy + dz * dz), by_shooter[blast.shooter_key]
    ))
end
