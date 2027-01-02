use super::MetricReadCapabilities;
use domain::metrics::{MetricQueryParams, MetricSeriesSummary, SourceDevice};
use serde_json::Value;

impl MetricReadCapabilities<'_> {
    pub fn query(&self, params: &MetricQueryParams) -> Result<Value, String> {
        crate::metrics::query_metrics(self.connection, params)
    }

    pub fn series(
        &self,
        source: Option<&str>,
        device_id: Option<&str>,
    ) -> Result<Vec<MetricSeriesSummary>, String> {
        crate::metrics::list_series(self.connection, source, device_id)
    }

    pub fn devices(&self, source: Option<&str>) -> Result<Vec<SourceDevice>, String> {
        crate::metrics::list_source_devices(self.connection, source)
    }
}
