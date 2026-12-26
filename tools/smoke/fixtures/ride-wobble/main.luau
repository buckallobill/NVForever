function on_init()
    assert(script.call("SetRideWobble", nil, { 100, 400 }) == 0)
    assert(not pcall(script.call, "SetRideWobble", nil, { 400, 100 }))
    assert(script.call("SetRideWobble", nil, { 0 }) == 0)
    log.info("wobble limits accepted and cleared")
end
