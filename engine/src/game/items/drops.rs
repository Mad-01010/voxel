//! What breaking a block gives, read from JSON so it can be changed without building the
//! game. The built-in rules (`assets/drops.json`) follow TFC's block loot tables for a bare
//! hand; a player's own file is read in front of them. Knows nothing about the world.
//!
//! A table is `{"rules": [...]}`, and the first rule that matches a block wins. A block no
//! rule matches drops itself. A rule is:
//!
//! - `block`: a block's name (F3 shows it), or a list of them. `*` stands for any one part
//!   of a name and `**`, at the end, for all the rest.
//! - `drops`: what it gives, maybe nothing (`[]`). Each has an `item`, a block's name, in
//!   which `$1`, `$2`... are what the pattern's stars stood for, or `"self"` for the block
//!   broken; a `count`, a number or `[least, most]` (1 if left out); and a `chance` from 0
//!   to 1 (1 if left out).

use serde::Deserialize;

use crate::{
    blocks::BlockId,
    blocks::name::{block_name, parse_block},
    game::items::{ItemStack, MAX_STACK},
};

/// The built-in rules.
const BUILT_IN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/drops.json"));

/// The item that means the block broken.
const SELF: &str = "self";

/// A table as it's written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    rules: Vec<RuleFile>,
}

/// A rule as it's written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    block: OneOrMany,
    drops: Vec<Drop>,
}

/// One pattern, or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

/// How many of a drop: a number, or a range.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
enum Count {
    Exactly(u8),
    Between(u8, u8),
}

impl Default for Count {
    fn default() -> Self {
        Count::Exactly(1)
    }
}

/// One thing a rule gives.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Drop {
    item: String,
    #[serde(default)]
    count: Count,
    #[serde(default = "certain")]
    chance: f32,
}

/// The chance of a drop that doesn't say.
fn certain() -> f32 {
    1.0
}

/// A rule ready to match.
#[derive(Clone, Debug)]
struct Rule {
    patterns: Vec<String>,
    drops: Vec<Drop>,
}

/// The rules, and the dice.
#[derive(Clone, Debug)]
pub struct DropTable {
    rules: Vec<Rule>,
    /// The state of the random numbers: never 0.
    state: u64,
}

/// What each star of a pattern stood for in a name.
///
/// * `pattern`: Parts joined by `/`, with `*` and a last `**`.
/// * `name`: A block's name.
///
/// Returns `None` if the pattern doesn't match.
fn captures<'a>(pattern: &str, name: &'a str) -> Option<Vec<&'a str>> {
    let mut found = Vec::new();
    let mut rest = Some(name);
    for part in pattern.split('/') {
        let now = rest?;
        if part == "**" {
            found.push(now);
            rest = None;
            continue;
        }
        let (head, tail) = match now.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (now, None),
        };
        if part == "*" {
            found.push(head);
        } else if part != head {
            return None;
        }
        rest = tail;
    }
    rest.is_none().then_some(found)
}

/// An item's name with its `$n`s filled in.
///
/// * `item`: The name as written.
/// * `found`: What the stars stood for.
fn filled(item: &str, found: &[&str]) -> String {
    // Highest first, so `$1` doesn't eat the start of `$10`.
    (1..=found.len()).rev().fold(item.to_string(), |name, n| {
        name.replace(&format!("${n}"), found[n - 1])
    })
}

/// Reads a table's rules, checking what can be checked without a block to match.
///
/// * `json`: The table's text.
///
/// Returns what's wrong with it, if anything is.
fn parse(json: &str) -> Result<Vec<Rule>, String> {
    let file: File = serde_json::from_str(json).map_err(|e| e.to_string())?;
    file.rules
        .into_iter()
        .map(|rule| {
            let patterns = match rule.block {
                OneOrMany::One(pattern) => vec![pattern],
                OneOrMany::Many(patterns) => patterns,
            };
            for pattern in &patterns {
                if !pattern.contains('*') && parse_block(pattern).is_none() {
                    return Err(format!("there's no block {pattern:?}"));
                }
            }
            for drop in &rule.drops {
                let fixed = drop.item != SELF && !drop.item.contains('$');
                if fixed && parse_block(&drop.item).is_none() {
                    return Err(format!("there's no block {:?}", drop.item));
                }
                if let Count::Between(least, most) = drop.count
                    && least > most
                {
                    return Err(format!("the count [{least}, {most}] is backwards"));
                }
            }
            Ok(Rule {
                patterns,
                drops: rule.drops,
            })
        })
        .collect()
}

