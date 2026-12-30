-- SPDX-License-Identifier: MIT OR Apache-2.0
-- All dimensions in game units except the normalized HUD rectangle.
local indoor  = {width=1600, height=1600, altitude=150, below=100}
local outdoor = {width=4200, height=4200, altitude=1800, below=3000}
local rect = {x=0.025, y=0.04, w=0.18, h=0.288, border_width=2,
    border_color={r=0.91,g=0.69,b=0.24,a=1}, z_order=-1}
local down = {x=-0.70710678,y=0,z=0,w=0.70710678}
local gold = {r=1,g=0.76,b=0.16,a=1}
local cyan = {r=0.18,g=0.92,b=1,a=1}
local white = {r=1,g=1,b=1,a=1}
local cam, current
local marks = {}
local lastCount = -1

local function dot(id,u,v,color)
    local size = id == -1 and 0.007 or 0.009
    local spec = {x=rect.x+rect.w*u-size/2, y=rect.y+rect.h*v-size*0.8,
        w=size,h=size*1.6,fill=color,border_width=1,
        border_color={r=0,g=0,b=0,a=1}, z_order=id == -1 and 3 or 2}
    if marks[id] then
        if hud_overlay.update_rect(marks[id],spec) then return end
    end
    marks[id] = assert(hud_overlay.draw_rect(spec))
end

function on_init()
    events.subscribe("tick")
    log.info("Survey View ready")
end

function on_event(kind)
    if kind ~= "tick" then return end
    local me = actors.get_position(0x14)
    -- The existing weather getter requires weather.write. No weather is changed.
    local env = weather.get_state()
    if not me or not env then return end
    local view = env.is_interior and indoor or outdoor
    local pos = {x=me.x,y=me.y,z=me.z+view.altitude}
    if not cam then
        cam = assert(render_fx.create_render_camera({
            camera_key="survey",pos=pos,rot=down,fov_deg=60,width=512,height=512,update_hz=15,
        }))
    end
    if view ~= current then
        assert(render_fx.set_render_camera_orthographic(cam,{
            width=view.width,height=view.height,near=0,far=view.altitude+view.below,
        }))
        if not current then
            assert(render_fx.bind_render_camera_to_hud(cam,rect))
            dot(-1,0.5,0.5,white)
        end
        current = view
        log.info(string.format("Survey lens width=%d altitude=%d below=%d",view.width,view.altitude,view.below))
    end
    assert(render_fx.update_render_camera(cam,pos,down,60,true))
    local peers = assert(coop_net.get_peer_poses())
    if #peers ~= lastCount then
        log.info(string.format("Survey remote count=%d",#peers))
        for _,p in ipairs(peers) do
            log.info(string.format("Survey peer=%d host=%s feet=%.1f,%.1f,%.1f yaw=%.3f ref=%s",
                p.peer_id,tostring(p.is_host),p.feet.x,p.feet.y,p.feet.z,p.yaw_rad,tostring(p.actor_ref)))
        end
        lastCount = #peers
    end
    local keep = {}
    for _,p in ipairs(peers) do
        local u = 0.5+(p.feet.x-me.x)/view.width
        local v = 0.5-(p.feet.y-me.y)/view.height
        if u>0.03 and u<0.97 and v>0.03 and v<0.97 then
            dot(p.peer_id,u,v,p.is_host and gold or cyan)
            keep[p.peer_id] = true
        end
    end
    for id,handle in pairs(marks) do
        if id ~= -1 and not keep[id] then
            mod_scope.release_handle(handle)
            marks[id] = nil
        end
    end
end
