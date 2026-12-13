//! In-memory library. Photo identifiers refer to the playback sample collection.
//! Neither thumbnails nor simulated camera assignments belong in exported files.
use super::*;

impl Library {
    pub fn studio() -> Self {
        let mut library = Self {
            loaded: true,
            ..Self::default()
        };
        let samples = [
            (
                15,
                "GREEN",
                json!({"name":"Evergreen","film_simulation":"Classic Chrome","highlight":-1,"shadow":1,"color":-1,"grain":"Weak","author":"FujiMod"}),
            ),
            (
                29,
                "MTLIGHT",
                json!({"name":"Mountain Light","film_simulation":"Velvia","dynamic_range":"dr200","white_balance":"daylight","highlight":-2,"shadow":1}),
            ),
            (
                74,
                "BLUE",
                json!({"name":"Blue Hour","film_simulation":"Provia","white_balance":"shade","highlight":-1,"color":2}),
            ),
            (
                16,
                "COAST",
                json!({"name":"Coastline","film_simulation":"Astia","dynamic_range":"dr400","highlight":-2,"shadow":-1,"color":1}),
            ),
            (
                177,
                "CINE",
                json!({"name":"Cinematic Gold","film_simulation":"Classic Neg.","author":"FujiMod","source_url":"https://fujimod.com/docs/design/app/","white_balance":"daylight","highlight":-1,"shadow":2,"color":1}),
            ),
            (
                110,
                "SUMMER",
                json!({"name":"Late Summer","film_simulation":"Classic Neg.","author":"FujiMod","based_on":"CINE.JSN","remixed_by":"Me","white_balance":"shade","highlight":-1,"shadow":1,"color":2}),
            ),
            (
                84,
                "NIGHT",
                json!({"name":"Night Drive","film_simulation":"Pro Neg. Hi","dynamic_range":"dr200","shadow":1,"color":-2}),
            ),
            (
                121,
                "MONO",
                json!({"name":"Monochrome R","film_simulation":"Monochrome","highlight":-1,"shadow":2,"sharpness":1}),
            ),
            (
                164,
                "STREET",
                json!({"name":"Street Color","film_simulation":"Classic Chrome","white_balance":"auto","color":3,"sharpness":1}),
            ),
            (
                85,
                "AMBER",
                json!({"name":"Amber 200","base":"Classic Chrome","color":2,"shadow":1}),
            ),
            (
                49,
                "PLAIN",
                json!({"name":"High Key","film_simulation":"Pro Neg. Std","dynamic_range":"dr400","shadow":-2,"color":-2}),
            ),
            (
                166,
                "SILVER",
                json!({"name":"Silver Mist","base":"Acros","highlight":-1,"shadow":1}),
            ),
        ];
        for (photo, name, document) in samples {
            let item = library.create(&format!("{name}.JSN"), document);
            library.previews.insert(item.id, photo);
            library.items.push(item);
        }
        library.open(1);
        library
    }
}
