//! Resolve host requests against the installed panel before queuing an edge.
use super::{Actuator, Interface, Pose, Spec};

/// Evidence available once the driver completes this transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confirmation {
    Scanner,
    Timed,
    Device,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contact {
    pub id: String,
    pub position: String,
    pub confirmation: Confirmation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Turn {
    Encoder,
    /// Momentary contact to pulse once per detent.
    Contact(String),
}

impl Actuator {
    fn contact(&self, pose: &Pose) -> Contact {
        Contact {
            id: self.id.clone(),
            position: pose.position.clone(),
            confirmation: if !pose.expected.is_empty() {
                Confirmation::Scanner
            } else if pose.hold_ticks > 0 {
                Confirmation::Timed
            } else {
                Confirmation::Device
            },
        }
    }
}

impl Spec {
    fn available(&self, id: &str) -> Result<(), String> {
        if let Some(input) = self.catalog.iter().find(|c| c.id == id && !c.supported) {
            let reason = input.unavailable.as_deref().unwrap_or("unavailable");
            return Err(format!("physical control {id} is unavailable: {reason}"));
        }
        Ok(())
    }

    fn button(&self, id: &str) -> Result<&Actuator, String> {
        let momentary = |name: &str| self.actuators.iter().find(|a| a.id == name && a.momentary);
        let member = format!("{id}.press");
        if let Some(button) = momentary(id).or_else(|| momentary(&member)) {
            self.available(&button.id)?;
            if button.states.len() < 2 {
                return Err(format!(
                    "button {} lacks a released or pressed pose",
                    button.id
                ));
            }
            return Ok(button);
        }
        self.available(&member)?;
        self.available(id)?;
        Err(format!("no physical button for {id}"))
    }

    pub fn press(&self, id: &str, stage: Option<&str>) -> Result<Contact, String> {
        let button = self.button(id)?;
        let stages = &button.states[1..];
        let staged = stages.len() > 1
            || self
                .catalog
                .iter()
                .any(|c| c.id == button.id && (c.kind == "shutter" || c.stages.is_some()));
        let pose = if staged {
            stages
                .iter()
                .find(|s| Some(s.position.as_str()) == stage)
                .ok_or_else(|| {
                    let choices = stages
                        .iter()
                        .map(|s| s.position.as_str())
                        .collect::<Vec<_>>();
                    format!("{id} requires a stage from {}", choices.join(", "))
                })?
        } else {
            if stage.is_some() {
                return Err(format!("button {id} does not accept a stage"));
            }
            &stages[0]
        };
        Ok(button.contact(pose))
    }

    pub fn release(&self, id: &str) -> Result<Contact, String> {
        let button = self.button(id)?;
        Ok(button.contact(&button.states[0]))
    }

    pub fn position(&self, id: &str, position: &str) -> Result<Contact, String> {
        self.available(id)?;
        let actuator = self
            .actuators
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| format!("no physical positions for {id}"))?;
        if actuator.momentary {
            return Err(format!("button {id} requires a press or release"));
        }
        let pose = actuator
            .states
            .iter()
            .find(|s| s.position == position)
            .ok_or_else(|| {
                let choices = actuator
                    .states
                    .iter()
                    .map(|s| s.position.as_str())
                    .collect::<Vec<_>>();
                format!(
                    "unknown position {position} for {id}, positions are {}",
                    choices.join(", ")
                )
            })?;
        Ok(actuator.contact(pose))
    }

    /// The id to turn for this catalog item. A dial can expose its two
    /// directions as separate buttons without a row for the dial itself.
    pub fn turn_id<'a>(&self, id: &'a str) -> Option<&'a str> {
        if self
            .interfaces
            .iter()
            .any(|i| matches!(i, Interface::Rotary { id: name, .. } if name == id))
        {
            return self.available(id).is_ok().then_some(id);
        }
        let (dial, direction) = id.rsplit_once('.')?;
        let step = match direction {
            "increase" => 1,
            "decrease" => -1,
            _ => return None,
        };
        matches!(self.turn(dial, step), Ok(Turn::Contact(member)) if member == id).then_some(dial)
    }

    pub fn turn(&self, id: &str, steps: i32) -> Result<Turn, String> {
        if steps == 0 {
            return Err("turn requires a nonzero step count".into());
        }
        if self
            .interfaces
            .iter()
            .any(|i| matches!(i, Interface::Rotary { id: name, .. } if name == id))
        {
            self.available(id)?;
            return Ok(Turn::Encoder);
        }
        let direction = if steps > 0 { "increase" } else { "decrease" };
        let member = format!("{id}.{direction}");
        self.available(&member)?;
        if !self.actuators.iter().any(|a| a.id == member && a.momentary) {
            self.available(id)?;
            return Err(format!("no rotary interface or {member} button for {id}"));
        }
        Ok(Turn::Contact(self.press(&member, None)?.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contact_driver::Check;
    use serde_json::json;

    fn panel() -> Spec {
        let mut spec = Spec {
            poll_ticks: 1,
            max_phase_ticks: 100,
            catalog: vec![],
            actuators: vec![],
            interfaces: vec![Interface::Rotary {
                id: "encoder".into(),
                node: "wheel".into(),
                edges_per_step: 4,
            }],
        };
        for (id, kind, states) in [
            ("shutter", "shutter", &["up", "half", "full"][..]),
            ("encoder", "button", &["up", "down"]),
            ("dial.press", "button", &["up", "down"]),
            ("dial.increase", "button", &["up", "down"]),
            ("dial.decrease", "button", &["up", "down"]),
            ("selector", "switch", &["low", "high"]),
        ] {
            let mut input = json!({"id":id, "label":id, "kind":kind, "supported":true});
            if kind == "shutter" {
                input["stages"] =
                    json!([{"id":"half","label":"Half"},{"id":"full","label":"Full"}]);
            }
            spec.catalog.push(serde_json::from_value(input).unwrap());
            let momentary = kind != "switch";
            spec.actuators.push(Actuator {
                id: id.into(),
                momentary,
                states: states
                    .iter()
                    .map(|&position| Pose {
                        position: position.into(),
                        ready: vec![],
                        expected: vec![],
                        hold_ticks: if momentary { 10 } else { 0 },
                    })
                    .collect(),
            });
        }
        spec
    }

    #[test]
    fn shutter_requires_a_pressed_stage_and_releases_to_the_first_pose() {
        let spec = panel();
        for stage in [None, Some("up"), Some("unknown")] {
            assert!(
                spec.press("shutter", stage)
                    .unwrap_err()
                    .contains("half, full")
            );
        }
        for stage in ["half", "full"] {
            let contact = spec.press("shutter", Some(stage)).unwrap();
            assert_eq!(contact.position, stage);
            assert_eq!(contact.confirmation, Confirmation::Timed);
        }
        assert_eq!(spec.release("shutter").unwrap().position, "up");
        assert!(spec.position("shutter", "half").is_err());
    }

    #[test]
    fn dial_pushes_and_detents_resolve_independently() {
        let spec = panel();
        assert_eq!(spec.press("dial", None).unwrap().id, "dial.press");
        assert_eq!(spec.release("dial").unwrap().id, "dial.press");
        assert_eq!(spec.press("dial.press", None).unwrap().position, "down");
        assert_eq!(
            spec.turn("dial", 2).unwrap(),
            Turn::Contact("dial.increase".into())
        );
        assert_eq!(
            spec.turn("dial", -3).unwrap(),
            Turn::Contact("dial.decrease".into())
        );
        assert_eq!(spec.turn_id("dial.increase"), Some("dial"));
        assert_eq!(spec.turn_id("dial.decrease"), Some("dial"));
        assert_eq!(spec.turn_id("dial.press"), None);
        assert_eq!(spec.turn_id("encoder"), Some("encoder"));
        assert!(spec.turn("dial", 0).is_err());
        assert_eq!(spec.turn("encoder", -1).unwrap(), Turn::Encoder);
        assert_eq!(spec.press("encoder", None).unwrap().id, "encoder");
        assert!(spec.press("encoder", Some("down")).is_err());
        assert!(spec.press("encoder.unknown", None).is_err());
        assert!(spec.turn("selector", 1).is_err());
    }

    #[test]
    fn evidence_depends_on_the_selected_pose() {
        let mut spec = panel();
        let selector = spec
            .actuators
            .iter_mut()
            .find(|a| a.id == "selector")
            .unwrap();
        let check = Check {
            address: 4,
            bytes: vec![1],
            pointer: None,
        };
        selector.states[1].ready.push(check.clone());
        selector.states[1].expected.push(check);
        assert_eq!(
            spec.position("selector", "high").unwrap().confirmation,
            Confirmation::Scanner
        );
        assert_eq!(
            spec.position("selector", "low").unwrap().confirmation,
            Confirmation::Device
        );
        assert!(spec.position("selector", "medium").is_err());
        assert!(spec.press("selector", None).is_err());
        assert!(spec.release("selector").is_err());
    }

    #[test]
    fn unavailable_members_keep_the_catalog_reason() {
        let mut spec = panel();
        spec.actuators.retain(|a| a.id != "dial.decrease");
        let member = spec
            .catalog
            .iter_mut()
            .find(|c| c.id == "dial.decrease")
            .unwrap();
        member.supported = false;
        member.unavailable = Some("missing wiring".into());
        assert!(
            spec.turn("dial", -1)
                .unwrap_err()
                .contains("missing wiring")
        );
        assert!(
            spec.press("dial.decrease", None)
                .unwrap_err()
                .contains("missing wiring")
        );
        assert!(spec.turn("dial", 1).is_ok());
        assert_eq!(spec.turn_id("dial.decrease"), None);
    }
}
