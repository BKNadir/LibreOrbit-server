//! The ship abilities as the bots see them (`bot/abilities.py`): what each one is for. Using them comes with the bots' ships.

/// What an ability does: heal_self, heal_ally, shield_ally, defense, burst, debuff, control, area, speed, cloak, taunt.
pub fn kinds(ability: &str) -> &'static [&'static str] {
    match ability.strip_prefix("ability_").unwrap_or(ability) {
        "solace"
        | "solace-plus_nano-cluster-repairer-plus"
        | "aegis_hp-repair"
        | "aegis_repair-pod" => &["heal_self", "heal_ally"],
        "aegis_shield-repair" => &["shield_ally"],
        "liberator-plus_self-repair" => &["heal_self"],
        "spectrum"
        | "sentinel"
        | "citadel_fortify"
        | "citadel-plus_prismatic-endurance"
        | "spectrum-plus_prismatic-reflecting"
        | "berserker_rvg"
        | "paladin_last-stand"
        | "tempest_volt-backup"
        | "orcus_assimilate" => &["defense"],
        "tartarus_rapid-fire"
        | "tartarus-plus_rapid-fire-plus"
        | "berserker_bsk"
        | "basilisk_heightened-valour"
        | "holo_self-reversal"
        | "mimesis_scramble"
        | "retiarus_chs"
        | "retiarus-plus_chsp"
        | "tempest_volt-discharge"
        | "hecate_particle-beam"
        | "hecate-plus_particle-beam-plus" => &["burst"],
        "diminisher"
        | "venom"
        | "spearhead_target-marker"
        | "spearhead-plus_neutralizing-marker"
        | "disruptor_shield-disarray"
        | "disruptor_ddol" => &["debuff"],
        "pusat-plus_speed-sap" => &["debuff", "speed"],
        "goliath-x_frozen-claw" => &["control"],
        "hyperion_ga" => &["control", "area"],
        "keres_sle" => &["control", "speed"],
        "solaris_inc" | "solaris-plus_incinerate-plus" | "tempest_voltage-link" | "zephyr_tbr" => {
            &["area"]
        }
        "paladin_ripper" => &["area", "defense"],
        "lightning"
        | "citadel_travel"
        | "tartarus_speed-boost"
        | "tartarus-plus_speed-boost-plus"
        | "retiarus_spc"
        | "retiarus-plus_spcp" => &["speed"],
        "spearhead_ultimate-cloak" => &["cloak"],
        "citadel_draw-fire" => &["taunt"],
        "citadel_protection" => &["taunt", "shield_ally"],
        _ => &[],
    }
}

/// The abilities no bot uses: they change nothing on the map.
const LEFT_OUT: [&str; 13] = [
    "ability_spearhead_double-minimap",
    "ability_spearhead_jam-x",
    "ability_spearhead-plus_jamx-creed",
    "ability_basilisk_noxious-nebula",
    "ability_berserker_shl",
    "ability_disruptor_redirect",
    "ability_holo_enemy-reversal",
    "ability_keres_spr",
    "ability_hammerclaw-plus_reallocate",
    "ability_hyperion_qa",
    "ability_hecate-plus_stockpile",
    "ability_zephyr_mmt",
    "ability_mimesis_phase-out",
];

/// Does a bot use this ability?
pub fn used(ability: &str) -> bool {
    !LEFT_OUT.contains(&ability)
}
