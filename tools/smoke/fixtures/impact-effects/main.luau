function on_init()
    assert(vfx.set_default_impacts_hidden("blood_body", true))
    assert(combat.on_impact(function(hit)
        if hit.attacker ~= 0x14 or hit.target == 0x14 then return end
        local profile = assert(actors.effect_profile(hit.target))
        assert(not profile.child and profile.kind == hit.victim_kind)
        assert(hit.hit_pos and hit.direction and hit.damage > 0)
        assert(hit.weapon and hit.material ~= "")
        assert(vfx.set_default_impacts_hidden("blood_body", false))
        assert(combat.on_impact(nil))
        log.info("confirmed local impact")
    end))
    log.info("observing impacts")
end
