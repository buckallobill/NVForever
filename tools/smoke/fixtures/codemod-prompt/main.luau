-- SPDX-License-Identifier: GPL-3.0-or-later
function on_init()
    assert(input.register_action("inspect", "KeyG"))
    assert(nvf.second_action_v04.set(0x000E9B02, "Hidden action"))
    events.subscribe("tick")
end

function on_event()
    assert(nvf.hud_overlay.prompt({
        action = "Check", name = "Test pump", note = "Sample", weight = 2, value = 3,
        lines = {{key = "inspect", hold = true, action = "Inspect"}},
    }))
end

function on_second_action()
    log.info("hidden action fired")
end
