//! Inventory tokens (docs/spec-notes/ext-unlisted-rest.md, "Inventory tokens").
//! [observed: nvse-sixth, token.*] A carried stimpak ignores setters and reads zero.
//! A token needs health and ownership support. Ownership is available on inventory
//! groups generally, but only health-bearing items have effective health.

use fnv_game::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

pub(crate) fn call(g: &mut Game, name: &str, subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let absent = match name {
        "gettokenref" => XVal::Ref(0),
        "gettokenvalue" | "settokenvalue" | "settokenref" | "settokenvalueandref" => XVal::Num(0.0),
        _ => return None,
    };
    let (Some(actor), Some(XVal::Ref(id))) = (subject, args.first()) else { return Some(Ok(absent)) };
    let item = FormId(*id);
    if !crate::nvse::actor_receiver(g, actor) || g.world.effective_health(item).is_none() {
        return Some(Ok(absent));
    }
    let Ok(inv) = g.world.inventory_mut(actor) else { return Some(Ok(absent)) };
    let (value, form) = inv.token(item).unwrap_or((0.0, FormId(0)));
    match (name, &args[1..]) {
        ("gettokenvalue", []) => return Some(Ok(XVal::Num(value))),
        ("gettokenref", []) => return Some(Ok(XVal::Ref(form.0))),
        ("settokenvalue", [XVal::Num(n)]) => inv.set_token(item, *n, form),
        ("settokenref", [XVal::Ref(r)]) => inv.set_token(item, value, FormId(*r)),
        ("settokenvalueandref", [XVal::Num(n), XVal::Ref(r)]) => inv.set_token(item, *n, FormId(*r)),
        _ => {}
    }
    Some(Ok(absent))
}
