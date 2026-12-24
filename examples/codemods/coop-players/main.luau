-- Where the other players are, as actors a mod can point things at. Press L.
function on_init()
    input.register_action("players", "KeyL")
    events_v02.subscribe("input-action")
end

function on_event_v02(kind, data)
    if kind ~= "input-action" or data.name ~= "players" or not data.pressed then
        return
    end
    local lobby = coop_net.get_lobby_status()
    local lines = { "Friendly fire: " .. (if coop_net.friendly_fire() then "on" else "off") }
    for _, peer in lobby.peers do
        if peer.peer_id ~= lobby.local_peer_id then
            local actor = coop_net.peer_actor(peer.peer_id)
            table.insert(lines, peer.name .. ": " .. (if actor then string.format("%08X", actor) else "not here"))
        end
    end
    ui.show_message(table.concat(lines, "   "))
end
