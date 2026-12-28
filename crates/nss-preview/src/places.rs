//! Where an entry shows: the five places of "Shows on", as the text says it, and the `type` that
//! turns one of them on or off.

use crate::columns::name_of;
use crate::conditions::{always_hidden, conditions, is_for_one, mode_allows};
use crate::matchers::{TypeFilter, TypeWord, mode_matches, type_words};
use crate::pipeline::{Prop, literal_text, prop_of};
use nss_eval::{BackOf, DriveKind, Scenario, Target};
use nss_model::Entry;
use nss_model::form::label_of;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    File,
    Folder,
    /// Every kind of drive.
    Drive,
    /// Its icons' area and its background.
    Desktop,
    Taskbar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shows {
    Yes,
    /// `why`: part of a sentence, such as "its `where` decides".
    Sometimes {
        why: String,
    },
    /// `menu`: the submenu whose property it is, when it isn't the entry's own.
    No {
        by: Cause,
        menu: Option<String>,
    },
}

/// The property that leaves a place out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Type,
    Vis,
}

/// An entry with the submenus it is written in and, when `menu=` moves it, those it lands in;
/// outermost first. A submenu in both lists has to come from the same parse to count once.
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    pub entry: Entry,
    pub written_in: Vec<Entry>,
    pub lands_in: Option<Vec<Entry>>,
}

/// What a submenu around an entry decides besides its `type`.
#[derive(Debug, Clone)]
pub struct Around<'a> {
    pub menu: &'a Entry,
    pub name: String,
    /// The properties that decide at each right-click whether it shows.
    pub conditions: Vec<&'static str>,
    /// It never shows for several selected things.
    pub one_only: bool,
}

/// What to do with the entry's `type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeEdit {
    /// The new value, without quotes.
    Set(String),
    /// Remove the property: it would say what goes without it.
    Clear,
    /// Why this place can't be changed here, as a sentence.
    Refused(String),
}

/// Everything a `type` can tell apart.
pub const TARGETS: [Target; 20] = [
    Target::File,
    Target::Dir,
    Target::Drive(DriveKind::Fixed),
    Target::Drive(DriveKind::Usb),
    Target::Drive(DriveKind::Dvd),
    Target::Drive(DriveKind::Vhd),
    Target::Drive(DriveKind::Removable),
    Target::Drive(DriveKind::Remote),
    Target::Desktop,
    Target::Back(BackOf::Desktop),
    Target::Back(BackOf::Dir),
    Target::Back(BackOf::Drive),
    Target::Back(BackOf::Namespace),
    Target::Taskbar,
    Target::RecycleBin,
    Target::Namespace,
    Target::Computer,
    Target::TitleBar,
    Target::Edit,
    Target::Start,
];

impl Place {
    pub const ALL: [Place; 5] = [
        Place::File,
        Place::Folder,
        Place::Drive,
        Place::Desktop,
        Place::Taskbar,
    ];

    pub fn targets(self) -> &'static [Target] {
        match self {
            Place::File => &[Target::File],
            Place::Folder => &[Target::Dir],
            Place::Drive => &[
                Target::Drive(DriveKind::Fixed),
                Target::Drive(DriveKind::Usb),
                Target::Drive(DriveKind::Dvd),
                Target::Drive(DriveKind::Vhd),
                Target::Drive(DriveKind::Removable),
                Target::Drive(DriveKind::Remote),
            ],
            Place::Desktop => &[Target::Desktop, Target::Back(BackOf::Desktop)],
            Place::Taskbar => &[Target::Taskbar],
        }
    }

    /// As it follows "on".
    fn phrase(self) -> &'static str {
        match self {
            Place::File => "files",
            Place::Folder => "folders",
            Place::Drive => "drives",
            Place::Desktop => "the desktop",
            Place::Taskbar => "the taskbar",
        }
    }
}

// ---- sets of targets ----

/// Some of [`TARGETS`]: bit `i` is the target at `i`.
type Set = u32;

const EVERYTHING: Set = (1 << TARGETS.len()) - 1;

/// The names that stand for several targets. No target has two of them.
const GROUPS: [&str; 2] = ["drive", "back"];

fn set_of(has: impl Fn(&Target) -> bool) -> Set {
    let bits = TARGETS.iter().enumerate();
    bits.fold(0, |set, (i, t)| set | (Set::from(has(t)) << i))
}

