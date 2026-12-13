//! The 118 elements: where each sits in the periodic table and what it is.

/// The broad families the table is coloured by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    AlkaliMetal,
    AlkalineEarthMetal,
    TransitionMetal,
    PostTransitionMetal,
    Metalloid,
    Nonmetal,
    Halogen,
    NobleGas,
    Lanthanide,
    Actinide,
    /// Too short-lived for their chemistry to be known.
    Unknown,
}

impl Category {
    pub const ALL: [Category; 11] = [
        Category::AlkaliMetal,
        Category::AlkalineEarthMetal,
        Category::TransitionMetal,
        Category::PostTransitionMetal,
        Category::Metalloid,
        Category::Nonmetal,
        Category::Halogen,
        Category::NobleGas,
        Category::Lanthanide,
        Category::Actinide,
        Category::Unknown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::AlkaliMetal => "Alkali metal",
            Category::AlkalineEarthMetal => "Alkaline earth metal",
            Category::TransitionMetal => "Transition metal",
            Category::PostTransitionMetal => "Post-transition metal",
            Category::Metalloid => "Metalloid",
            Category::Nonmetal => "Nonmetal",
            Category::Halogen => "Halogen",
            Category::NobleGas => "Noble gas",
            Category::Lanthanide => "Lanthanide",
            Category::Actinide => "Actinide",
            Category::Unknown => "Unknown properties",
        }
    }

    /// Its place in a theme's list of series colours.
    pub fn index(self) -> usize {
        Category::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// Solid, liquid or gas at 20 °C and normal pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Solid,
    Liquid,
    Gas,
    Unknown,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Solid => "Solid",
            State::Liquid => "Liquid",
            State::Gas => "Gas",
            State::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Element {
    pub number: u8,
    pub symbol: &'static str,
    pub name: &'static str,
    /// The standard atomic weight, or in brackets the mass number of the
    /// longest-lived isotope.
    pub mass: &'static str,
    pub category: Category,
    pub state: State,
}

/// The element's row (1–7) and column (1–18) in the main table. The
/// lanthanides and actinides report group 3 and are drawn in the two rows
/// under it; see [`Element::cell`].
impl Element {
    pub fn period(&self) -> u8 {
        match self.number {
            1..=2 => 1,
            3..=10 => 2,
            11..=18 => 3,
            19..=36 => 4,
            37..=54 => 5,
            55..=86 => 6,
            _ => 7,
        }
    }

    /// Its group, 1–18; `None` for the lanthanides and actinides other than
    /// lanthanum and actinium.
    pub fn group(&self) -> Option<u8> {
        let z = self.number;
        let start = [1, 3, 11, 19, 37, 55, 87][usize::from(self.period() - 1)];
        let i = z - start;
        Some(match self.period() {
            1 => {
                if z == 1 {
                    1
                } else {
                    18
                }
            }
            2 | 3 => {
                if i < 2 {
                    i + 1
                } else {
                    i + 11
                }
            }
            4 | 5 => i + 1,
            _ => match i {
                0..=2 => i + 1,
                3..=16 => return None,
                _ => i - 13,
            },
        })
    }

    /// `s`, `p`, `d` or `f`.
    pub fn block(&self) -> char {
        match self.group() {
            None => 'f',
            Some(1 | 2) => 's',
            Some(18) if self.number == 2 => 's',
            Some(3) if matches!(self.number, 57 | 89) => 'f',
            Some(3..=12) => 'd',
            Some(_) => 'p',
        }
    }

    /// Where it is drawn: column 0–17 and row 0–8, where rows 7 and 8 are the
    /// lanthanides and actinides set out under the table.
    pub fn cell(&self) -> (u8, u8) {
        match self.number {
            57..=71 => (self.number - 57 + 2, 7),
            89..=103 => (self.number - 89 + 2, 8),
            _ => (self.group().unwrap_or(3) - 1, self.period() - 1),
        }
    }

    /// The electron configuration in noble-gas shorthand, like `[Ar] 3d⁵ 4s¹`.
    /// Measured for elements up to 103; predicted beyond.
    pub fn configuration(&self) -> String {
        let filled = occupancy(self.number);
        let core = [86u8, 54, 36, 18, 10, 2].into_iter().find(|&n| n < self.number);
        let core_occ = core.map(occupancy).unwrap_or_default();
        let mut parts: Vec<(u8, u8, u8)> = Vec::new();
        for (k, &(n, l)) in ORDER.iter().enumerate() {
            let have = filled.get(k).copied().unwrap_or(0);
            let base = core_occ.get(k).copied().unwrap_or(0);
            if have > 0 && have != base {
                parts.push((n, l, have));
            }
        }
        parts.sort_by_key(|&(n, l, _)| (n, l));
        let mut out = core.map(|c| format!("[{}]", ELEMENTS[usize::from(c) - 1].symbol)).unwrap_or_default();
        for (n, l, e) in parts {
            if !out.is_empty() {
                out.push(' ');
            }
            out += &format!("{n}{}{}", ['s', 'p', 'd', 'f'][usize::from(l)], superscript(e));
        }
        out
    }

    /// Electrons in each shell, innermost first.
    pub fn shells(&self) -> Vec<u8> {
        let mut shells = vec![0u8; 7];
        for (k, e) in occupancy(self.number).into_iter().enumerate() {
            shells[usize::from(ORDER[k].0) - 1] += e;
        }
        while shells.last() == Some(&0) {
            shells.pop();
        }
        shells
    }
}

/// Subshells in filling order, as (n, l).
const ORDER: [(u8, u8); 19] = [
    (1, 0),
    (2, 0),
    (2, 1),
    (3, 0),
    (3, 1),
    (4, 0),
    (3, 2),
    (4, 1),
    (5, 0),
    (4, 2),
    (5, 1),
    (6, 0),
    (4, 3),
    (5, 2),
    (6, 1),
    (7, 0),
    (5, 3),
    (6, 2),
    (7, 1),
];

/// Measured ground states that differ from simple filling: (Z, [(n, l, electrons)]).
/// (n, l, electrons) in one subshell.
type Fill = (u8, u8, u8);

const EXCEPTIONS: &[(u8, &[Fill])] = &[
    (24, &[(3, 2, 5), (4, 0, 1)]),
    (29, &[(3, 2, 10), (4, 0, 1)]),
    (41, &[(4, 2, 4), (5, 0, 1)]),
    (42, &[(4, 2, 5), (5, 0, 1)]),
    (44, &[(4, 2, 7), (5, 0, 1)]),
    (45, &[(4, 2, 8), (5, 0, 1)]),
    (46, &[(4, 2, 10), (5, 0, 0)]),
    (47, &[(4, 2, 10), (5, 0, 1)]),
    (57, &[(4, 3, 0), (5, 2, 1)]),
    (58, &[(4, 3, 1), (5, 2, 1)]),
    (64, &[(4, 3, 7), (5, 2, 1)]),
    (78, &[(5, 2, 9), (6, 0, 1)]),
    (79, &[(5, 2, 10), (6, 0, 1)]),
    (89, &[(5, 3, 0), (6, 2, 1)]),
    (90, &[(5, 3, 0), (6, 2, 2)]),
    (91, &[(5, 3, 2), (6, 2, 1)]),
    (92, &[(5, 3, 3), (6, 2, 1)]),
    (93, &[(5, 3, 4), (6, 2, 1)]),
    (96, &[(5, 3, 7), (6, 2, 1)]),
    (103, &[(6, 2, 0), (7, 1, 1)]),
];

/// Electrons in each subshell of [`ORDER`].
fn occupancy(z: u8) -> Vec<u8> {
    let mut left = z;
    let mut out = Vec::new();
    for &(_, l) in &ORDER {
        let cap = 4 * l + 2;
        let e = left.min(cap);
        out.push(e);
        left -= e;
    }
    if let Some((_, fix)) = EXCEPTIONS.iter().find(|(n, _)| *n == z) {
        for &(n, l, e) in *fix {
            if let Some(k) = ORDER.iter().position(|&s| s == (n, l)) {
                out[k] = e;
            }
        }
    }
    out
}

fn superscript(n: u8) -> String {
    const DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    n.to_string().chars().map(|c| DIGITS[c.to_digit(10).unwrap_or(0) as usize]).collect()
}

/// The element of the day, then the rest of the table in an order that
/// changes daily: `step` counts on from there.
pub fn featured(day: i64, step: u64) -> &'static Element {
    let n = ELEMENTS.len() as u64;
    // A fixed odd multiplier walks every element once before repeating.
    let start = (day.rem_euclid(n as i64) as u64 * 37) % n;
    &ELEMENTS[((start + step * 47) % n) as usize]
}

