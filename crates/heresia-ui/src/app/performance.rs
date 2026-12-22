//! Workbench telemetry model and unit-aware display formatting.
use super::*;
use heresia_core::performance as api;

#[derive(Default)]
pub(crate) struct State {
    pub model: api::Performance,
}
impl State {
    pub(crate) fn refresh(&mut self, snapshot: &Snapshot) {
        self.model.update(snapshot);
    }
}

pub(crate) fn metric_text(metric: &api::Metric, unit: api::ByteUnit) -> String {
    let value = metric.unit.format(metric.value, unit);
    if metric.unit == api::Unit::Bytes && metric.maximum.is_some() {
        format!("{} / {}", value, metric.unit.format(metric.maximum, unit))
    } else {
        value
    }
}