/// The targets with this name, in canonical form.
fn named(name: &str) -> Set {
    set_of(|t| t.type_names().contains(&name))
}

fn place_set(place: Place) -> Set {
    set_of(|t| place.targets().contains(t))
}

fn targets_in(set: Set) -> impl Iterator<Item = (Set, &'static Target)> {
    let bits = TARGETS.iter().enumerate().map(|(i, t)| (1 << i, t));
    bits.filter(move |(bit, _)| set & bit != 0)
}

/// The name only this target has.
fn own_name(target: &Target) -> &'static str {
    let names = target.type_names();
    let own = names.iter().find(|n| named(n).count_ones() == 1);
    own.unwrap_or(&names[0])
}

/// Why the entry's `type` is of no use, when it is one Shell doesn't take.
pub fn ignored_type(entry: &Entry) -> Option<&'static str> {
    matches!(written_type(entry), Written::Computed).then_some(
        "Its `type` is an expression, which Shell ignores. \
         Write plain text to choose places.",
    )
}

// ---- where it shows ----

enum Written {
    Absent,
    Text(String),
    /// An expression, which Shell doesn't take here.
    Computed,
}

fn written_type(entry: &Entry) -> Written {
    match prop_of(entry, "type") {
        Prop::Val(value) => literal_text(&value).map_or(Written::Computed, Written::Text),
        _ => Written::Absent,
    }
}

/// What the entry's own `type` lets through.
fn own_set(entry: &Entry, in_submenu: bool) -> Set {
    let filter = match written_type(entry) {
        Written::Text(text) => TypeFilter::written(Some(&text), in_submenu),
        Written::Absent | Written::Computed => TypeFilter::written(None, in_submenu),
    };
    set_of(|t| filter.matches(t))
}

impl Chain {
    /// The submenus around the entry, each once and with whether it is in another one itself.
    fn menus(&self) -> impl Iterator<Item = (bool, &Entry)> {
        let numbered = |list| <[Entry]>::iter(list).enumerate().map(|(i, m)| (i > 0, m));
        // A submenu that is moved itself is in both lists; where it is written counts.
        let lands_in = numbered(self.lands_in.as_deref().unwrap_or_default());
        let others = lands_in.filter(|(_, m)| !self.written_in.contains(m));
        numbered(&self.written_in).chain(others)
    }

    fn in_submenu(&self) -> bool {
        !self.written_in.is_empty()
    }

    /// What the submenus around the entry decide, each once.
    pub fn around(&self) -> Vec<Around<'_>> {
        let around = |(nested, menu)| Around {
            menu,
            name: name_of(menu),
            conditions: conditions(menu),
            one_only: is_for_one(menu, nested),
        };
        self.menus().map(around).collect()
    }

    /// The entry's own properties that decide at each right-click whether it shows.
    pub fn conditions(&self) -> Vec<&'static str> {
        conditions(&self.entry)
    }

    /// Whether the entry's `mode`, written or not, leaves out several selected things.
    pub fn one_only(&self) -> bool {
        is_for_one(&self.entry, self.in_submenu())
    }

    /// Whose `vis` always hides it: a submenu's name, or `None` for its own.
    fn hidden_by(&self) -> Option<Option<String>> {
        if always_hidden(&self.entry) {
            return Some(None);
        }
        let mut menus = self.menus().map(|(_, m)| m);
        menus.find(|m| always_hidden(m)).map(|m| Some(name_of(m)))
    }

    /// What the submenus leave of `set`.
    fn left_by_menus(&self, set: Set) -> Set {
        self.menus()
            .fold(set, |left, (nested, menu)| left & own_set(menu, nested))
    }

    /// The names of the submenus that leave out some of `set`; when one leaves out all of it,
    /// only that one.
    fn limiting(&self, set: Set) -> Vec<String> {
        let mut names = Vec::new();
        for (nested, menu) in self.menus() {
            match set & own_set(menu, nested) {
                0 => return vec![name_of(menu)],
                left if left != set => names.push(name_of(menu)),
                _ => {}
            }
        }
        names
    }
}

