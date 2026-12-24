-- A balance ring a mod can use for any test of nerve: press K, then hold on.
local playing = false

function on_init()
    input.register_action("balance", "KeyK")
    events.subscribe("tick")
    events_v02.subscribe("input-action")
end

function on_event_v02(kind, data)
    if kind == "input-action" and data.name == "balance" and data.pressed and not playing then
        playing = ui_menus.balance_start({
            title = "Hold steady",
            ring = 0.5,
            push = 0.7,
            push_gap = 1.0,
            hold_secs = 8,
            out_secs = 2,
        }) == true
    end
end

function on_event(kind)
    if kind ~= "tick" or not playing then
        return
    end
    local game = ui_menus.balance_state()
    if game == nil or game.state == "won" or game.state == "lost" then
        playing = false
        ui.show_message(if game and game.state == "won" then "You held on" else "You lost your grip")
        ui_menus.balance_stop()
    end
end
