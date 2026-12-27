//! Which of the game's clips a `.kf` file with a longer name stands for (#9842,
//! docs/spec-notes/knvse-anim-folders.md §3). A kNVSE replacement need not be named as the
//! clip it replaces: `1hpReloadL v2.14.kf` is the author's version of `1hpreloadl.kf`, and
//! `2haJamF_a.kf` one of several jam clips [observed: that note's survey]; a rocket
//! launcher's aim is `2hlAim v1.9.kf` [observed: the report #9842]. Every player of clips
//! asks here, so that all of them take the same files.
//!
//! The rule [hypothesis: the names seen fit it; what the original goes by is not known]:
//! names compare in any case and without `.kf`. A file named as a clip is that clip's.
//! Otherwise it stands for the longest clip name it starts with that ends at a separator
//! (a space, `_`, `-` or `.`), so `2haAimIS v2.kf` is `2haaimis.kf`'s and never
//! `2haaim.kf`'s. The game has clips with a separator in their own name
//! (`1hmattackright_a.kf`, `2hrhandgrip3_combatshotgun.kf`): they stay those clips', which is
//! what `is_stock` tells, asked with a name in lower case without `.kf`.

/// What ends a clip's name inside a longer file name.
const SEPARATORS: [char; 4] = [' ', '_', '-', '.'];
/// Marks of files that go by a rule of their own, which no source at hand describes: such a
/// file is taken for a clip of exactly its name only (#9842).
const OWN_RULE: [&str; 2] = ["_order_", "_partial"];
/// Endings of the game's limping and toddler clips (`mtforward_hurt.kf`,
/// `mtforward_toddler.kf`), clips of their own that lie in other folders than the clips they
/// are named after [observed: `fnvtool bsa list` of `Fallout - Meshes.bsa`].
const OWN_FOLDER: [&str; 2] = ["_hurt", "_toddler"];

/// How a file came to stand for a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// It has the clip's name.
    Exact,
    /// It has the clip's name with something after it.
    Suffixed,
}

/// Where the name without `.kf` (any case) lies in `path`.
pub(crate) fn stem_range(path: &str) -> std::ops::Range<usize> {
    let start = path.rfind(['\\', '/']).map_or(0, |i| i + 1);
    let kf = path.len().checked_sub(3).filter(|&i| i >= start && path.get(i..).is_some_and(|e| e.eq_ignore_ascii_case(".kf")));
    start..kf.unwrap_or(path.len())
}

/// The name of the clip or file at `path`: no folders, no `.kf`, in lower case.
pub fn stem(path: &str) -> String {
    path[stem_range(path)].to_ascii_lowercase()
}

/// The folder of the file at `path` (under meshes, with or without `meshes\` before it), as
/// `meshes\…\` in lower case, so that two files' folders compare.
pub fn folder(path: &str) -> String {
    crate::idle::meshes_path(&path[..stem_range(path).start])
}

/// Whether the file at `path` goes by a rule that is not built (`_order_`, `_partial`).
pub fn has_own_rule(path: &str) -> bool {
    own_rule(&stem(path))
}

fn own_rule(name: &str) -> bool {
    OWN_RULE.iter().any(|m| name.contains(m))
}

/// Every clip name the file at `path` could stand for, the longest first: its own
/// ([`stem`]), then that up to each separator in it.
pub fn names(path: &str) -> Vec<String> {
    names_of(stem(path))
}

fn names_of(name: String) -> Vec<String> {
    let mut out = vec![name];
    if own_rule(&out[0]) {
        return out;
    }
    for i in out[0].rmatch_indices(SEPARATORS).map(|(i, _)| i).collect::<Vec<_>>() {
        let n = out[0][..i].trim_end_matches(SEPARATORS);
        if !n.is_empty() && out.last().is_some_and(|l| l != n) {
            out.push(n.to_string());
        }
    }
    out
}

/// What `known` gives for the clip the file at `path` stands for, and how it does: the
/// longest of its [`names`] that `known` has, unless a longer one is a clip of the game's.
/// A name `known` has counts whether or not the game has a file for it (`2hrattack4is`,
/// which only mods have).
pub fn find<T>(path: &str, known: impl Fn(&str) -> Option<T>, is_stock: impl Fn(&str) -> bool) -> Option<(Fit, T)> {
    find_in(&names(path), known, is_stock)
}

fn find_in<T>(names: &[String], known: impl Fn(&str) -> Option<T>, is_stock: impl Fn(&str) -> bool) -> Option<(Fit, T)> {
    let (at, found) = names.iter().enumerate().find_map(|(i, n)| known(n).map(|t| (i, t)))?;
    if names[..at].iter().any(|n| is_own(n, &is_stock)) {
        return None;
    }
    Some((if at == 0 { Fit::Exact } else { Fit::Suffixed }, found))
}

/// The file among `files` (in stack order) that plays for `clip` (a path or a name): the
/// last that stands for it, whatever its name has more, so that a set over another one
/// wins with any name; but where that file's own folder has one of exactly the clip's name,
/// that one.
pub fn replacement<'a>(files: &'a [String], clip: &str, is_stock: impl Fn(&str) -> bool) -> Option<&'a String> {
    replacement_by(files, clip, is_stock, |_| Some(0))
}