/// Whether the entry shows when `place` is right-clicked, from what is written: a condition is
/// never tried out.
pub fn shows(chain: &Chain, place: Place) -> Shows {
    if let Some(menu) = chain.hidden_by() {
        return Shows::No {
            by: Cause::Vis,
            menu,
        };
    }
    let whole = place_set(place);
    let in_menus = chain.left_by_menus(whole);
    if in_menus == 0 {
        return Shows::No {
            by: Cause::Type,
            menu: chain.limiting(whole).pop(),
        };
    }
    let left = in_menus & own_set(&chain.entry, chain.in_submenu());
    if left == 0 {
        return Shows::No {
            by: Cause::Type,
            menu: None,
        };
    }
    let mut why = Vec::new();
    if left != whole {
        why.push(format!("only on {}", kinds(left)));
        if left == in_menus {
            why.push(format!(
                "because of the {}",
                submenus(&chain.limiting(whole))
            ));
        }
    }
    if let Some(decides) = who_decides(chain) {
        let and = if why.is_empty() { "" } else { "and " };
        why.push(format!("{and}{decides}"));
    }
    if why.is_empty() {
        Shows::Yes
    } else {
        Shows::Sometimes {
            why: why.join(", "),
        }
    }
}

/// Where the entry shows when it is on none of the five places, as it follows "Shows only on".
/// `None` when it is on one of them, or shows nowhere.
pub fn only_elsewhere(chain: &Chain) -> Option<String> {
    if chain.hidden_by().is_some() {
        return None;
    }
    let left = chain.left_by_menus(own_set(&chain.entry, chain.in_submenu()));
    if Place::ALL.iter().any(|p| left & place_set(*p) != 0) {
        return None;
    }
    let allowed = |target| {
        let mut menus = chain.menus();
        mode_allows(&chain.entry, target) && menus.all(|(_, menu)| mode_allows(menu, target))
    };
    let names: Vec<&str> = targets_in(left)
        .filter(|(_, target)| allowed(**target))
        .map(|(_, target)| word(target))
        .collect();
    (!names.is_empty()).then(|| and_list(&names))
}

// ---- why it doesn't show ----

/// What an entry does where its `type` and `mode` allow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Does {
    Show,
    /// A rule.
    Apply,
}

impl Does {
    /// "shows", "show" and "shown".
    fn forms(self) -> [&'static str; 3] {
        match self {
            Does::Show => ["shows", "show", "shown"],
            Does::Apply => ["applies", "apply", "applied"],
        }
    }
}

/// How many places are named at most, when a `type` is said by what it allows.
const MAX_NAMED: usize = 3;

/// Why `filter` leaves out `target`, as it follows "it": "only shows on the taskbar".
pub(crate) fn type_reason(filter: &TypeFilter, target: Target, does: Does) -> String {
    let [shows, show, _] = does.forms();
    let set = set_of(|t| filter.matches(t));
    let places = phrases(set);
    match places.len() {
        0 => format!("doesn't {show} anywhere"),
        1..=MAX_NAMED => format!("only {shows} on {}", and_list(&places)),
        _ => {
            // Of a place that is left out as a whole, the place.
            let mut all = Place::ALL.iter().map(|p| place_set(*p));
            let here = set_of(|t| *t == target);
            let whole = all.find(|p| p & here != 0 && p & set == 0);
            let left_out = phrases(whole.unwrap_or(here));
            format!("doesn't {show} on {}", and_list(&left_out))
        }
    }
}

/// What `set` is, each as it follows "on": whole places by their names, then the rest.
fn phrases(set: Set) -> Vec<String> {
    let (mut names, mut rest) = (Vec::new(), set);
    for place in Place::ALL {
        let whole = place_set(place);
        if set & whole == whole {
            names.push(place.phrase().to_string());
            rest &= !whole;
        }
    }
    let drives = rest & place_set(Place::Drive);
    if drives != 0 {
        names.push(kinds(drives));
    }
    let others = targets_in(rest & !drives).map(|(_, t)| word(t).to_string());
    names.extend(others);
    names
}

