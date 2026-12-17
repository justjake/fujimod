//! Project the shared product catalog into the camera picker once, offline.
use facet::Facet;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Product {
    name: String,
    display_name: Option<String>,
    announced: String,
    image_processor: String,
    wifi: Option<String>,
    bluetooth_le: Option<String>,
    preferred_app: Option<String>,
}

#[derive(Clone, Serialize, Facet)]
pub struct BodyOption {
    asset: String,
    pub(crate) title: String,
    generation: String,
    wireless: String,
}

impl From<Product> for BodyOption {
    fn from(product: Product) -> Self {
        let title = product.display_name.unwrap_or(product.name);
        let mut generation = product
            .announced
            .split_once('-')
            .expect("expected YYYY-MM")
            .0
            .to_owned();
        if product.image_processor != "other" {
            generation.push_str(" · ");
            generation.push_str(&product.image_processor);
        }
        let wireless = [
            product.bluetooth_le.map(|v| format!("Bluetooth {v} LE")),
            product.wifi.map(|wifi| match wifi.as_str() {
                "802.11n" => "Wi-Fi 4".into(),
                "802.11ac" => "Wi-Fi 5".into(),
                _ => wifi,
            }),
            product.preferred_app,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        Self {
            asset: title.replace(' ', "-"),
            title,
            generation,
            wireless,
        }
    }
}

static BODIES: LazyLock<Vec<BodyOption>> = LazyLock::new(|| {
    let mut products: Vec<Product> =
        serde_json::from_str(include_str!("../../../web/data/cameras.json"))
            .expect("invalid camera product catalog");
    products.sort_by(|a, b| b.announced.cmp(&a.announced));
    products.into_iter().map(BodyOption::from).collect()
});

pub(crate) fn find(asset: &str) -> Option<&'static BodyOption> {
    BODIES.iter().find(|row| row.asset == asset)
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub(crate) fn identify(name: &str) -> Option<&'static str> {
    let name = name.trim().to_ascii_uppercase();
    let raw = name
        .strip_prefix("FUJIFILM-")
        .or_else(|| name.strip_prefix("FUJIFILM "))
        .unwrap_or(&name);
    let model = match raw.rsplit_once('-') {
        Some((model, suffix))
            if suffix.len() == 4 && suffix.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            model
        }
        _ => raw,
    };
    let model = compact(model);
    BODIES
        .iter()
        .find(|row| compact(&row.title) == model)
        .map(|row| row.asset.as_str())
}

pub(crate) fn catalog(query: &str) -> Vec<BodyOption> {
    let query = compact(query);
    let query = match query.as_str() {
        "BLUETOOTHLE" => "BLUETOOTH",
        "80211N" => "WIFI4",
        "80211AC" => "WIFI5",
        other => other,
    };
    if query.is_empty() {
        return BODIES.clone();
    }
    let mut matches: Vec<_> = BODIES
        .iter()
        .filter(|row| {
            [&row.title, &row.generation, &row.wireless]
                .iter()
                .any(|field| compact(field).contains(query))
        })
        .cloned()
        .collect();
    // Keep X100 ahead of GFX100 without losing newest-first order.
    matches.sort_by_key(|row| !compact(&row.title).starts_with(query));
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_generations_and_standard_names_find_the_same_cameras() {
        let assets = |query| {
            catalog(query)
                .into_iter()
                .map(|row| row.asset)
                .collect::<Vec<_>>()
        };
        assert_eq!(assets("802.11n"), assets("Wi-Fi 4"));
        assert_eq!(assets("802.11ac"), assets("Wi-Fi 5"));
        assert!(assets("wifi4").iter().any(|id| id == "X70"));
        assert_eq!(find("X70").unwrap().wireless, "Wi-Fi 4 · Camera Remote");
    }

    #[test]
    fn wireless_search_includes_bluetooth_beyond_xapp() {
        let results = catalog("bluetooth 4.0");
        assert!(
            catalog("Bluetooth LE")
                .iter()
                .any(|row| row.asset == "X-H1")
        );
        assert!(catalog("802.11ac").iter().any(|row| row.asset == "X100VI"));
        let h1 = results.iter().find(|row| row.asset == "X-H1").unwrap();
        assert_eq!(h1.wireless, "Bluetooth 4.0 LE · Wi-Fi 4 · Camera Remote");
        assert_eq!(find("X70").unwrap().generation, "2016 · EXR Processor II");
        assert_eq!(
            find("X100VI").unwrap().wireless,
            "Bluetooth 4.2 LE · Wi-Fi 5 · XApp"
        );
    }

    #[test]
    fn models_are_searchable_and_have_matching_illustrations() {
        assert_eq!(identify("FUJIFILM X-T30 II"), Some("X-T30-II"));
        assert_eq!(identify("Pocket X70"), None);
        assert!(catalog("x100 vi").iter().any(|row| row.asset == "X100VI"));
        assert_eq!(catalog("x100")[0].asset, "X100VI");
        let rows = catalog("");
        assert_eq!(
            rows.len(),
            rows.iter()
                .map(|b| &b.asset)
                .collect::<std::collections::HashSet<_>>()
                .len()
        );
        let art = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/src/ui/camera-illustrations");
        for row in rows {
            assert!(
                art.join(format!("{}.generated.svg", row.asset)).is_file(),
                "missing illustration for {}",
                row.title
            );
            assert_eq!(identify(&row.title), Some(row.asset.as_str()));
        }
    }
}
