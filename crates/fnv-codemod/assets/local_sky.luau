-- [design] Local host extension over the API 0.3 byte transport.
local function call(op, payload)
    return mod_interop.call_mod(":local-sky", op, payload)
end

local function write(op, payload)
    local result, err = call(op, payload)
    if result then return true end
    return nil, err
end

local_sky = table.freeze({
    available = function()
        return call("available", "") == "ok"
    end,
    set_hour = function(hour, hold_clock)
        if type(hour) ~= "number" or hour ~= hour or math.abs(hour) == math.huge then
            return write("set", "bad")
        end
        if hold_clock ~= nil and type(hold_clock) ~= "boolean" then
            return write("set", "bad")
        end
        return write("set", string.format('{"hour":%.9g,"hold_clock":%s}', hour, tostring(hold_clock == true)))
    end,
    clear = function()
        return write("clear", "")
    end,
})
