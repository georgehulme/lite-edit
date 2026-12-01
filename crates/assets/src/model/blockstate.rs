//! Blockstate JSON: `variants` and `multipart` definitions.

use serde_json::Value;

use crate::location::ResourceLocation;

/// One model choice of a blockstate entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Variant {
    /// Model location, e.g. `minecraft:block/stone`.
    pub model: ResourceLocation,
    /// Rotation around X in degrees (0, 90, 180, 270).
    pub x: u16,
    /// Rotation around Y in degrees (0, 90, 180, 270).
    pub y: u16,
    /// Whether textures stay world-aligned under rotation.
    pub uvlock: bool,
    /// Relative weight for random selection.
    pub weight: u32,
}

/// A multipart `when` condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// All sub-conditions hold.
    And(Vec<Self>),
    /// Any sub-condition holds.
    Or(Vec<Self>),
    /// Every listed property has one of the values (`!` prefix negates the set).
    Properties(Vec<PropertyTest>),
}

/// One `key: "a|b"` test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyTest {
    key: String,
    values: Vec<String>,
    negate: bool,
}

impl Condition {
    /// Evaluates the condition against a block's properties.
    #[must_use]
    pub fn matches(&self, props: &[(String, String)]) -> bool {
        match self {
            Self::And(c) => c.iter().all(|c| c.matches(props)),
            Self::Or(c) => c.iter().any(|c| c.matches(props)),
            Self::Properties(tests) => tests.iter().all(|t| {
                let found = props
                    .iter()
                    .find(|(k, _)| *k == t.key)
                    .is_some_and(|(_, v)| t.values.contains(v));
                found != t.negate
            }),
        }
    }
}

/// The `key=value` pairs of a `variants` key; empty for `""`.
pub type PropertyKey = Vec<(String, String)>;

/// A parsed blockstate file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockStateDef {
    /// `variants`: property conditions → weighted alternatives.
    Variants(Vec<(PropertyKey, Vec<Variant>)>),
    /// `multipart`: every case whose condition holds contributes its weighted alternatives.
    Multipart(Vec<(Option<Condition>, Vec<Variant>)>),
}

impl BlockStateDef {
    /// Parses a blockstate document. Returns warnings for skipped entries alongside the result.
    ///
    /// # Errors
    /// Returns a message if the document has neither usable `variants` nor `multipart`.
    pub fn parse(json: &Value) -> Result<(Self, Vec<String>), String> {
        let mut warnings = Vec::new();
        if let Some(variants) = json.get("variants").and_then(Value::as_object) {
            let mut out = Vec::new();
            for (key, value) in variants {
                match parse_variant_list(value, &mut warnings) {
                    Some(list) => out.push((parse_key(key), list)),
                    None => warnings.push(format!("variant {key:?} has no valid model")),
                }
            }
            return Ok((Self::Variants(out), warnings));
        }
        if let Some(cases) = json.get("multipart").and_then(Value::as_array) {
            let mut out = Vec::new();
            for case in cases {
                let when = match case.get("when").map(parse_condition) {
                    None => None,
                    Some(Ok(c)) => Some(c),
                    Some(Err(e)) => {
                        warnings.push(format!("skipping multipart case: {e}"));
                        continue;
                    }
                };
                match case
                    .get("apply")
                    .and_then(|a| parse_variant_list(a, &mut warnings))
                {
                    Some(list) => out.push((when, list)),
                    None => warnings.push("multipart case has no valid model".to_owned()),
                }
            }
            return Ok((Self::Multipart(out), warnings));
        }
        Err("blockstate has neither \"variants\" nor \"multipart\"".to_owned())
    }

    /// The weighted alternatives that apply to `props`: one entry for `variants` (the most
    /// specific matching key), any number for `multipart`.
    #[must_use]
    pub fn select(&self, props: &[(String, String)]) -> Vec<&[Variant]> {
        match self {
            Self::Variants(entries) => entries
                .iter()
                .filter(|(conds, _)| {
                    conds
                        .iter()
                        .all(|(k, v)| props.iter().any(|(pk, pv)| pk == k && pv == v))
                })
                // `max_by_key` keeps the last maximum; reverse so the first-listed key wins ties.
                .rev()
                .max_by_key(|(conds, _)| conds.len())
                .map_or_else(Vec::new, |(_, list)| vec![list.as_slice()]),
            Self::Multipart(cases) => cases
                .iter()
                .filter(|(when, _)| when.as_ref().is_none_or(|c| c.matches(props)))
                .map(|(_, list)| list.as_slice())
                .collect(),
        }
    }

    /// Every variant referenced by the definition.
    pub fn all_variants(&self) -> impl Iterator<Item = &Variant> {
        let lists: Vec<&Vec<Variant>> = match self {
            Self::Variants(e) => e.iter().map(|(_, l)| l).collect(),
            Self::Multipart(c) => c.iter().map(|(_, l)| l).collect(),
        };
        lists.into_iter().flatten()
    }
}