/// As [`replacement`], the files of the lowest `rank` before the others: `rank` is asked
/// with a file's [`folder`] and gives `None` for one that is not to play.
pub fn replacement_by<'a>(files: &'a [String], clip: &str, is_stock: impl Fn(&str) -> bool, rank: impl Fn(&str) -> Option<u8>) -> Option<&'a String> {
    struct Best<'a> {
        file: &'a String,
        folder: String,
        rank: u8,
        exact: bool,
    }
    let clip = stem(clip);
    let mut best: Option<Best> = None;
    for file in files.iter().rev() {
        let name = stem(file);
        // Most files of a set are another clip's: told before anything else is asked.
        if !name.starts_with(&clip) {
            continue;
        }
        let (exact, folder) = (name == clip, folder(file));
        let Some(rank) = rank(&folder) else { continue };
        // Behind the best so far, only a file of the clip's own name beside it matters.
        if best.as_ref().is_some_and(|b| rank > b.rank || (rank == b.rank && (b.exact || !exact || folder != b.folder))) {
            continue;
        }
        if !exact && find_in(&names_of(name), |n| (n == clip).then_some(()), &is_stock).is_none() {
            continue;
        }
        if exact && rank == 0 {
            return Some(file);
        }
        best = Some(Best { file, folder, rank, exact });
    }
    best.map(|b| b.file)
}

/// The name of the clip the replacement file at `path` stands for, where the clip it was
/// asked for is no longer at hand: the longest of its [`names`] the game has, else the
/// shortest.
pub fn clip_of(path: &str, is_stock: impl Fn(&str) -> bool) -> String {
    let mut names = names(path);
    if names.len() == 1 {
        return names.remove(0);
    }
    let at = names.iter().position(|n| is_own(n, &is_stock)).unwrap_or(names.len() - 1);
    names.swap_remove(at)
}