/// Why `mode` leaves out the selection of `scenario`, as it follows "it": "isn't shown when more
/// than one is selected".
pub(crate) fn mode_reason(mode: &str, scenario: &Scenario, does: Does) -> String {
    let [shows, _, shown] = does.forms();
    // Files with the same extension are of one type.
    let allows = |paths: &[&str]| {
        let scenario = Scenario {
            target: Target::File,
            paths: paths.iter().map(|p| p.to_string()).collect(),
            ..Scenario::default()
        };
        mode_matches(Some(mode), &scenario)
    };
    let (none, one) = (allows(&[]), allows(&["a.x"]));
    let (same, mixed) = (allows(&["a.x", "b.x"]), allows(&["a.x", "b.y"]));
    let only = match (none, one, same, mixed) {
        (true, false, false, false) => Some("nothing is selected"),
        (false, true, true, true) => Some("something is selected"),
        (false, false, true, true) => Some("several are selected"),
        (false, false, true, false) => {
            Some("several files of one type, or several folders, are selected")
        }
        _ => None,
    };
    if let Some(when) = only {
        return format!("only {shows} when {when}");
    }
    let when = match scenario.sel_count() {
        0 => "nothing is selected",
        1 => "only one is selected",
        // Other things have no type.
        _ if same && scenario.target == Target::File => "several of different types are selected",
        _ => "more than one is selected",
    };
    format!("isn't {shown} when {when}")
}

/// Why an entry doesn't show that is in the submenu `menu`, which is left out for `reason`.
pub fn inside_hidden(menu: &str, reason: &str) -> String {
    let rule = |start: &str| Some(reason.strip_prefix(start)?.trim_start());
    let why = if let Some(why) = reason.strip_prefix("it ") {
        why.to_string()
    } else if reason.starts_with("Only when: ") {
        "is left out by Only when".into()
    } else if reason.starts_with("Visibility: ") {
        "is left out by Visibility".into()
    } else if let Some(place) = rule("removed by a rule") {
        format!("isn't shown: a rule removes it {place}")
    } else if let Some(place) = rule("hidden by a rule") {
        format!("isn't shown: a rule hides it {place}")
    } else {
        format!("isn't shown: {reason}")
    };
    format!("the submenu '{menu}' {why}")
}

/// The part of a place that `set` is, in words.
fn kinds(set: Set) -> String {
    let words: Vec<&str> = targets_in(set).map(|(_, t)| word(t)).collect();
    let drives = set & place_set(Place::Drive) != 0;
    format!(
        "{}{}",
        and_list(&words),
        if drives { " drives" } else { "" }
    )
}

/// A target as it follows "on"; for a kind of drive, "drives" comes after it.
fn word(target: &Target) -> &'static str {
    match target {
        Target::File => Place::File.phrase(),
        Target::Dir => Place::Folder.phrase(),
        Target::Drive(DriveKind::Fixed) => "fixed",
        Target::Drive(DriveKind::Usb) => "USB",
        Target::Drive(DriveKind::Dvd) => "DVD",
        Target::Drive(DriveKind::Vhd) => "virtual",
        Target::Drive(DriveKind::Removable) => "removable",
        Target::Drive(DriveKind::Remote) => "network",
        Target::Desktop => "the desktop's icon area",
        Target::Back(BackOf::Desktop) => "the desktop's background",
        Target::Back(BackOf::Dir) => "the background of folders",
        Target::Back(BackOf::Drive) => "the background of drives",
        Target::Back(BackOf::Namespace) => "the background of namespaces",
        Target::Taskbar => Place::Taskbar.phrase(),
        Target::RecycleBin => "the recycle bin",
        Target::Namespace => "namespaces",
        Target::Computer => "This PC",
        Target::TitleBar => "title bars",
        Target::Edit => "text boxes",
        Target::Start => "Start",
    }
}

/// "its 'Only when' decides", for all conditions of the entry and the submenus around it.
fn who_decides(chain: &Chain) -> Option<String> {
    let mut all = Vec::new();
    for (_, menu) in chain.menus() {
        for name in conditions(menu).into_iter().map(label_of) {
            all.push(format!("the '{name}' of the submenu '{}'", name_of(menu)));
        }
    }
    let own = conditions(&chain.entry).into_iter();
    all.extend(own.map(|name| format!("its '{}'", label_of(name))));
    let verb = if all.len() == 1 { "decides" } else { "decide" };
    (!all.is_empty()).then(|| format!("{} {verb}", and_list(&all)))
}