fn parse_key(key: &str) -> Vec<(String, String)> {
    key.split(',')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn parse_variant_list(value: &Value, warnings: &mut Vec<String>) -> Option<Vec<Variant>> {
    let list: Vec<Variant> = match value {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| parse_variant(v, warnings))
            .collect(),
        other => parse_variant(other, warnings).into_iter().collect(),
    };
    (!list.is_empty()).then_some(list)
}

fn parse_variant(value: &Value, warnings: &mut Vec<String>) -> Option<Variant> {
    let model = ResourceLocation::parse(value.get("model")?.as_str()?);
    let mut rotation = |axis: &str| -> u16 {
        let raw = value.get(axis).and_then(Value::as_i64).unwrap_or(0);
        let normalized = raw.rem_euclid(360);
        if matches!(normalized, 0 | 90 | 180 | 270) {
            u16::try_from(normalized).unwrap_or(0)
        } else {
            warnings.push(format!("{model}: invalid {axis} rotation {raw}, using 0"));
            0
        }
    };
    let x = rotation("x");
    let y = rotation("y");
    let weight = value
        .get("weight")
        .and_then(Value::as_u64)
        .map_or(1, |w| u32::try_from(w).unwrap_or(u32::MAX));
    Some(Variant {
        model,
        x,
        y,
        uvlock: value
            .get("uvlock")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        weight,
    })
}

type Combinator = fn(Vec<Condition>) -> Condition;

fn parse_condition(value: &Value) -> Result<Condition, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| format!("condition {value} is not an object"))?;
    let combinators: [(&str, Combinator); 2] = [("OR", Condition::Or), ("AND", Condition::And)];
    for (key, ctor) in combinators {
        if let Some(inner) = obj.get(key) {
            let items = inner
                .as_array()
                .ok_or_else(|| format!("{key} is not an array"))?;
            return items
                .iter()
                .map(parse_condition)
                .collect::<Result<Vec<_>, _>>()
                .map(ctor);
        }
    }
    let tests = obj
        .iter()
        .map(|(key, v)| {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Bool(_) | Value::Number(_) => v.to_string(),
                _ => return Err(format!("condition value for {key} is not a string")),
            };
            let (negate, body) = text
                .strip_prefix('!')
                .map_or((false, text.as_str()), |rest| (true, rest));
            Ok(PropertyTest {
                key: key.clone(),
                values: body.split('|').map(str::to_owned).collect(),
                negate,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Condition::Properties(tests))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn models(selected: &[&[Variant]]) -> Vec<String> {
        selected
            .iter()
            .map(|l| l[0].model.path.trim_start_matches("block/").to_owned())
            .collect()
    }

    #[test]
    fn variants_match_most_specific_key() {
        let json: Value = serde_json::from_str(
            r#"{"variants": {
                "": {"model": "block/any"},
                "facing=east,half=bottom": {"model": "block/east_bottom", "y": 90, "uvlock": true},
                "facing=east": [{"model": "block/e1", "weight": 3}, {"model": "block/e2"}],
                "facing=bogus": {"nomodel": 1}
            }}"#,
        )
        .unwrap();
        let (def, warnings) = BlockStateDef::parse(&json).unwrap();
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            models(&def.select(&props(&[("half", "bottom"), ("facing", "east")]))),
            ["east_bottom"]
        );
        let east = def.select(&props(&[("facing", "east"), ("half", "top")]));
        assert_eq!(east[0].iter().map(|v| v.weight).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(models(&def.select(&props(&[("facing", "west")]))), ["any"]);
        let eb = def.select(&props(&[("facing", "east"), ("half", "bottom")]))[0];
        assert_eq!((eb[0].y, eb[0].uvlock), (90, true));
    }

    #[test]
    fn multipart_supports_or_and_alternatives_and_negation() {
        let json: Value = serde_json::from_str(
            r#"{"multipart": [
                {"apply": {"model": "block/post"}},
                {"when": {"OR": [{"north": "side|up"}, {"east": "up"}]}, "apply": {"model": "block/n"}},
                {"when": {"AND": [{"north": "none"}, {"east": "none"}]}, "apply": {"model": "block/dot"}},
                {"when": {"west": "!none"}, "apply": {"model": "block/w"}},
                {"when": "garbage", "apply": {"model": "block/x"}}
            ]}"#,
        )
        .unwrap();
        let (def, warnings) = BlockStateDef::parse(&json).unwrap();
        assert_eq!(warnings.len(), 1);
        let p = |n: &str, e: &str, w: &str| props(&[("north", n), ("east", e), ("west", w)]);
        assert_eq!(models(&def.select(&p("up", "none", "none"))), ["post", "n"]);
        assert_eq!(
            models(&def.select(&p("none", "up", "side"))),
            ["post", "n", "w"]
        );
        assert_eq!(
            models(&def.select(&p("none", "none", "none"))),
            ["post", "dot"]
        );
    }
}
