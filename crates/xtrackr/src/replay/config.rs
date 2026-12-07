//! The sweep file: every loss parameter with its value, its source, and optional sweep values.
use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SweepConfig {
    pub purchase_unit: PurchaseUnit,
    pub ts_unit: TimestampUnit,
    /// Attribution windows in days; null means unbounded.
    pub windows_days: Vec<Option<u32>>,
    pub seeds: Vec<u64>,
    pub arms: Vec<Arm>,
    pub parameters: BTreeMap<String, Parameter>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Parameter {
    pub value: f64,
    /// Citation for the value. The checked-in file marks unsourced values as placeholders.
    pub source: String,
    /// When present, the grid uses these values instead of `value`.
    #[serde(default)]
    pub sweep: Vec<f64>,
    #[serde(rename = "low")]
    _low: Option<f64>,
    #[serde(rename = "high")]
    _high: Option<f64>,
    #[serde(rename = "kind")]
    _kind: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum PurchaseUnit {
    /// Every OTTO order event (one ordered article) is a purchase.
    Item,
    /// All order events of a session with one timestamp form one purchase.
    Order,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum TimestampUnit {
    Ms,
    S,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Arm {
    Pixel,
    Conventional,
    Fpta,
    FptaNoRetro,
}

impl Arm {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Conventional => "conventional",
            Self::Fpta => "fpta",
            Self::FptaNoRetro => "fpta_no_retro",
        }
    }

    /// Server-set cookie, link parameter, and identity resolution.
    pub fn fpta(self) -> bool {
        matches!(self, Self::Fpta | Self::FptaNoRetro)
    }
}

#[derive(Clone, Copy)]
enum Range {
    Probability,
    Positive,
    Count,
}

macro_rules! losses {
    ($($name:ident: $range:ident),* $(,)?) => {
        /// One grid cell. Counts are whole numbers stored as f64.
        #[derive(Clone, Debug)]
        pub(super) struct Losses { $(pub $name: f64,)* }

        const PARAMETERS: &[(&str, Range)] = &[$((stringify!($name), Range::$range),)*];

        impl Losses {
            fn from_cell(cell: &BTreeMap<String, f64>) -> Self {
                Self { $($name: cell[stringify!($name)],)* }
            }
        }
    };
}

losses! {
    visit_gap_minutes: Positive,
    p_safari: Probability,
    safari_script_storage_days: Positive,
    server_cookie_days: Positive,
    safari_server_cookie_days: Positive,
    p_refuse_consent: Probability,
    p_explicit_refusal_given_no_grant: Probability,
    p_adblock: Probability,
    p_adblock_blocks_first_party: Probability,
    p_inapp: Probability,
    p_inapp_link_carry: Probability,
    p_login: Probability,
    p_cross_device: Probability,
    p_checkout_domain: Probability,
    p_checkout_link_carry: Probability,
    p_checkout_email: Probability,
    p_checkout_phone: Probability,
    webhook_retries: Count,
    max_group_size: Count,
    p_shared_device: Probability,
    p_shared_email: Probability,
    p_shared_phone: Probability,
    p_reassigned_phone: Probability,
    p_forwarded_link: Probability,
}

pub(super) struct Cell {
    pub values: BTreeMap<String, f64>,
    pub losses: Losses,
}

impl SweepConfig {
    pub fn parse(json: &str) -> Result<Self> {
        let mut config: Self = serde_json::from_str(json).context("parse replay config")?;
        ensure!(!config.seeds.is_empty(), "seeds must not be empty");
        ensure!(!config.arms.is_empty(), "arms must not be empty");
        ensure!(
            !config.windows_days.is_empty(),
            "windows_days must not be empty"
        );
        ensure!(
            config.windows_days.iter().all(|days| *days != Some(0)),
            "a window must be at least one day"
        );
        config
            .parameters
            .entry("p_explicit_refusal_given_no_grant".into())
            .or_insert(Parameter {
                value: 1.0,
                source: "Legacy binary consent gate".into(),
                sweep: Vec::new(),
                _low: None,
                _high: None,
                _kind: None,
            });
        for name in config.parameters.keys() {
            ensure!(
                PARAMETERS.iter().any(|(known, _)| known == name),
                "unknown parameter {name}"
            );
        }
        for (name, range) in PARAMETERS {
            let parameter = config
                .parameters
                .get(*name)
                .with_context(|| format!("missing parameter {name}"))?;
            ensure!(!parameter.source.trim().is_empty(), "{name} needs a source");
            for &value in std::iter::once(&parameter.value).chain(&parameter.sweep) {
                let valid = value.is_finite()
                    && match range {
                        Range::Probability => (0.0..=1.0).contains(&value),
                        Range::Positive => value > 0.0,
                        Range::Count => value >= 0.0 && value.fract() == 0.0 && value <= 1e6,
                    };
                if !valid || (*name == "max_group_size" && value < 1.0) {
                    bail!("{name} = {value} is out of range");
                }
            }
        }
        Ok(config)
    }

    /// Cartesian product over swept parameters, the others fixed at their value.
    pub fn cells(&self) -> Vec<Cell> {
        let mut cells = vec![BTreeMap::new()];
        for (name, parameter) in &self.parameters {
            let values = if parameter.sweep.is_empty() {
                std::slice::from_ref(&parameter.value)
            } else {
                parameter.sweep.as_slice()
            };
            cells = cells
                .into_iter()
                .flat_map(|cell| {
                    values.iter().map(move |&value| {
                        let mut cell = cell.clone();
                        cell.insert(name.clone(), value);
                        cell
                    })
                })
                .collect();
        }
        cells
            .into_iter()
            .map(|values| Cell {
                losses: Losses::from_cell(&values),
                values,
            })
            .collect()
    }

    pub fn central(&self) -> Cell {
        let values = self
            .parameters
            .iter()
            .map(|(name, p)| (name.clone(), p.value))
            .collect();
        Cell {
            losses: Losses::from_cell(&values),
            values,
        }
    }

    pub fn one_at_a_time(&self) -> Vec<Cell> {
        let mut cells = vec![self.central()];
        for name in self.swept() {
            let sweep = &self.parameters[name].sweep;
            if let (Some(low), Some(high)) = (
                sweep.iter().copied().reduce(f64::min),
                sweep.iter().copied().reduce(f64::max),
            ) {
                for value in [low, high] {
                    let mut cell = self.central();
                    cell.values.insert(name.to_owned(), value);
                    cell.losses = Losses::from_cell(&cell.values);
                    cells.push(cell);
                }
            }
        }
        cells
    }

    pub fn swept(&self) -> Vec<&str> {
        self.parameters
            .iter()
            .filter(|(_, parameter)| !parameter.sweep.is_empty())
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Every parameter at a neutral value: no loss, no collision, groups of one.
    pub fn losses() -> Losses {
        let mut cell: BTreeMap<String, f64> = PARAMETERS
            .iter()
            .map(|&(name, range)| {
                let value = match range {
                    Range::Probability => 0.0,
                    Range::Positive => 400.0,
                    Range::Count => 1.0,
                };
                (name.to_owned(), value)
            })
            .collect();
        cell.insert("visit_gap_minutes".into(), 30.0);
        cell.insert("p_inapp_link_carry".into(), 1.0);
        cell.insert("p_checkout_link_carry".into(), 1.0);
        cell.insert("p_checkout_email".into(), 1.0);
        Losses::from_cell(&cell)
    }

    #[test]
    fn one_at_a_time_keeps_unswept_factors_at_central_values() -> Result<()> {
        let mut json: serde_json::Value =
            serde_json::from_str(include_str!("../../../../eval/replay.json"))?;
        let entry = &mut json["parameters"]["p_safari"];
        entry["low"] = 0.1.into();
        entry["high"] = 0.4.into();
        entry["kind"] = "proxy".into();
        entry["sweep"] = serde_json::json!([0.4, 0.1]);
        let config = SweepConfig::parse(&json.to_string())?;
        let cells = config.one_at_a_time();
        assert_eq!(cells.len(), 5);
        assert_eq!(
            cells
                .iter()
                .map(|cell| cell.losses.p_safari)
                .collect::<Vec<_>>(),
            [0.25, 0.1, 0.4, 0.25, 0.25]
        );
        assert_eq!(
            cells[1].losses.p_shared_device,
            cells[0].losses.p_shared_device
        );
        assert_eq!(
            cells[2].losses.p_shared_device,
            cells[0].losses.p_shared_device
        );
        Ok(())
    }

    #[test]
    fn checked_in_config_parses_and_expands_the_grid() -> Result<()> {
        let config = SweepConfig::parse(include_str!("../../../../eval/replay.json"))?;
        let cells = config.cells();
        let expected: usize = config
            .parameters
            .values()
            .map(|parameter| parameter.sweep.len().max(1))
            .product();
        assert_eq!(cells.len(), expected);
        assert!(
            cells
                .iter()
                .all(|cell| cell.values.len() == PARAMETERS.len())
        );
        let missing = include_str!("../../../../eval/replay.json").replace("p_safari", "p_unknown");
        assert!(SweepConfig::parse(&missing).is_err());
        Ok(())
    }
}