/// "submenu 'T'" or "submenus 'T' and 'U'".
fn submenus(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
    let s = if names.len() == 1 { "" } else { "s" };
    format!("submenu{s} {}", and_list(&quoted))
}

/// "a, b and c"
pub fn and_list<S: AsRef<str>>(items: &[S]) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        out += match i {
            0 => "",
            _ if i + 1 == items.len() => " and ",
            _ => ", ",
        };
        out += item.as_ref();
    }
    out
}

// ---- where a rule applies ----

/// Where a rule applies, and what its `type` has to be to apply elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    /// As it follows "Applies": "everywhere but on the taskbar", "only on files".
    pub now: String,
    /// The other choices: each as `now` has it, and the `type` for it, `None` without one.
    pub others: Vec<(String, Option<String>)>,
}

/// The reach of a rule whose `type` is `text` and which applies to `target`. It can go everywhere,
/// or only to the place `target` is part of. `on` is what the rule's `type` comes to.
pub(crate) fn reach(on: &TypeFilter, text: &str, target: Target) -> Reach {
    let set = set_of(|t| on.matches(t));
    let any = set_of(|t| TypeFilter::default().matches(t));
    let this = set_of(|t| *t == target);
    let places = Place::ALL.iter().map(|p| place_set(*p));
    let here = places.into_iter().find(|p| p & this != 0).unwrap_or(this);
    let mut others = Vec::new();
    // Without a `type` it would no longer apply on the taskbar, which is looked at.
    if set != any && any & this != 0 {
        others.push((applies_on(any), None));
    }
    if set != here {
        others.push((
            applies_on(here),
            Some(shortest_edit(text, here, set & !here)),
        ));
    }
    Reach {
        now: applies_on(set),
        others,
    }
}

/// `set` as it follows "applies".
fn applies_on(set: Set) -> String {
    let left_out = phrases(EVERYTHING & !set);
    let places = phrases(set);
    match (left_out.len(), places.len()) {
        (0, _) => "everywhere".into(),
        (1, _) => format!("everywhere but on {}", left_out[0]),
        (_, 1..=MAX_NAMED) => format!("only on {}", and_list(&places)),
        _ => "only on some kinds of things".into(),
    }
}

// ---- changing one place ----

/// The entry's `type` with `place` on or off. Everything else it matches stays, and so do the
/// words the user wrote where they can.
pub fn with_place(chain: &Chain, place: Place, on: bool) -> TypeEdit {
    if let Some(menu) = chain.hidden_by() {
        return TypeEdit::Refused(match menu {
            None => "Its Visibility hides it everywhere.".into(),
            Some(menu) => format!("The Visibility of the submenu '{menu}' hides it everywhere."),
        });
    }
    let place_set = place_set(place);
    if chain.left_by_menus(place_set) == 0 {
        let menus = chain.limiting(place_set);
        let who = submenus(&menus);
        return TypeEdit::Refused(match place {
            _ if menus.len() == 1 => format!("The {who} doesn't show on {}.", place.phrase()),
            Place::Desktop => format!("The {who} have no part of the desktop in common."),
            _ => format!("The {who} have no {} in common.", place.phrase()),
        });
    }
    if let Some(why) = ignored_type(&chain.entry) {
        return TypeEdit::Refused(why.into());
    }
    let text = match written_type(&chain.entry) {
        Written::Text(text) => text,
        Written::Absent | Written::Computed => String::new(),
    };
    let nested = chain.in_submenu();
    let now = own_set(&chain.entry, nested);
    let wanted = if on {
        now | place_set
    } else {
        now & !place_set
    };
    if wanted != now && chain.left_by_menus(wanted) == 0 {
        return TypeEdit::Refused(
            "This is the last place it shows. Use Only when to limit it, or Delete.".into(),
        );
    }
    let without_type = TypeFilter::written(None, nested);
    if wanted == set_of(|t| without_type.matches(t)) {
        return TypeEdit::Clear;
    }
    if wanted == now {
        return TypeEdit::Set(text);
    }
    TypeEdit::Set(shortest_edit(&text, wanted, now & !wanted))
}

/// A word of the current `type`.
struct Word<'a> {
    text: &'a str,
    kind: TypeWord,
    /// What it names, to include or to exclude.
    set: Set,
}