pub fn by_number(z: u8) -> Option<&'static Element> {
    ELEMENTS.get(usize::from(z).checked_sub(1)?)
}

/// The element named or with this symbol ("iron", "Fe"), ignoring case.
pub fn find(word: &str) -> Option<&'static Element> {
    let w = word.trim();
    ELEMENTS.iter().find(|e| e.name.eq_ignore_ascii_case(w) || e.symbol.eq_ignore_ascii_case(w)).or_else(|| {
        match w.to_ascii_lowercase().as_str() {
            "aluminum" => find("aluminium"),
            "cesium" => find("caesium"),
            "sulphur" => find("sulfur"),
            _ => None,
        }
    })
}

use Category as C;
use State as S;

macro_rules! el {
    ($z:expr, $sym:expr, $name:expr, $mass:expr, $cat:ident, $state:ident) => {
        Element { number: $z, symbol: $sym, name: $name, mass: $mass, category: C::$cat, state: S::$state }
    };
}

pub static ELEMENTS: [Element; 118] = [
    el!(1, "H", "Hydrogen", "1.008", Nonmetal, Gas),
    el!(2, "He", "Helium", "4.0026", NobleGas, Gas),
    el!(3, "Li", "Lithium", "6.94", AlkaliMetal, Solid),
    el!(4, "Be", "Beryllium", "9.0122", AlkalineEarthMetal, Solid),
    el!(5, "B", "Boron", "10.81", Metalloid, Solid),
    el!(6, "C", "Carbon", "12.011", Nonmetal, Solid),
    el!(7, "N", "Nitrogen", "14.007", Nonmetal, Gas),
    el!(8, "O", "Oxygen", "15.999", Nonmetal, Gas),
    el!(9, "F", "Fluorine", "18.998", Halogen, Gas),
    el!(10, "Ne", "Neon", "20.180", NobleGas, Gas),
    el!(11, "Na", "Sodium", "22.990", AlkaliMetal, Solid),
    el!(12, "Mg", "Magnesium", "24.305", AlkalineEarthMetal, Solid),
    el!(13, "Al", "Aluminium", "26.982", PostTransitionMetal, Solid),
    el!(14, "Si", "Silicon", "28.085", Metalloid, Solid),
    el!(15, "P", "Phosphorus", "30.974", Nonmetal, Solid),
    el!(16, "S", "Sulfur", "32.06", Nonmetal, Solid),
    el!(17, "Cl", "Chlorine", "35.45", Halogen, Gas),
    el!(18, "Ar", "Argon", "39.95", NobleGas, Gas),
    el!(19, "K", "Potassium", "39.098", AlkaliMetal, Solid),
    el!(20, "Ca", "Calcium", "40.078", AlkalineEarthMetal, Solid),
    el!(21, "Sc", "Scandium", "44.956", TransitionMetal, Solid),
    el!(22, "Ti", "Titanium", "47.867", TransitionMetal, Solid),
    el!(23, "V", "Vanadium", "50.942", TransitionMetal, Solid),
    el!(24, "Cr", "Chromium", "51.996", TransitionMetal, Solid),
    el!(25, "Mn", "Manganese", "54.938", TransitionMetal, Solid),
    el!(26, "Fe", "Iron", "55.845", TransitionMetal, Solid),
    el!(27, "Co", "Cobalt", "58.933", TransitionMetal, Solid),
    el!(28, "Ni", "Nickel", "58.693", TransitionMetal, Solid),
    el!(29, "Cu", "Copper", "63.546", TransitionMetal, Solid),
    el!(30, "Zn", "Zinc", "65.38", TransitionMetal, Solid),
    el!(31, "Ga", "Gallium", "69.723", PostTransitionMetal, Solid),
    el!(32, "Ge", "Germanium", "72.630", Metalloid, Solid),
    el!(33, "As", "Arsenic", "74.922", Metalloid, Solid),
    el!(34, "Se", "Selenium", "78.971", Nonmetal, Solid),
    el!(35, "Br", "Bromine", "79.904", Halogen, Liquid),
    el!(36, "Kr", "Krypton", "83.798", NobleGas, Gas),
    el!(37, "Rb", "Rubidium", "85.468", AlkaliMetal, Solid),
    el!(38, "Sr", "Strontium", "87.62", AlkalineEarthMetal, Solid),
    el!(39, "Y", "Yttrium", "88.906", TransitionMetal, Solid),
    el!(40, "Zr", "Zirconium", "91.224", TransitionMetal, Solid),
    el!(41, "Nb", "Niobium", "92.906", TransitionMetal, Solid),
    el!(42, "Mo", "Molybdenum", "95.95", TransitionMetal, Solid),
    el!(43, "Tc", "Technetium", "[98]", TransitionMetal, Solid),
    el!(44, "Ru", "Ruthenium", "101.07", TransitionMetal, Solid),
    el!(45, "Rh", "Rhodium", "102.91", TransitionMetal, Solid),
    el!(46, "Pd", "Palladium", "106.42", TransitionMetal, Solid),
    el!(47, "Ag", "Silver", "107.87", TransitionMetal, Solid),
    el!(48, "Cd", "Cadmium", "112.41", TransitionMetal, Solid),
    el!(49, "In", "Indium", "114.82", PostTransitionMetal, Solid),
    el!(50, "Sn", "Tin", "118.71", PostTransitionMetal, Solid),
    el!(51, "Sb", "Antimony", "121.76", Metalloid, Solid),
    el!(52, "Te", "Tellurium", "127.60", Metalloid, Solid),
    el!(53, "I", "Iodine", "126.90", Halogen, Solid),
    el!(54, "Xe", "Xenon", "131.29", NobleGas, Gas),
    el!(55, "Cs", "Caesium", "132.91", AlkaliMetal, Solid),
    el!(56, "Ba", "Barium", "137.33", AlkalineEarthMetal, Solid),
    el!(57, "La", "Lanthanum", "138.91", Lanthanide, Solid),
    el!(58, "Ce", "Cerium", "140.12", Lanthanide, Solid),
    el!(59, "Pr", "Praseodymium", "140.91", Lanthanide, Solid),
    el!(60, "Nd", "Neodymium", "144.24", Lanthanide, Solid),
    el!(61, "Pm", "Promethium", "[145]", Lanthanide, Solid),
    el!(62, "Sm", "Samarium", "150.36", Lanthanide, Solid),
    el!(63, "Eu", "Europium", "151.96", Lanthanide, Solid),
    el!(64, "Gd", "Gadolinium", "157.25", Lanthanide, Solid),
    el!(65, "Tb", "Terbium", "158.93", Lanthanide, Solid),
    el!(66, "Dy", "Dysprosium", "162.50", Lanthanide, Solid),
    el!(67, "Ho", "Holmium", "164.93", Lanthanide, Solid),
    el!(68, "Er", "Erbium", "167.26", Lanthanide, Solid),
    el!(69, "Tm", "Thulium", "168.93", Lanthanide, Solid),
    el!(70, "Yb", "Ytterbium", "173.05", Lanthanide, Solid),
    el!(71, "Lu", "Lutetium", "174.97", Lanthanide, Solid),
    el!(72, "Hf", "Hafnium", "178.49", TransitionMetal, Solid),
    el!(73, "Ta", "Tantalum", "180.95", TransitionMetal, Solid),
    el!(74, "W", "Tungsten", "183.84", TransitionMetal, Solid),
    el!(75, "Re", "Rhenium", "186.21", TransitionMetal, Solid),
    el!(76, "Os", "Osmium", "190.23", TransitionMetal, Solid),
    el!(77, "Ir", "Iridium", "192.22", TransitionMetal, Solid),
    el!(78, "Pt", "Platinum", "195.08", TransitionMetal, Solid),
    el!(79, "Au", "Gold", "196.97", TransitionMetal, Solid),
    el!(80, "Hg", "Mercury", "200.59", TransitionMetal, Liquid),
    el!(81, "Tl", "Thallium", "204.38", PostTransitionMetal, Solid),
    el!(82, "Pb", "Lead", "207.2", PostTransitionMetal, Solid),
    el!(83, "Bi", "Bismuth", "208.98", PostTransitionMetal, Solid),
    el!(84, "Po", "Polonium", "[209]", PostTransitionMetal, Solid),
    el!(85, "At", "Astatine", "[210]", Halogen, Solid),
    el!(86, "Rn", "Radon", "[222]", NobleGas, Gas),
    el!(87, "Fr", "Francium", "[223]", AlkaliMetal, Solid),
    el!(88, "Ra", "Radium", "[226]", AlkalineEarthMetal, Solid),
    el!(89, "Ac", "Actinium", "[227]", Actinide, Solid),
    el!(90, "Th", "Thorium", "232.04", Actinide, Solid),
    el!(91, "Pa", "Protactinium", "231.04", Actinide, Solid),
    el!(92, "U", "Uranium", "238.03", Actinide, Solid),
    el!(93, "Np", "Neptunium", "[237]", Actinide, Solid),
    el!(94, "Pu", "Plutonium", "[244]", Actinide, Solid),
    el!(95, "Am", "Americium", "[243]", Actinide, Solid),
    el!(96, "Cm", "Curium", "[247]", Actinide, Solid),
    el!(97, "Bk", "Berkelium", "[247]", Actinide, Solid),
    el!(98, "Cf", "Californium", "[251]", Actinide, Solid),
    el!(99, "Es", "Einsteinium", "[252]", Actinide, Solid),
    el!(100, "Fm", "Fermium", "[257]", Actinide, Solid),
    el!(101, "Md", "Mendelevium", "[258]", Actinide, Solid),
    el!(102, "No", "Nobelium", "[259]", Actinide, Solid),
    el!(103, "Lr", "Lawrencium", "[266]", Actinide, Solid),
    el!(104, "Rf", "Rutherfordium", "[267]", TransitionMetal, Unknown),
    el!(105, "Db", "Dubnium", "[268]", TransitionMetal, Unknown),
    el!(106, "Sg", "Seaborgium", "[269]", TransitionMetal, Unknown),
    el!(107, "Bh", "Bohrium", "[270]", TransitionMetal, Unknown),
    el!(108, "Hs", "Hassium", "[269]", TransitionMetal, Unknown),
    el!(109, "Mt", "Meitnerium", "[278]", Unknown, Unknown),
    el!(110, "Ds", "Darmstadtium", "[281]", Unknown, Unknown),
    el!(111, "Rg", "Roentgenium", "[282]", Unknown, Unknown),
    el!(112, "Cn", "Copernicium", "[285]", Unknown, Unknown),
    el!(113, "Nh", "Nihonium", "[286]", Unknown, Unknown),
    el!(114, "Fl", "Flerovium", "[289]", Unknown, Unknown),
    el!(115, "Mc", "Moscovium", "[290]", Unknown, Unknown),
    el!(116, "Lv", "Livermorium", "[293]", Unknown, Unknown),
    el!(117, "Ts", "Tennessine", "[294]", Unknown, Unknown),
    el!(118, "Og", "Oganesson", "[294]", Unknown, Unknown),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_in_order() {
        for (i, e) in ELEMENTS.iter().enumerate() {
            assert_eq!(usize::from(e.number), i + 1, "{}", e.name);
        }
    }

    #[test]
    fn every_cell_is_taken_once() {
        let mut seen = std::collections::HashSet::new();
        for e in &ELEMENTS {
            let (c, r) = e.cell();
            assert!(c < 18 && r < 9, "{} at {c},{r}", e.name);
            assert!(seen.insert((c, r)), "{} shares {c},{r}", e.name);
        }
        assert_eq!(by_number(26).unwrap().cell(), (7, 3));
        assert_eq!(by_number(2).unwrap().cell(), (17, 0));
        assert_eq!(by_number(118).unwrap().cell(), (17, 6));
        assert_eq!(by_number(71).unwrap().cell(), (16, 7));
        assert_eq!(by_number(72).unwrap().cell(), (3, 5));
    }

    #[test]
    fn groups_and_blocks() {
        let g = |z| by_number(z).unwrap().group();
        assert_eq!(
            (g(1), g(2), g(5), g(21), g(80), g(86), g(60)),
            (Some(1), Some(18), Some(13), Some(3), Some(12), Some(18), None)
        );
        let b = |z| by_number(z).unwrap().block();
        assert_eq!([b(1), b(2), b(6), b(26), b(60), b(92), b(113)], ['s', 's', 'p', 'd', 'f', 'f', 'p']);
    }

    #[test]
    fn configurations() {
        let c = |z| by_number(z).unwrap().configuration();
        assert_eq!(c(1), "1s¹");
        assert_eq!(c(8), "[He] 2s² 2p⁴");
        assert_eq!(c(24), "[Ar] 3d⁵ 4s¹");
        assert_eq!(c(26), "[Ar] 3d⁶ 4s²");
        assert_eq!(c(29), "[Ar] 3d¹⁰ 4s¹");
        assert_eq!(c(46), "[Kr] 4d¹⁰");
        assert_eq!(c(79), "[Xe] 4f¹⁴ 5d¹⁰ 6s¹");
        assert_eq!(c(92), "[Rn] 5f³ 6d¹ 7s²");
        assert_eq!(by_number(26).unwrap().shells(), [2, 8, 14, 2]);
        assert_eq!(by_number(54).unwrap().shells(), [2, 8, 18, 18, 8]);
        for e in &ELEMENTS {
            assert_eq!(e.shells().iter().map(|&s| u32::from(s)).sum::<u32>(), u32::from(e.number), "{}", e.name);
        }
    }

    #[test]
    fn featured_walks_the_whole_table() {
        let mut seen = std::collections::HashSet::new();
        for step in 0..118 {
            seen.insert(featured(20_000, step).number);
        }
        assert_eq!(seen.len(), 118);
        assert_ne!(featured(1, 0).number, featured(2, 0).number);
    }

    #[test]
    fn found_by_name_or_symbol() {
        assert_eq!(find("iron").unwrap().number, 26);
        assert_eq!(find("AU").unwrap().number, 79);
        assert_eq!(find("aluminum").unwrap().number, 13);
        assert!(find("kryptonite").is_none());
    }
}
