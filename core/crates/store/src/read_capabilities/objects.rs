use super::ObjectReadCapabilities;
use crate::data_volume::{DataVolumeEstimate, DataVolumeQuery};
use domain::object_read::{ObjectsListParams, SearchResult};
use domain::object_write::ObjectWriteSnapshot;
use domain::types::{MundusCoreObject, MundusCoreObjectSummary};

impl ObjectReadCapabilities<'_> {
    pub fn list_paged(
        &self,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::list_objects_paged(self.connection, limit, offset)
    }

    pub fn list_summaries_paged(
        &self,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<MundusCoreObjectSummary>, String> {
        crate::objects::list_object_summaries_paged(self.connection, limit, offset)
    }

    pub fn list_by_type_paged(
        &self,
        type_id: &str,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::list_objects_by_type_paged(self.connection, type_id, limit, offset)
    }

    pub fn list_summaries_by_type_paged(
        &self,
        type_id: &str,
        limit: Option<u32>,
        offset: Option<u64>,
    ) -> Result<Vec<MundusCoreObjectSummary>, String> {
        crate::objects::list_object_summaries_by_type_paged(self.connection, type_id, limit, offset)
    }

    pub fn list_filtered(
        &self,
        params: &ObjectsListParams,
    ) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::list_objects_filtered(self.connection, params)
    }

    pub fn list_summaries_filtered(
        &self,
        params: &ObjectsListParams,
    ) -> Result<Vec<MundusCoreObjectSummary>, String> {
        crate::objects::list_object_summaries_filtered(self.connection, params)
    }

    pub fn list(&self) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::list_objects(self.connection)
    }

    pub fn list_summaries(&self) -> Result<Vec<MundusCoreObjectSummary>, String> {
        crate::objects::list_object_summaries(self.connection)
    }

    pub fn list_by_type(&self, type_id: &str) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::list_objects_by_type(self.connection, type_id)
    }

    pub fn list_summaries_by_type(
        &self,
        type_id: &str,
    ) -> Result<Vec<MundusCoreObjectSummary>, String> {
        crate::objects::list_object_summaries_by_type(self.connection, type_id)
    }

    pub fn estimate_data_volume(
        &self,
        query: &DataVolumeQuery,
    ) -> Result<Vec<DataVolumeEstimate>, String> {
        let session = crate::data_volume::SqliteDataVolumeReadSession::new(self.connection);
        session.estimate_data_volume(query)
    }

    pub fn list_running_time(&self, source: Option<&str>) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::list_running_time_entries(self.connection, source)
    }

    pub fn get_by_ids(&self, ids: &[String]) -> Result<Vec<MundusCoreObject>, String> {
        crate::objects::get_objects_by_ids(self.connection, ids)
    }

    pub fn search(&self, query: &str) -> Result<Vec<SearchResult>, String> {
        crate::objects::search_objects(self.connection, query)
    }

    pub fn search_filtered(
        &self,
        query: &str,
        type_id: Option<&str>,
    ) -> Result<Vec<SearchResult>, String> {
        crate::objects::search_objects_filtered(self.connection, query, type_id)
    }

    pub fn get(&self, id: &str) -> Result<Option<MundusCoreObject>, String> {
        crate::objects::get_object(self.connection, id)
    }

    pub fn write_snapshot(&self, id: &str) -> Result<ObjectWriteSnapshot, String> {
        crate::object_write::read_object_write_snapshot(self.connection, id)
    }
}
