//! Blocks' names as text, for files people write (the drop table): the enum's own variant
//! names joined by `/`, so `BlockId::Rock(Rock::Granite, RockForm::Raw)` is
//! `Rock/Granite/Raw`. Nothing is listed here: it goes by how [`BlockId`] serialises, so a
//! new block has a name without anything being done. Knows nothing about drops or the world.

use serde_json::{Map, Value};

use crate::blocks::BlockId;

/// A block's name.
///
/// * `block`: The block.
///
/// Returns its variant names and values, joined by `/`.
pub fn block_name(block: BlockId) -> String {
    /// Adds a serialised value's parts to `out`, outermost first.
    fn flatten(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(name) => out.push(name.clone()),
            Value::Array(values) => values.iter().for_each(|v| flatten(v, out)),
            Value::Object(map) => {
                for (name, payload) in map {
                    out.push(name.clone());
                    flatten(payload, out);
                }
            }
            other => out.push(other.to_string()),
        }
    }
    let value = serde_json::to_value(block).expect("a block is plain data");
    let mut parts = Vec::new();
    flatten(&value, &mut parts);
    parts.join("/")
}

/// The block a name means.
///
/// * `name`: A name as [`block_name`] writes it.
///
/// Returns `None` if there's no such block.
pub fn parse_block(name: &str) -> Option<BlockId> {
    let parts: Vec<&str> = name.split('/').collect();
    // A name doesn't say where one variant's values end and the next's begin, so try each
    // way of grouping them until one is a block.
    values(&parts)
        .into_iter()
        .find_map(|value| serde_json::from_value(value).ok())
}

/// Every serialised value some name parts could stand for.
///
/// * `parts`: The parts: at least one.
fn values(parts: &[&str]) -> Vec<Value> {
    let (head, rest) = (parts[0], &parts[1..]);
    if rest.is_empty() {
        return vec![match head.parse::<u64>() {
            Ok(number) => number.into(),
            Err(_) => head.into(),
        }];
    }
    let variant = |payload: Value| Value::Object(Map::from_iter([(head.to_string(), payload)]));
    // A variant of one value...
    let mut out: Vec<Value> = values(rest).into_iter().map(variant).collect();
    // ...or of several.
    out.extend(
        groups(rest)
            .into_iter()
            .filter(|list| list.len() > 1)
            .map(|list| variant(Value::Array(list))),
    );
    out
}

/// Every way of reading some name parts as a list of values, in order.
///
/// * `parts`: The parts.
fn groups(parts: &[&str]) -> Vec<Vec<Value>> {
    if parts.is_empty() {
        return vec![Vec::new()];
    }
    let mut out = Vec::new();
    for end in 1..=parts.len() {
        for first in values(&parts[..end]) {
            for mut list in groups(&parts[end..]) {
                list.insert(0, first.clone());
                out.push(list);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::{
        direction::{Direction, Directions},
        fluid::Fluid,
        ore::{Grade, Metal, Ore},
        rock::{Pebbles, Rock, RockForm},
        wood::{Axis, Wood, WoodPart},
    };

    #[test]
    fn names_are_the_variants_joined_by_slashes() {
        assert_eq!(block_name(BlockId::Stone), "Stone");
        assert_eq!(
            block_name(BlockId::Rock(Rock::Granite, RockForm::Raw)),
            "Rock/Granite/Raw"
        );
        assert_eq!(block_name(BlockId::GRASS), "Soil/Grass/Entisol");
    }

    #[test]
    fn every_name_reads_back_as_its_block() {
        let ore = RockForm::Ore(Ore::Graded(Metal::NativeCopper, Grade::Rich));
        for block in [
            BlockId::Stone,
            BlockId::GRASS,
            BlockId::SnowLayers(3),
            BlockId::FlowingWater(Fluid::Salt, 4),
            BlockId::Rock(Rock::Basalt, ore),
            BlockId::Rock(Rock::Basalt, RockForm::Loose(Pebbles::Two)),
            BlockId::Wood(Wood::Oak, WoodPart::Log(Axis::Y)),
            BlockId::Vines(Directions::NONE),
            BlockId::GiantKelpFlower(Direction::ALL[2], 1),
        ] {
            let name = block_name(block);
            assert_eq!(parse_block(&name), Some(block), "{name}");
        }
    }

    #[test]
    fn a_name_of_no_block_is_none() {
        for name in ["", "Rock", "Rock/Granite", "Cheese", "Stone/Raw"] {
            assert_eq!(parse_block(name), None, "{name}");
        }
    }
}
