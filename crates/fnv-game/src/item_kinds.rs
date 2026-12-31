//! `GetItemsOfKind`: the load order's items of a kind, for a code mod that treats them all
//! alike (docs/codemods/api-0.4.md, "Items of a kind"). By what the records say, never by
//! name or a fixed list, so every plugin's items count.

use crate::actor_values::{BARTER, UNARMED};
use crate::data::IngestibleDef;
use crate::game::Game;
use fnv_script::vm::XVal;
use fnv_sim::FormId;

/// The most items one call gives.
pub const PAGE: usize = 200;

/// ETYP Food.
const FOOD: i64 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// Equip type Chems or Stimpak, neither food nor a weapon's poison.
    Chem,
    /// Under the equip type Food without being food, and all it does is raise skills or the
    /// critical chance for a time: something read [design: the records have no word for it].
    Magazine,
}

impl ItemKind {
    fn named(name: &str) -> Option<ItemKind> {
        match name {
            "chem" => Some(ItemKind::Chem),
            "magazine" => Some(ItemKind::Magazine),
            _ => None,
        }
    }
}

impl Game<'_> {
    /// Whether `item` is of the kind.
    pub fn is_item_kind(&self, item: FormId, kind: ItemKind) -> bool {
        let Some(def) = self.ingestible_def(item) else { return false };
        if def.flags & IngestibleDef::FOOD != 0 {
            return false;
        }
        match kind {
            ItemKind::Chem => [IngestibleDef::CHEMS, IngestibleDef::STIMPAK].contains(&def.equip_type) && !self.is_poison(item),
            ItemKind::Magazine => {
                let effects = self.effect_list(item);
                let raises = |av: Option<u16>| av.is_some_and(|c| (BARTER..=UNARMED).contains(&c) || c == crate::actor_values::CRITICAL_CHANCE);
                def.equip_type == FOOD && !effects.is_empty() && effects.iter().all(|e| e.duration > 0 && raises(e.actor_value.or_else(|| self.magic_effect_def(e.effect).and_then(|m| m.actor_value))))
            }
        }
    }

    /// A code mod's call, or `None` when the name is another's: a page of the kind's form
    /// IDs, in decimal, with a space between them; empty past the last.
    pub fn item_kind_call(&self, name: &str, args: &[XVal]) -> Option<Result<XVal, String>> {
        if !name.eq_ignore_ascii_case("GetItemsOfKind") {
            return None;
        }
        let (kind, page) = match args {
            [XVal::Str(k)] => (ItemKind::named(k), 0.0),
            [XVal::Str(k), XVal::Num(n)] if n.fract() == 0.0 && (0.0..1000.0).contains(n) => (ItemKind::named(k), *n),
            _ => (None, 0.0),
        };
        let Some(kind) = kind else {
            return Some(Err("GetItemsOfKind takes \"chem\" or \"magazine\", and a page from 0".into()));
        };
        let ingestibles = crate::data::loaded_type_code(b"ALCH").unwrap_or(-1);
        let ids: Vec<String> = self.data.forms_of_type(ingestibles).into_iter().filter(|&f| self.is_item_kind(f, kind)).skip(page as usize * PAGE).take(PAGE).map(|f| f.0.to_string()).collect();
        Some(Ok(XVal::Str(ids.join(" "))))
    }
}
