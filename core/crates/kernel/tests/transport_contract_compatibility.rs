use std::sync::Arc;

use kernel::iroh_transport::IrohTransport;
use kernel::relay_transport::RelayTransport;
use kernel::sync_transport::{
    LanSyncMessage, PeerSessionControl, PeerSessionTransport, SyncTransport, SyncTransportHandle,
};

#[test]
fn transport_handle_and_adapters_share_core_contracts() {
    let _: fn(&SyncTransportHandle, LanSyncMessage) -> Result<(), String> =
        SyncTransportHandle::send;
    let _: fn(&SyncTransportHandle) -> Option<Arc<dyn PeerSessionControl>> =
        SyncTransportHandle::peer_control;
    let _: fn(Arc<dyn PeerSessionTransport>, Arc<dyn PeerSessionControl>) -> SyncTransportHandle =
        SyncTransportHandle::session_with_peer_control;

    fn assert_iroh<T: PeerSessionTransport + PeerSessionControl>() {}
    fn assert_transport<T: SyncTransport>() {}
    assert_iroh::<IrohTransport>();
    assert_transport::<RelayTransport>();
}
