-- Only use the reviewed archive versions. Custom meshes can pass false instead.
local duster = [[meshes\armor\lucassimms\m\outfitm.nif]]
local outfits = {
    [[meshes\armor\combatranger\combatranger.nif]],
    [[meshes\armor\mysteriousstranger\outfitm.nif]],
    [[meshes\armor\caesar\caesar.nif]],
    [[meshes\armor\legion\legionveteran.nif]],
    duster, -- ARMO 0x00020429
}
local placed = {
    { [[meshes\architecture\wasteland\tents\tentsidenv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentsidealtnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentsidealtnv02.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentsidealtnv03.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentmidnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentmidaltnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentceterpolenv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentceterpolealtnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentceterpolefullnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentceterpolefullaltnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentceterpolemidnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentceterpolemidaltnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentcornernv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentcorneraltnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentdoor01nv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentdoor02nv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentdoor03nv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentdoor01altnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentdoor02altnv.nif]], "tent" },
    { [[meshes\architecture\wasteland\tents\tentdoor03altnv.nif]], "tent" },
    { [[meshes\architecture\bittersprings\nv_bs-refugee-tent.nif]], "tent" },
    { [[meshes\architecture\generic\nvgreatkhantent01.nif]], "tent" },
    { [[meshes\architecture\generic\nvgreatkhantent02.nif]], "tent" },
    { [[meshes\architecture\generic\nvgreatkhantent03.nif]], "tent" },
    { [[meshes\clutter\hiddenvalley\bosbanner.nif]], "banner" },
    { [[meshes\clutter\flags\nv_ncr_flag_static.nif]], "flag" },
}

local region = {
    leg_margin = 2.5,
    near_leg_looseness = 0.5,
    hip_margin = 2,
    min_panel = 8,
    strip_width = 2,
    strip_thickness = 3.5,
    strip_below = 16,
    strip_above = 1,
    strip_weight = 0.95,
    seam_margin = 1,
    sample_weight = 0.8,
    sample_quantile = 0.25,
    min_samples = 8,
    min_radius = 1,
    lower_weight = 0.85,
    hem_fraction = 0.25,
    hem_band = 2,
    strip_enabled = true,
    shared_hem = true,
    inherit_support = true,
}

local drape = {
    sectors = 12,
    seg = 5,
    blend = 5,
    waist_pin = 1,
    hem_pin = 0,
    hem_lift = 0,
    min_len = 8,
    max_links = 5,
    min_members = 6,
    sample_span = 0.75,
    mass = 0.1,
    damping = 0.45,
    wind = 1,
    radius = 1.5,
    swing = 1.1,
    stiffness = 2,
    tie_slack = 1.2,
    tie_stiffness = 8,
}

local sheet = {
    strips = 5,
    knots = 5,
    min_span = 12,
    edge_fraction = 0.06,
    pole_height = 0.65,
    pole_inset = 0.12,
    pole_width = 0.035,
    pole_gap = 0.015,
    rod_margin = 0.06,
    rod_min = 2,
    rod_max = 12,
    rod_height = 0.18,
    rod_overlap = 0.55,
    frame_margin = 0.025,
    frame_min = 1,
    frame_max = 6,
    hull_depth = 0.12,
    fade = 0.12,
    min_free = 0.2,
    min_members = 6,
    cap_fraction = 0.03,
    cap_limit = 4,
    normal_weight = 0.85,
    damping = 0.9,
    wind = 6,
    swing = 0.35,
    stiffness = 12,
    tie_slack = 0.25,
    tie_stiffness = 16,
}

function on_init()
    if config.get_bool("register_profiles") == false then
        return
    end
    assert(cloth.set_wind{
        acceleration = 90,
        min_breeze = 0.25,
        gust_base = 0.65,
        gust_amplitude = 0.35,
        gust_frequency = 1.3,
        mod_frequency = 0.37,
        mod_phase = 1,
        subtle = 0.5,
        medium = 0.75,
        high = 1,
    })
    for _, path in ipairs(outfits) do
        -- Only parts that hang loose move: no half-strength zone beside the legs, and a wider
        -- clear margin so trouser legs, belts and rigid gear stay skinned.
        local own = table.clone(region)
        own.near_leg_looseness = 0
        own.leg_margin = 3.5
        local links = table.clone(drape)
        if path == duster then
            links.hem_lift = 0.6
        end
        assert(cloth.register_outfit(path, true, own, links))
    end
    for _, entry in ipairs(placed) do
        local panel = table.clone(sheet)
        if entry[2] ~= "tent" then
            panel.cap_fraction = 0.08
        end
        assert(cloth.register_placed(entry[1], true, entry[2], panel))
    end
end
