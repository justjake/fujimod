//! Print a code preset's description, or regenerate an invented lens part's
//! record files from its `part.json`.
//!
//! `lens-records --print xf18-55` prints the description as JSON.
//! `lens-records catalog/parts/xf18-55-lens` writes that part's records.
use fujimod_emulator_parts_lens::x_mount::{
    Description, description_from_document, write_generated_records,
};
use std::path::Path;

fn main() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [flag, name] if flag == "--print" || flag == "--part" => {
            let description =
                Description::preset(name).ok_or_else(|| format!("no lens preset named {name}"))?;
            if flag == "--part" {
                let part = part_document(&description)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&part).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&description).map_err(|e| e.to_string())?
            );
            Ok(())
        }
        [] => Err("usage: lens-records --print NAME | PART_DIR...".into()),
        directories => {
            for directory in directories {
                let directory = Path::new(directory);
                let file = directory.join("part.json");
                let text = std::fs::read_to_string(&file)
                    .map_err(|error| format!("{}: {error}", file.display()))?;
                let document = serde_json::from_str(&text)
                    .map_err(|error| format!("{}: {error}", file.display()))?;
                let description = description_from_document(document)
                    .map_err(|error| format!("{}: {error}", file.display()))?;
                write_generated_records(&description, directory)?;
                println!("{}", description.id);
            }
            Ok(())
        }
    }
}

fn part_document(description: &Description) -> Result<serde_json::Value, String> {
    let mut interface = serde_json::to_value(description).map_err(|e| e.to_string())?;
    let object = interface
        .as_object_mut()
        .ok_or("lens description is not an object")?;
    object.remove("schema");
    object.remove("id");
    object.insert(
        "kind".into(),
        serde_json::Value::String("x-mount-lens".into()),
    );
    Ok(serde_json::json!({
        "$schema": "https://fujimod.com/schemas/part.schema.json",
        "schema": 1,
        "id": description.id,
        "model": {"kind": "peripheral", "interface": interface},
    }))
}
