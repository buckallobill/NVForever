-- SPDX-License-Identifier: GPL-3.0-or-later
function on_init()
    assert(quests_world.register_quest({ quest_key = "repair", title = "Scrap Run" }))
    assert(quests_world.set_quest_objective("repair", 10, "Find a bolt", nil, "active"))
    assert(quests_world.set_quest_objective("repair", 10, "Fit the bolt", nil, "completed"))
end
