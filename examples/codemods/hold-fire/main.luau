-- While H is held the gun does not fire, and an X stands where the crosshair was. Let go with
-- the trigger still pulled and the gun fires.
local mark = nil

-- U+2063 at the end of a text draws it in the player's HUD colour.
local CROSS = "X\226\129\163"

function on_init()
    input.register_action("hold", "KeyH")
    events.subscribe("tick")
end

local function show(on)
    if on and not mark then
        mark = hud_overlay.draw_text({
            x = 0.5,
            y = 0.5,
            text = CROSS,
            font_size = 30,
            color = { r = 1, g = 1, b = 1, a = 0.55 },
            align = "center",
        })
    elseif not on and mark then
        mod_scope.release_handle(mark)
        mark = nil
    end
end

-- Once a frame: both holds last one frame.
function on_event(kind)
    if kind ~= "tick" then
        return
    end
    local held = input.is_pressed("hold")
    if held then
        input.hold_fire()
    end
    local crosshair = hud_overlay.crosshair()
    local there = held and crosshair ~= nil and crosshair.visible
    if there then
        hud_overlay.hide_crosshair()
    end
    show(there == true)
end
