//! A world's recipes and upgrade levels, as the client plugin is told at login, against OpenOrbit's lines
//! (`tests/fixtures/world_overrides.json`, written by `tools/save_diff/gen_world_overrides.py`).

use lo_data::GameData;
use lo_game::{assembly::Assembly, items::ItemData};
use std::path::Path;

#[test]
fn same_lines_as_openorbit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixtures = root.join("tests/fixtures");
    let want: Vec<String> = serde_json::from_str(
        &std::fs::read_to_string(fixtures.join("world_overrides.json")).unwrap(),
    )
    .unwrap();
    let lines = |world: Option<std::path::PathBuf>| -> Vec<String> {
        let data = GameData::new(root.join("../../data"), world);
        let assembly = Assembly::load(&data).unwrap();
        let items = ItemData::load(&data).unwrap();
        assembly.client_lines(&items).map(str::to_string).collect()
    };
    assert_eq!(
        lines(Some(fixtures.join("world_overrides.world.json"))),
        want
    );
    assert_eq!(lines(None), ["0|OOR|reset", "0|OOU|reset"]);
}
