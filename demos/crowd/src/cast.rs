//! Who fights: the models of the two armies, what they carry and the clips they use.

use ruster::{Attachment, CharacterFile};

/// Clips every character has, in the order the files are asked for them.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Idle,
    Run,
    StrikeA,
    StrikeB,
    Cast,
    Hit,
    Death,
    Rise,
}

pub struct Kind {
    pub file: CharacterFile<'static>,
    pub ranged: bool,
    pub health: f32,
    pub damage: f32,
}

const RIGHT: &str = "handslot.r";
const LEFT: &str = "handslot.l";

const fn hero(
    name: &'static str,
    without: &'static [&'static str],
    clips: &'static [&'static str],
) -> CharacterFile<'static> {
    CharacterFile { file: name, without, with: &[], clips }
}

const fn skeleton(
    name: &'static str,
    with: &'static [Attachment<'static>],
    clips: &'static [&'static str],
) -> CharacterFile<'static> {
    CharacterFile { file: name, without: &[], with, clips }
}

const fn hold(file: &'static str, joint: &'static str) -> Attachment<'static> {
    Attachment { file, joint }
}

const BLADE: &str = "skeletons/Skeleton_Blade.gltf";

/// The four of each side. An army takes them in turn.
pub static ARMIES: [[Kind; 4]; 2] = [
    [
        Kind {
            file: hero(
                "adventurers/Knight.glb",
                &["1H_Sword_Offhand", "Rectangle_Shield", "Round_Shield", "Spike_Shield", "2H_Sword"],
                &[
                    "Idle",
                    "Running_A",
                    "1H_Melee_Attack_Slice_Diagonal",
                    "1H_Melee_Attack_Chop",
                    "Block_Attack",
                    "Hit_A",
                    "Death_A",
                    "Lie_StandUp",
                ],
            ),
            ranged: false,
            health: 130.0,
            damage: 20.0,
        },
        Kind {
            file: hero(
                "adventurers/Barbarian.glb",
                &["1H_Axe_Offhand", "Barbarian_Round_Shield", "1H_Axe", "Mug"],
                &[
                    "2H_Melee_Idle",
                    "Running_A",
                    "2H_Melee_Attack_Slice",
                    "2H_Melee_Attack_Chop",
                    "2H_Melee_Attack_Spin",
                    "Hit_B",
                    "Death_B",
                    "Lie_StandUp",
                ],
            ),
            ranged: false,
            health: 110.0,
            damage: 28.0,
        },
        Kind {
            file: hero(
                "adventurers/Mage.glb",
                &["Spellbook", "Spellbook_open", "1H_Wand"],
                &[
                    "Idle",
                    "Running_B",
                    "2H_Melee_Attack_Chop",
                    "2H_Melee_Attack_Slice",
                    "Spellcast_Shoot",
                    "Hit_A",
                    "Death_A",
                    "Lie_StandUp",
                ],
            ),
            ranged: true,
            health: 80.0,
            damage: 24.0,
        },
        Kind {
            file: hero(
                "adventurers/Rogue_Hooded.glb",
                &["1H_Crossbow", "2H_Crossbow", "Throwable"],
                &[
                    "Idle",
                    "Running_A",
                    "Dualwield_Melee_Attack_Slice",
                    "Dualwield_Melee_Attack_Stab",
                    "Throw",
                    "Hit_B",
                    "Death_B",
                    "Lie_StandUp",
                ],
            ),
            ranged: false,
            health: 90.0,
            damage: 24.0,
        },
    ],
    [
        Kind {
            file: skeleton(
                "skeletons/Skeleton_Warrior.glb",
                &[hold(BLADE, RIGHT), hold("skeletons/Skeleton_Shield_Large_A.gltf", LEFT)],
                &[
                    "Idle_Combat",
                    "Running_A",
                    "1H_Melee_Attack_Slice_Diagonal",
                    "1H_Melee_Attack_Chop",
                    "Block_Attack",
                    "Hit_A",
                    "Death_C_Skeletons",
                    "Death_C_Skeletons_Resurrect",
                ],
            ),
            ranged: false,
            health: 130.0,
            damage: 20.0,
        },
        Kind {
            file: skeleton(
                "skeletons/Skeleton_Minion.glb",
                &[hold("skeletons/Skeleton_Axe.gltf", RIGHT), hold("skeletons/Skeleton_Shield_Small_A.gltf", LEFT)],
                &[
                    "Idle_Combat",
                    "Running_C",
                    "1H_Melee_Attack_Chop",
                    "1H_Melee_Attack_Slice_Horizontal",
                    "Taunt",
                    "Hit_B",
                    "Death_C_Skeletons",
                    "Death_C_Skeletons_Resurrect",
                ],
            ),
            ranged: false,
            health: 85.0,
            damage: 20.0,
        },
        Kind {
            file: skeleton(
                "skeletons/Skeleton_Mage.glb",
                &[hold("skeletons/Skeleton_Staff.gltf", RIGHT)],
                &[
                    "Idle_Combat",
                    "Running_B",
                    "2H_Melee_Attack_Chop",
                    "2H_Melee_Attack_Slice",
                    "Spellcast_Shoot",
                    "Hit_A",
                    "Death_C_Skeletons",
                    "Death_C_Skeletons_Resurrect",
                ],
            ),
            ranged: true,
            health: 80.0,
            damage: 24.0,
        },
        Kind {
            file: skeleton(
                "skeletons/Skeleton_Rogue.glb",
                &[hold(BLADE, RIGHT), hold(BLADE, LEFT)],
                &[
                    "Idle_Combat",
                    "Running_A",
                    "Dualwield_Melee_Attack_Slice",
                    "Dualwield_Melee_Attack_Stab",
                    "Throw",
                    "Hit_B",
                    "Death_C_Skeletons",
                    "Death_C_Skeletons_Resurrect",
                ],
            ),
            ranged: false,
            health: 90.0,
            damage: 24.0,
        },
    ],
];

/// Seconds of a clip of a character, by army, kind and [`Move`].
pub type Lengths = [[[f32; 8]; 4]; 2];