impl DropTable {
    /// The built-in table, with a player's rules in front of it.
    ///
    /// * `own`: The text of the player's table, if they have one. If it can't be read it's
    ///   reported and left out.
    /// * `seed`: Where the random numbers start.
    pub fn new(own: Option<&str>, seed: u64) -> Self {
        let mut rules = match own.map(parse) {
            Some(Ok(rules)) => rules,
            Some(Err(why)) => {
                eprintln!("drops.json is left out: {why}");
                Vec::new()
            }
            None => Vec::new(),
        };
        rules.extend(parse(BUILT_IN).expect("the built-in drop table is checked by a test"));
        Self {
            rules,
            state: seed | 1,
        }
    }

    /// The next random number (xorshift).
    fn random(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    /// A little random push for something just dropped, blocks a tick.
    pub fn toss(&mut self) -> [f32; 3] {
        let mut side = || (self.random() % 1000) as f32 / 1000.0 * 0.16 - 0.08;
        let (x, z) = (side(), side());
        [x, 0.2, z]
    }

    /// Whether breaking a block can give anything: a drop left to chance counts.
    ///
    /// * `block`: The block.
    pub fn gives(&self, block: BlockId) -> bool {
        let name = block_name(block);
        let matched = self.rules.iter().find(|rule| {
            rule.patterns
                .iter()
                .any(|pattern| captures(pattern, &name).is_some())
        });
        // A block no rule matches drops itself.
        matched.is_none_or(|rule| {
            rule.drops.iter().any(|drop| {
                let some = match drop.count {
                    Count::Exactly(count) => count > 0,
                    Count::Between(_, most) => most > 0,
                };
                some && drop.chance > 0.0
            })
        })
    }

    /// What breaking a block gives this time.
    ///
    /// * `block`: The block.
    ///
    /// Returns the stacks: often one, maybe none.
    pub fn roll(&mut self, block: BlockId) -> Vec<ItemStack> {
        let name = block_name(block);
        let matched = self.rules.iter().find_map(|rule| {
            rule.patterns
                .iter()
                .find_map(|pattern| captures(pattern, &name))
                .map(|found| (rule.drops.clone(), found))
        });
        let Some((drops, found)) = matched else {
            return vec![ItemStack {
                item: block,
                count: 1,
            }];
        };
        let mut out = Vec::new();
        for drop in drops {
            // The top bits, as a number from 0 up to 1.
            if (self.random() >> 40) as f32 / (1u64 << 24) as f32 >= drop.chance {
                continue;
            }
            let count = match drop.count {
                Count::Exactly(count) => count,
                Count::Between(least, most) => {
                    least + (self.random() % (u64::from(most - least) + 1)) as u8
                }
            };
            let item = if drop.item == SELF {
                Some(block)
            } else {
                parse_block(&filled(&drop.item, &found))
            };
            match item {
                Some(item) if count > 0 => out.push(ItemStack {
                    item,
                    count: count.min(MAX_STACK),
                }),
                Some(_) => {}
                None => eprintln!(
                    "breaking {name} drops {:?}: there's no such block",
                    drop.item
                ),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::{
        plants::{GrassHeight, GrassSpecies},
        rock::{Pebbles, Rock, RockForm},
    };

    fn one(item: BlockId) -> Vec<ItemStack> {
        vec![ItemStack { item, count: 1 }]
    }

    fn roll(block: &str) -> Vec<(String, u8)> {
        DropTable::new(None, 7)
            .roll(parse_block(block).expect(block))
            .into_iter()
            .map(|stack| (block_name(stack.item), stack.count))
            .collect()
    }

    fn gives(item: &str, count: u8) -> Vec<(String, u8)> {
        vec![(item.to_string(), count)]
    }

    #[test]
    fn stars_capture_the_parts_they_stand_for() {
        assert_eq!(
            captures("Rock/*/Raw", "Rock/Chert/Raw"),
            Some(vec!["Chert"])
        );
        assert_eq!(captures("A/**", "A/b/c"), Some(vec!["b/c"]));
        assert_eq!(captures("A/*", "A/b/c"), None);
        assert_eq!(captures("A/**", "A"), None);
        assert_eq!(captures("A", "A"), Some(Vec::new()));
        assert_eq!(filled("x/$2/$1", &["a", "b"]), "x/b/a");
    }

    #[test]
    fn raw_rock_gives_one_to_four_of_its_own_pebbles() {
        let mut table = DropTable::new(None, 3);
        let loose = BlockId::Rock(Rock::Chert, RockForm::Loose(Pebbles::One));
        let mut seen = [false; 5];
        for _ in 0..200 {
            let drops = table.roll(BlockId::Rock(Rock::Chert, RockForm::Raw));
            assert_eq!(drops[0].item, loose);
            seen[drops[0].count as usize] = true;
        }
        assert_eq!(seen, [false, true, true, true, true]);
    }

    #[test]
    fn the_built_in_table_does_what_tfcs_bare_hand_does() {
        assert_eq!(roll("Soil/Grass/Entisol"), gives("Soil/Dirt/Entisol", 1));
        assert_eq!(roll("Wood/Oak/Log/X"), gives("Wood/Oak/Log/Y", 1));
        assert_eq!(
            roll("FallenLeaves/Oak/Three"),
            gives("FallenLeaves/Oak/One", 3)
        );
        assert_eq!(
            roll("Rock/Chert/Loose/Two"),
            gives("Rock/Chert/Loose/One", 2)
        );
        let grass = BlockId::ShortGrass(GrassSpecies::ALL[0], GrassHeight::ALL[0]);
        assert_eq!(DropTable::new(None, 7).roll(grass), []);
        assert_eq!(roll("Snow"), []);
    }

    #[test]
    fn a_block_with_no_rule_drops_itself() {
        let mut table = DropTable::new(None, 1);
        assert_eq!(table.roll(BlockId::Stone), one(BlockId::Stone));
        assert_eq!(table.roll(BlockId::DIRT), one(BlockId::DIRT));
    }

    #[test]
    fn a_players_rules_come_first() {
        let own = r#"{"rules": [{"block": "Stone", "drops": [{"item": "Lamp", "count": 2}]}]}"#;
        let mut table = DropTable::new(Some(own), 1);
        let lamps = ItemStack {
            item: BlockId::Lamp,
            count: 2,
        };
        assert_eq!(table.roll(BlockId::Stone), vec![lamps]);
        assert_eq!(table.roll(BlockId::Snow), [], "the rest still apply");
    }

    #[test]
    fn gives_says_whether_anything_could_drop() {
        let table = DropTable::new(None, 1);
        assert!(table.gives(BlockId::Stone), "no rule: itself");
        assert!(!table.gives(BlockId::Ice));
        let leaves = BlockId::Wood(worldgen::wood::Wood::Oak, worldgen::wood::WoodPart::Leaves);
        assert!(table.gives(leaves), "a stick, sometimes");
    }

    #[test]
    fn a_table_with_a_mistake_is_left_out() {
        for own in [
            "not json",
            r#"{"rules": [{"block": "Stone", "drops": [{"item": "Cheese"}]}]}"#,
            r#"{"rules": [{"block": "Stnoe", "drops": []}]}"#,
            r#"{"rules": [{"block": "Stone", "drops": [], "chanse": 1}]}"#,
        ] {
            assert!(parse(own).is_err(), "{own}");
            let mut table = DropTable::new(Some(own), 1);
            assert_eq!(table.roll(BlockId::Stone), one(BlockId::Stone));
        }
    }
}