/// What a `type` starts from: everything with `*`, the default with only exclusions, else what
/// its words name.
#[derive(Clone, Copy, PartialEq)]
enum Base {
    All,
    Default,
    /// Bit `i`: whether the group at `i` in [`GROUPS`] is written as one word.
    Named(u32),
}

/// The `type` that matches exactly `wanted`, which isn't empty, with the fewest words of `text`
/// changed. `taken` is what it no longer matches.
fn shortest_edit(text: &str, wanted: Set, taken: Set) -> String {
    let words: Vec<Word> = type_words(text)
        .map(|text| {
            let kind = TypeWord::parse(text);
            let set = match &kind {
                TypeWord::All => EVERYTHING,
                TypeWord::Include(name) | TypeWord::Exclude(name) => named(name),
            };
            Word { text, kind, set }
        })
        .collect();
    let named_bases = (0..1 << GROUPS.len()).map(Base::Named);
    let (_, best) = [Base::All, Base::Default]
        .into_iter()
        .chain(named_bases)
        .filter_map(|base| rewrite(&words, base, wanted, taken))
        .min_by_key(|(edits, words)| (*edits, words.len()))
        .expect("naming all that is wanted always works");
    best.join(if text.contains(" | ") { " | " } else { "|" })
}

/// `words` changed to match exactly `wanted` from `base`, with the number of words added and
/// dropped; `None` when that base leaves out some of it.
fn rewrite(words: &[Word], base: Base, wanted: Set, taken: Set) -> Option<(usize, Vec<String>)> {
    // An exclusion always wins, so one that hits what is wanted has to go.
    let mut excluded = 0;
    for w in words {
        if matches!(w.kind, TypeWord::Exclude(_)) && w.set & wanted == 0 {
            excluded |= w.set;
        }
    }
    let as_group = |i: usize| matches!(base, Base::Named(groups) if groups & (1 << i) != 0);
    let keep = |w: &&Word| match w.kind {
        TypeWord::All => base == Base::All,
        TypeWord::Exclude(_) => w.set & wanted == 0,
        TypeWord::Include(_) if base == Base::Default => false,
        // It named only what is taken away.
        TypeWord::Include(_) if w.set & taken != 0 && w.set & wanted == 0 => false,
        TypeWord::Include(_) if base == Base::All || w.set & !excluded == 0 => true,
        TypeWord::Include(_) => match GROUPS.iter().position(|g| named(g) == w.set) {
            Some(group) => as_group(group),
            None => w.set & wanted != 0,
        },
    };
    let kept: Vec<&Word> = words.iter().filter(keep).collect();

    let mut added = Vec::new();
    let start = match base {
        Base::All => EVERYTHING,
        Base::Default => set_of(|t| TypeFilter::default().matches(t)),
        Base::Named(_) => {
            let includes = kept
                .iter()
                .filter(|w| matches!(w.kind, TypeWord::Include(_)));
            let mut included = includes.fold(0, |set, w| set | w.set);
            for (i, group) in GROUPS.iter().enumerate() {
                if as_group(i) && named(group) & wanted & !included != 0 {
                    added.push(group.to_string());
                    included |= named(group);
                }
            }
            let missing = targets_in(wanted & !included);
            added.extend(missing.map(|(_, t)| own_name(t).to_string()));
            included | wanted
        }
    };
    if wanted & !start != 0 {
        return None;
    }
    let mut extra = start & !wanted & !excluded;
    for (name, set) in GROUPS.map(|g| (g, named(g))) {
        if (set & extra).count_ones() > 1 && set & wanted == 0 {
            added.push(format!("~{name}"));
            extra &= !set;
        }
    }
    added.extend(targets_in(extra).map(|(_, t)| format!("~{}", own_name(t))));

    let lead = match base {
        Base::All if !kept.iter().any(|w| w.kind == TypeWord::All) => Some("*"),
        // An empty `type` is easily taken for none, so the default is spelled out.
        Base::Default if kept.is_empty() && added.is_empty() => Some("~taskbar"),
        _ => None,
    };
    let edits = words.len() - kept.len() + added.len() + usize::from(lead.is_some());
    let lead_and_kept = lead.into_iter().chain(kept.iter().map(|w| w.text));
    let all = lead_and_kept.map(str::to_string).chain(added).collect();
    Some((edits, all))
}
