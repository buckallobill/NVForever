function on_init()
    assert(vehicles.define_vehicle({
        vehicle_key = "sample", name = "Sample", asset = "procedural:box",
        half_extents = { x = 16, y = 16, z = 16 },
        seats = { { role = "driver", local_pos = { x = 0, y = 0, z = 5 },
            exit_offset = { x = 60, y = 0, z = 0 } } },
    }))
    local car = assert(vehicles.spawn_vehicle("sample",
        { x = -68275, y = 4800, z = 8700 }, { x = 0, y = 0, z = 0, w = 1 }))
    local panel = assert(ui_menus.create_panel({
        panel_key = "garage", title = "layout:split_work|Garage",
        x = 0, y = 0, w = 1, h = 1, modal = true, visible = true,
    }))
    assert(ui_menus.upsert_widget(panel, {
        widget_id = "view", kind = "preview-3d", auto_spin_deg_per_sec = 0,
        asset_path = "assets/sample.glb?distance=3&fov_deg=10&vehicle=" .. tostring(mod_scope.token(car)),
    }))
end
