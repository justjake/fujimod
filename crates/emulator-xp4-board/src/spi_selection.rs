//! Explicit unknown SPI selection without assigning an electrical input level.
use serde_json::Value;
pub(crate) fn unknown_spi_input(pin: &Value) -> Result<bool, String> {
    if pin.get("unknown_peer").is_none() {
        return Ok(false);
    }
    let object = pin.as_object().ok_or("invalid unknown SPI input")?;
    if object.len() != 2
        || pin["unknown_peer"] != true
        || pin["basis"].as_str().is_none_or(|v| v.trim().is_empty())
    {
        return Err("invalid unknown SPI input".into());
    }
    Ok(true)
}
pub(crate) fn fixed_spi_level(pin: &Value) -> Result<bool, String> {
    match pin["level"].as_str() {
        Some("low") => Ok(false),
        Some("high") => Ok(true),
        _ => Err("invalid fixed SPI input level".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn unknown_and_fixed_are_exclusive() {
        assert_eq!(
            unknown_spi_input(&json!({"basis":"observed unknown","unknown_peer":true})),
            Ok(true)
        );
        assert_eq!(
            unknown_spi_input(&json!({"basis":"modeled","level":"low"})),
            Ok(false)
        );
        assert_eq!(fixed_spi_level(&json!({"level":"low"})), Ok(false));
        assert_eq!(fixed_spi_level(&json!({"level":"high"})), Ok(true));
        assert!(fixed_spi_level(&json!({"basis":"x"})).is_err());
        assert!(fixed_spi_level(&json!({"level":"invalid"})).is_err());
        for bad in [
            json!({"basis":"x","unknown_peer":false}),
            json!({"basis":"x","unknown_peer":true,"level":"high"}),
            json!({"basis":" ","unknown_peer":true}),
            json!({"basis":"x","unknown_peer":true,"stabilizer_link":{}}),
        ] {
            assert!(unknown_spi_input(&bad).is_err());
        }
    }
}