/// Whether `name` is a clip of the game's own.
fn is_own(name: &str, is_stock: impl Fn(&str) -> bool) -> bool {
    OWN_FOLDER.iter().any(|e| name.ends_with(e)) || is_stock(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stands_for(path: &str, clip: &str, is_stock: impl Fn(&str) -> bool) -> Option<Fit> {
        let clip = stem(clip);
        find(path, |n| (n == clip).then_some(()), is_stock).map(|(fit, ())| fit)
    }

    /// Some of the game's own names, those with a separator in them among them.
    fn stock(name: &str) -> bool {
        [
            "2haaim", "2haaimis", "2haaimup", "2hlaim", "2hraim", "2hraimis", "2haattack3", "2haattack3up", "2hajamf", "1hpreloadl", "mtforward", "1hmattackleft",
            "1hmattackright_a", "1hmattackright_b", "2hrhandgrip3_combatshotgun",
        ]
        .contains(&name)
    }

    #[test]
    fn a_longer_name_stands_for_the_clip_it_starts_with() {
        for (file, clip) in [
            ("AnimGroupOverride\\Rock\\_1stPerson\\2hlAim v1.9.kf", "2hlaim.kf"),
            ("x/_1stPerson/1hpReloadL v2.14.KF", "meshes\\characters\\_1stperson\\1hpreloadl.kf"),
            ("2haJamF_a.kf", "2hajamf"),
            ("2haAttack3-new.kf", "2haattack3"),
            ("2haAttack3.old.kf", "2haattack3"),
            ("2haAttack3 - v2.kf", "2haattack3"),
            ("2haAttack3Up v2.kf", "2haattack3up"),
            ("2hrAttack4IS v2.kf", "2hrattack4is"),
        ] {
            assert_eq!(stands_for(file, clip, stock), Some(Fit::Suffixed), "{file} for {clip}");
        }
        assert_eq!(stands_for("x\\2HLAIM.KF", "2hlaim.kf", stock), Some(Fit::Exact));
    }

    #[test]
    fn a_name_that_only_begins_alike_is_another_clips() {
        for (file, clip) in [("2haAimIS.kf", "2haaim"), ("2haAimIS v2.kf", "2haaim"), ("2haAttack3Up.kf", "2haattack3"), ("2haAttack3Up_a.kf", "2haattack3"), ("2haAim.kf", "2haaimis"), ("2haAim v2.kf", "2haaimis"), ("_2haAim.kf", "2haaim")] {
            assert_eq!(stands_for(file, clip, stock), None, "{file} for {clip}");
        }
    }

    #[test]
    fn a_clip_of_the_games_with_a_separator_in_its_name_keeps_its_file() {
        for (file, clip) in [("1hmAttackRight_a.kf", "1hmattackright"), ("1hmAttackRight_b v2.kf", "1hmattackright"), ("mtForward_hurt.kf", "mtforward"), ("mtForward_hurt v2.kf", "mtforward"), ("mtForward_Toddler.kf", "mtforward"), ("2hrHandGrip3_CombatShotgun.kf", "2hrhandgrip3")] {
            assert_eq!(stands_for(file, clip, stock), None, "{file} for {clip}");
        }
        assert_eq!(stands_for("1hmAttackRight_b v2.kf", "1hmattackright_b", stock), Some(Fit::Suffixed));
        assert_eq!(stands_for("mtForward_hurt v2.kf", "mtforward_hurt", stock), Some(Fit::Suffixed));
        // The same ending on a clip the game has no such form of is a variant.
        assert_eq!(stands_for("2haAttack3_a.kf", "2haattack3", stock), Some(Fit::Suffixed));
        assert_eq!(stands_for("2hrHandGrip3_Mine.kf", "2hrhandgrip3", stock), Some(Fit::Suffixed));
    }

    #[test]
    fn files_with_a_rule_of_their_own_are_taken_by_their_whole_name_only() {
        for file in ["2haAttack3_order_1.kf", "2haAttack3_Partial.kf", "2haAttack3 v2_partial.kf"] {
            assert!(has_own_rule(file), "{file}");
            assert_eq!(stands_for(file, "2haattack3", stock), None, "{file}");
            assert_eq!(stands_for(file, file, stock), Some(Fit::Exact), "{file}");
        }
        assert!(!has_own_rule("AnimGroupOverride\\my_order_set\\2haAttack3.kf"), "the file's name, not its folder's");
    }

    #[test]
    fn the_later_file_plays_whatever_more_its_name_has() {
        let files = |f: &[&str]| f.iter().map(|f| f.to_string()).collect::<Vec<String>>();
        let f = files(&["a\\2haAim v1.kf", "a\\2haAim v2.kf", "a\\2haAimIS v3.kf"]);
        assert_eq!(replacement(&f, "2haaim.kf", stock), Some(&f[1]));
        assert_eq!(replacement(&f, "2haaimis.kf", stock), Some(&f[2]));
        assert_eq!(replacement(&f, "2haaimup.kf", stock), None);
        // A weapon's set over a general one, a Mod1 folder over the plain files, a script's path.
        for over in ["Rock_AK\\_1stPerson\\2haAim v1.9.kf", "Pack\\_1stPerson\\Mod1\\2haAim_a.kf", "meshes/Other/2haAim-b.KF"] {
            let f = files(&["Pack\\_1stPerson\\2haAim.kf", over]);
            assert_eq!(replacement(&f, "2haaim.kf", stock), Some(&f[1]), "{over}");
        }
        let f = files(&["a\\2haAim v2.kf", "b\\2haAim.kf"]);
        assert_eq!(replacement(&f, "2haaim.kf", stock), Some(&f[1]));
    }

    #[test]
    fn beside_the_file_that_plays_one_of_the_clips_name_comes_first() {
        let f: Vec<String> = ["a\\2haAim.kf", "b\\2haAim.KF", "meshes/B/2haAim v2.kf", "b\\2haAim v3.kf", "b\\2haAimIS.kf"].map(String::from).to_vec();
        assert_eq!(replacement(&f, "2haaim.kf", stock), Some(&f[1]));
        // Folders of a lower rank first, whatever the order; none of those left out.
        let rank = |of: &str| match of {
            "meshes\\a\\" => Some(0),
            "meshes\\b\\" => None,
            _ => Some(1),
        };
        assert_eq!(replacement_by(&f, "2haaim.kf", stock, rank), Some(&f[0]));
        assert_eq!(replacement_by(&f[1..], "2haaim.kf", stock, rank), None);
        let f: Vec<String> = ["c\\2haAim.kf", "a\\2haAim v2.kf", "c\\2haAim v2.kf"].map(String::from).to_vec();
        assert_eq!(replacement_by(&f, "2haaim.kf", stock, rank), Some(&f[1]));
        assert_eq!(replacement_by(&[f[0].clone(), f[2].clone()], "2haaim.kf", stock, rank), Some(&f[0]));
    }

    /// The game's files are asked about only where the answer matters.
    #[test]
    fn a_name_that_is_plainly_the_clips_asks_for_no_file() {
        let none = |n: &str| -> bool { panic!("asked for {n}") };
        let f: Vec<String> = ["a\\2haAim v1.kf", "b\\2haAimIS.kf", "b\\2haAim.kf"].map(String::from).to_vec();
        assert_eq!(replacement(&f, "2haaim.kf", none), Some(&f[2]));
        assert_eq!(clip_of("b\\2haAim.KF", none), "2haaim");
    }

    #[test]
    fn the_clip_of_a_file_is_the_longest_name_the_game_has() {
        for (file, clip) in [("x\\2hrAimIS v2.1.kf", "2hraimis"), ("2hrAim.kf", "2hraim"), ("1hmAttackRight_b v2.kf", "1hmattackright_b"), ("mtForward_hurt.kf", "mtforward_hurt"), ("2hrAttack4IS_a v2.kf", "2hrattack4is"), ("2haAttack3_partial.kf", "2haattack3_partial")] {
            assert_eq!(clip_of(file, stock), clip, "{file}");
        }
    }
}
