use super::super::{sealed, CommandClass, CommandContext, DbError, StoreReadQuery};

fn serialize<T: serde::Serialize>(value: Result<T, String>) -> Result<serde_json::Value, DbError> {
    let value = value.map_err(DbError::Storage)?;
    serde_json::to_value(value).map_err(|error| DbError::Storage(error.to_string()))
}

#[derive(serde::Serialize)]
pub(crate) enum ObjectReadQuery {
    List {
        limit: Option<u32>,
        offset: Option<u64>,
    },
    ListSummaries {
        limit: Option<u32>,
        offset: Option<u64>,
    },
    ListByType {
        type_id: String,
        limit: Option<u32>,
        offset: Option<u64>,
    },
    ListSummariesByType {
        type_id: String,
        limit: Option<u32>,
        offset: Option<u64>,
    },
    ListFiltered(::domain::object_read::ObjectsListParams),
    ListSummariesFiltered(::domain::object_read::ObjectsListParams),
    EstimateDataVolume(::store::data_volume::DataVolumeQuery),
    ListRunningTime(Option<String>),
    GetByIds(Vec<String>),
    Search(String),
    SearchFiltered {
        query: String,
        type_id: Option<String>,
    },
    Get(String),
    WriteSnapshot(String),
}

impl sealed::Sealed for ObjectReadQuery {}

impl StoreReadQuery for ObjectReadQuery {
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
            Self::List { limit, offset } => {
                serialize(capabilities.objects().list_paged(limit, offset))
            }
            Self::ListSummaries { limit, offset } => {
                serialize(capabilities.objects().list_summaries_paged(limit, offset))
            }
            Self::ListByType {
                type_id,
                limit,
                offset,
            } => serialize(
                capabilities
                    .objects()
                    .list_by_type_paged(&type_id, limit, offset),
            ),
            Self::ListRunningTime(source) => {
                serialize(capabilities.objects().list_running_time(source.as_deref()))
            }
            Self::ListSummariesByType {
                type_id,
                limit,
                offset,
            } => serialize(
                capabilities
                    .objects()
                    .list_summaries_by_type_paged(&type_id, limit, offset),
            ),
            Self::ListFiltered(params) => serialize(capabilities.objects().list_filtered(&params)),
            Self::ListSummariesFiltered(params) => {
                serialize(capabilities.objects().list_summaries_filtered(&params))
            }
            Self::EstimateDataVolume(query) => {
                serialize(capabilities.objects().estimate_data_volume(&query))
            }
            Self::GetByIds(ids) => serialize(capabilities.objects().get_by_ids(&ids)),
            Self::Search(query) => serialize(capabilities.objects().search(&query)),
            Self::SearchFiltered { query, type_id } => serialize(
                capabilities
                    .objects()
                    .search_filtered(&query, type_id.as_deref()),
            ),
            Self::Get(id) => serialize(capabilities.objects().get(&id)),
            Self::WriteSnapshot(id) => serialize(capabilities.objects().write_snapshot(&id)),
        }
    }
}
