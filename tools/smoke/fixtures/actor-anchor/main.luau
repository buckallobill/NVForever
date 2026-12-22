local player = 0x14
local start = { x = -68375, y = 4800, z = 8700 }
local handle, elapsed, attached, done = nil, 0, false, false

function on_init()
    events.subscribe("tick")
end

function on_event(kind, ev)
    if kind ~= "tick" or done then return end
    elapsed = elapsed + ev.dt
    if elapsed < 2 then return end
    if not handle then
        local refs = assert(spatial.refs_in_radius(start, 600, nil, 32))
        for _, id in ipairs(refs) do
            if id ~= player and id ~= 0 then
                handle = assert(attachments.attach_actor({
                    actor = player, anchor = { ref = id },
                    local_offset = { x = 0, y = 0, z = 48 },
                }))
                break
            end
        end
        return
    end
    for _, event in ipairs(assert(attachments.take_events())) do
        if event.kind == "attach" then
            log.info("anchor acquired")
            attached = true
            assert(attachments.update_attachment(handle, { actor_offset = { x = 8, y = 0, z = 48 } }))
            elapsed = 0
        elseif attached and event.reason == "explicit" then
            log.info("anchor released")
            done = true
        else
            error(event.reason)
        end
    end
    if attached and not done and elapsed >= 2 then
        local _, err = attachments.detach_actor(handle)
        assert(not err)
        elapsed = 0
    end
end
