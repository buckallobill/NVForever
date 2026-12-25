//! Concrete JSON entry points for game snapshots and save bodies.
//!
//! Keep the large Serde implementations in this crate. The engine still owns
//! the load policy, including when to repair a null float and retry (#7649).

use crate::game::GameSnapshot;
use fnv_save::{SaveBody, SaveError, SaveHeader};
use std::path::Path;

/// Decode a body with field paths for the loader's null-float repair loop.
/// The caller checks for trailing data after the body.
pub fn deserialize_save_body(
    de: &mut serde_json::Deserializer<serde_json::de::SliceRead<'_>>,
) -> Result<SaveBody<GameSnapshot>, serde_path_to_error::Error<serde_json::Error>> {
    serde_path_to_error::deserialize(de)
}

/// Decode a remapped body directly from the value the loader repairs in place.
pub fn deserialize_remapped_body(
    value: &serde_json::Value,
) -> Result<SaveBody<GameSnapshot>, serde_path_to_error::Error<serde_json::Error>> {
    serde_path_to_error::deserialize(value)
}

/// Encode a save body in the compact JSON format used by the save container.
pub fn save_body_to_vec(body: &SaveBody<GameSnapshot>) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(body)
}

/// Read one complete body without repairing invalid fields.
pub fn save_body_from_slice(bytes: &[u8]) -> Result<SaveBody<GameSnapshot>, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let body = deserialize_save_body(&mut de).map_err(|e| e.into_inner())?;
    de.end()?;
    Ok(body)
}

/// Read the header, thumbnail and typed body of a save file.
pub fn read_save_body(
    path: &Path,
) -> Result<(SaveHeader, Vec<u8>, SaveBody<GameSnapshot>), SaveError> {
    let file = fnv_save::read(path)?;
    let body =
        save_body_from_slice(&file.body).map_err(|e| SaveError::Json(path.to_path_buf(), e))?;
    Ok((file.header, file.shot, body))
}

pub fn snapshot_to_vec(snapshot: &GameSnapshot) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(snapshot)
}

pub fn snapshot_from_slice(bytes: &[u8]) -> Result<GameSnapshot, serde_json::Error> {
    serde_json::from_slice(bytes)
}

pub fn snapshot_to_value(snapshot: &GameSnapshot) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::to_value(snapshot)
}

pub fn snapshot_from_value(value: serde_json::Value) -> Result<GameSnapshot, serde_json::Error> {
    serde_json::from_value(value)
}

pub fn save_body_to_value(
    body: &SaveBody<GameSnapshot>,
) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::to_value(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::GameData;
    use crate::game::{Game, GameConfig};
    use fnv_esm::{LoadOrder, Schema};
    use fnv_save::EngineSnapshot;
    use fnv_script::FunctionTable;
    use fnv_sim::{FormStore, RefTable, SimConfig, World};

    #[test]
    fn save_body_wire_format_and_repair_paths() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let table = FunctionTable::load(&path).unwrap();
        let lo = LoadOrder::new(&[]).unwrap();
        let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = FormStore::build(&lo, &schema);
        let refs = RefTable::build(&lo, &schema);
        let data = GameData::build(&lo, &schema, table, &catalogue, &refs);
        let game = Game::new(
            &data,
            World::new(&forms, &refs, SimConfig::default()),
            GameConfig::default(),
        );

        let mut body = SaveBody::new(game.snapshot(), EngineSnapshot::default());
        body.game.time = 17.5;
        let bytes = save_body_to_vec(&body).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&body).unwrap());
        let loaded = save_body_from_slice(&bytes).unwrap();
        assert_eq!(loaded.game.time, 17.5);
        let mut trailing = bytes;
        trailing.push(b'x');
        assert!(save_body_from_slice(&trailing).is_err());

        body.game.time = f64::NAN;
        let bytes = save_body_to_vec(&body).unwrap();
        assert!(save_body_from_slice(&bytes).is_err());
        let mut de = serde_json::Deserializer::from_slice(&bytes);
        let error = deserialize_save_body(&mut de).err().unwrap();
        assert_eq!(error.path().to_string(), "game.time");
        let mut raw = save_body_to_value(&body).unwrap();
        assert!(raw["game"]["time"].is_null());
        let error = deserialize_remapped_body(&raw).err().unwrap();
        assert_eq!(error.path().to_string(), "game.time");
        raw["game"]["time"] = 0.into();
        assert_eq!(deserialize_remapped_body(&raw).unwrap().game.time, 0.0);
    }
}
