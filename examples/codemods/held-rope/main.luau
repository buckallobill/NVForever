-- A rope that stays in the player's hand: press K to take it, K again to let go.
-- The mod lays the rope once a movement step. Between steps, and while the view swings, the
-- engine keeps its first ring in the fist (`tie_rig_joint`) and the rest of it in one piece.
local PLAYER = 0x14
local RINGS, GAP = 12, 18
local HAND = "Bip01 R Hand"
-- In the fist, on the hand's own axes: fingers along x, the palm towards y.
local GRIP = { x = 6, y = 1.9, z = -3.2 }
local FLAT = { x = 0, y = 0, z = 0 }

local rope: any = nil
local far: any = nil

local function let_go()
    if rope then
        anim_ik.destroy_skinned_rig(rope)
    end
    rope, far = nil, nil
end

local function take(feet)
    rope = assert(anim_ik.spawn_skinned_rig({
        asset_path = "assets/rope.glb",
        pos = feet,
        rot = { x = 0, y = 0, z = 0, w = 1 },
        scale = 1,
    }))
    -- Never past the last write: the rope may change its shape at any step.
    assert(anim_ik.set_rig_drawing(rope, "between"))
    local follow = {}
    for i = 1, RINGS - 1 do
        follow[i] = "Ring" .. i
    end
    -- The last ring of `follow` stays where the mod puts it, those before it give way.
    assert(anim_ik.tie_rig_joint(rope, "Ring0", { actor = PLAYER, bone = HAND, pos = GRIP, follow = follow }))
end

-- From the hand down to the end that lies on the ground.
local function lay(feet)
    local hand = anim_ik.actor_bone(PLAYER, HAND)
    local from = if hand then hand.pos else { x = feet.x, y = feet.y, z = feet.z + 70 }
    far = far or { x = feet.x, y = feet.y + 120, z = feet.z + 1 }
    -- Pulled along once it is taut.
    local dx, dy = far.x - from.x, far.y - from.y
    local away, reach = math.sqrt(dx * dx + dy * dy), (RINGS - 1) * GAP * 0.8
    if away > reach then
        far.x, far.y = from.x + dx * reach / away, from.y + dy * reach / away
    end
    far.z = feet.z + 1
    anim_ik.set_rig_transform(rope, from, { x = 0, y = 0, z = 0, w = 1 }, 1)
    for i = 0, RINGS - 1 do
        local s = i / (RINGS - 1)
        local x, y = (far.x - from.x) * s, (far.y - from.y) * s
        local z = (far.z - from.z) * (1 - (1 - s) * (1 - s))
        -- An offset is on the mesh's axes: y up, z towards the south.
        anim_ik.set_rig_joint_override(rope, "Ring" .. i, FLAT, { x = x, y = z, z = -y }, 1)
    end
end

function on_init()
    input.register_action("rope", "KeyK")
    events_v02.subscribe("input-action")
    events_v02.subscribe("movement-tick")
end

local wanted = false

function on_event_v02(kind, data)
    if kind == "input-action" and data.name == "rope" and data.pressed then
        wanted = not wanted
        if not wanted then
            let_go()
        end
    elseif kind == "movement-tick" and data.actor == PLAYER and wanted then
        if not rope then
            take(data.feet)
        end
        lay(data.feet)
    end
end
