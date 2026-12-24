//! Blocks' names for people to read ("Raw Granite"), for the tooltip. Worked out from the
//! names files use ([`crate::blocks::name`]), so a new block has a readable name without
//! anything being done; the cases here only put the words in a natural order. Knows nothing
//! about the HUD.

use crate::blocks::{BlockId, name::block_name};

/// What to call a block.
///
/// * `block`: The block.
///
/// Returns its name, in words.
pub fn display_name(block: BlockId) -> String {
    let name = block_name(block);
    let parts: Vec<String> = name.split('/').map(words).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    match parts.as_slice() {
        ["Rock", rock, "Raw"] => format!("Raw {rock}"),
        ["Rock", rock, "Hardened"] => format!("Hardened {rock}"),
        ["Rock", rock, "Gravel"] => format!("{rock} Gravel"),
        ["Rock", rock, "Cobble"] => format!("{rock} Cobblestone"),
        ["Rock", rock, "Mossy Cobble"] => format!("Mossy {rock} Cobblestone"),
        ["Rock", rock, "Magma"] => format!("{rock} Magma"),
        ["Rock", rock, "Deposit", metal] => format!("{rock} {metal} Deposit"),
        ["Rock", rock, "Ore", "Graded", metal, grade] => format!("{grade} {metal} in {rock}"),
        ["Rock", rock, "Ore", "Mineral", mineral] => format!("{mineral} in {rock}"),
        ["Rock", rock, "Spike", ..] => format!("{rock} Spike"),
        ["Rock", rock, "Loose", _] => format!("Loose {rock}"),
        ["Rock", rock, "Mossy Loose", _] => format!("Mossy Loose {rock}"),
        ["Soil", kind, soil] => format!("{soil} {kind}"),
        ["Kaolin", "Grass"] => "Kaolin Grass".into(),
        ["Kaolin", colour] => format!("{colour} Kaolin"),
        ["Wood", wood, "Log", ..] => format!("{wood} Log"),
        ["Wood", wood, "Bark"] => format!("{wood} Wood"),
        ["Wood", wood, part] => format!("{wood} {part}"),
        ["Fallen Leaves", wood, _] => format!("Fallen {wood} Leaves"),
        ["Krummholz", wood, _] => format!("{wood} Krummholz"),
        ["Snowy Krummholz", wood, _] => format!("Snowy {wood} Krummholz"),
        ["Water" | "Flowing Water", kind, ..] => format!("{kind} Water"),
        ["Flowing Lava", ..] => "Lava".into(),
        ["Snow Layers", _] => "Snow".into(),
        ["Calcite", _] => "Calcite".into(),
        ["Icicle", _] => "Icicle".into(),
        ["Stick", _] => "Stick".into(),
        ["Short Grass", species, _] => with_ending(species, "Grass"),
        [
            "Plant" | "Creeping" | "Rotatable" | "Column Plant",
            plant,
            ..,
        ] => (*plant).into(),
        ["Tall Plant", plant, _] => (*plant).into(),
        ["Crop", crop, _] => format!("Wild {crop}"),
        ["Berry Bush", bush, _] => with_ending(bush, "Bush"),
        ["Cane", bush, _] => format!("{bush} Cane"),
        ["Fruit Branch", tree, ..] => format!("{tree} Branch"),
        ["Fruit Leaves", tree] => format!("{tree} Leaves"),
        ["Banana", _] => "Banana Plant".into(),
        ["Small Ore", metal] => format!("Small {metal}"),
        ["Kelp", kelp, _] => with_ending(kelp, "Kelp"),
        ["Vines", _] => "Jungle Vines".into(),
        ["Saguaro", _] => "Saguaro".into(),
        ["Bamboo", kind, _] => format!("{kind} Bamboo"),
        ["Groundcover", item] => (*item).into(),
        ["Giant Kelp", _] => "Giant Kelp".into(),
        ["Giant Kelp Flower", ..] => "Giant Kelp Flower".into(),
        ["Coral Block", coral] => format!("{coral} Coral Block"),
        ["Coral", coral, "Plant"] => format!("{coral} Coral"),
        ["Coral", coral, ..] => format!("{coral} Coral Fan"),
        // Everything else is one variant, already in words.
        _ => parts.join(" "),
    }
}

/// A name with a word on the end, unless it has it already.
///
/// * `name`: The name.
/// * `ending`: The word.
fn with_ending(name: &str, ending: &str) -> String {
    if name.ends_with(ending) {
        name.into()
    } else {
        format!("{name} {ending}")
    }
}

/// A variant's name in words: `MossyCobble` is "Mossy Cobble".
///
/// * `name`: The variant's name.
fn words(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use worldgen::rock::{Pebbles, Rock, RockForm};

    #[test]
    fn names_read_naturally() {
        let loose = BlockId::Rock(Rock::Granite, RockForm::Loose(Pebbles::Two));
        assert_eq!(display_name(loose), "Loose Granite");
        assert_eq!(display_name(BlockId::GRASS), "Entisol Grass");
        assert_eq!(display_name(BlockId::PeatGrass), "Peat Grass");
    }

    #[test]
    fn every_block_has_a_name_in_words() {
        for block in BlockId::all() {
            let name = display_name(block);
            assert!(
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic() || c == ' '),
                "{block:?}: {name:?}"
            );
        }
    }
}
