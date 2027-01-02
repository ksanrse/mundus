use super::super::{sealed, CommandClass, CommandContext, DbError, StoreReadQuery};

fn serialize<T: serde::Serialize>(value: Result<T, String>) -> Result<serde_json::Value, DbError> {
    let value = value.map_err(DbError::Storage)?;
    serde_json::to_value(value).map_err(|error| DbError::Storage(error.to_string()))
}

#[derive(serde::Serialize)]
pub(crate) enum MetricReadQuery {
    Query(::domain::metrics::MetricQueryParams),
    Series {
        source: Option<String>,
        device_id: Option<String>,
    },
    Devices {
        source: Option<String>,
    },
}

impl sealed::Sealed for MetricReadQuery {}

impl StoreReadQuery for MetricReadQuery {
    type Output = serde_json::Value;

    fn class(&self) -> CommandClass {
        CommandClass::Interactive
    }

    fn weight(&self) -> usize {
        super::serialized_weight(self)
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_engine()?;
        match self {
            Self::Query(params) => serialize(capabilities.metrics().query(&params)),
            Self::Series { source, device_id } => serialize(
                capabilities
                    .metrics()
                    .series(source.as_deref(), device_id.as_deref()),
            ),
            Self::Devices { source } => {
                serialize(capabilities.metrics().devices(source.as_deref()))
            }
        }
    }
}
