use domain::sync_contracts::transport::TransportEvent;
use iroh::Endpoint;
use tokio::sync::mpsc;

use super::connections::{handle_connection, ConnectionParams};
use super::redial::Redial;
use super::transport::IrohTransport;
use super::transport_types::MUNDUS_CORE_SYNC_ALPN;
use super::EndpointAddr;

impl IrohTransport {
    /// Spawns a per-peer dial-loop for `peer_addr`. If an incoming connection
    /// from the same endpoint is already live, the loop waits until that
    /// connection drops before redialing, preventing simultaneous-dial
    /// thrashing in a full mesh.
    pub fn add_peer_addr(&self, peer_addr: EndpointAddr) {
        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let event_tx = self
            .events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|weak| weak.upgrade());
        match (endpoint, event_tx) {
            (Some(endpoint), Some(event_tx)) => {
                self.spawn_dial_loop(endpoint, peer_addr, event_tx);
            }
            _ => {
                let mut extra = self
                    .extra_peer_addrs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                extra.retain(|existing| existing.id != peer_addr.id);
                extra.push(peer_addr);
            }
        }
    }

    pub(super) fn spawn_dial_loop(
        &self,
        endpoint: Endpoint,
        peer_addr: EndpointAddr,
        event_tx: mpsc::UnboundedSender<TransportEvent>,
    ) {
        if peer_addr.id == endpoint.id() {
            return;
        }
        // Explicitly adding a peer lifts any prior suppression (e.g. a peer
        // re-paired after a previous disconnect).
        self.suppressed_endpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&peer_addr.id);

        let peer_id = peer_addr.id;
        // Remember the freshest address for this endpoint and wake a running
        // dial-loop: a refreshed ticket for the same endpoint must not leave
        // it retrying the old address (the peer may have rebound its port).
        let address_changed = {
            let mut addrs = self.peer_addrs.lock().unwrap_or_else(|e| e.into_inner());
            match addrs.insert(peer_id, peer_addr.clone()) {
                Some(previous) => previous != peer_addr,
                None => true,
            }
        };
        if address_changed {
            self.peer_addrs_changed.notify_waiters();
        }
        // If a dial-loop for this endpoint is already running, leave it alone
        // — aborting it would tear down an active outbound connection. The
        // loop reads `peer_addrs` again on every attempt, and the notify above
        // wakes it from a stale-address connect or backoff.
        {
            let tasks = self.dial_tasks.lock().unwrap_or_else(|e| e.into_inner());
            if tasks
                .get(&peer_id)
                .is_some_and(|handle| !handle.is_finished())
            {
                return;
            }
        }
        eprintln!(
            "[iroh] dial-loop: peer={} device={}",
            peer_id, self.config.device_id
        );
        let dial_endpoint = endpoint;
        let dial_event_tx = event_tx;
        let dial_registry = self.registry.clone();
        let dial_connections = self.connections.clone();
        let dial_connection_generation = self.connection_generation.clone();
        let dial_connection_closed = self.connection_closed.clone();
        let dial_suppressed = self.suppressed_endpoints.clone();
        let dial_peer_addrs = self.peer_addrs.clone();
        let dial_peer_addrs_changed = self.peer_addrs_changed.clone();
        let mut dial_stop = self.stop_rx.clone();
        let out_tx = self.out_tx.clone();
        let hello = self.make_hello();

        let handle = tokio::spawn(async move {
            let mut redial = Redial::new();

            loop {
                if *dial_stop.borrow() {
                    return;
                }
                if dial_suppressed
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&peer_id)
                {
                    return;
                }
                let Some(current_addr) = dial_peer_addrs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&peer_id)
                    .cloned()
                else {
                    return;
                };

                // If an incoming connection from this endpoint is already live,
                // do not dial over it — wait until it closes.
                let already_connected = dial_connections
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(&peer_id);
                if already_connected {
                    let notified = dial_connection_closed.notified();
                    if dial_connections
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains_key(&peer_id)
                    {
                        tokio::select! {
                            _ = notified => {}
                            _ = dial_stop.changed() => {
                                if *dial_stop.borrow() { return; }
                            }
                        }
                        continue;
                    }
                }

                eprintln!("[iroh] dial attempt peer={}", peer_id);
                let result = tokio::select! {
                    biased;
                    _ = dial_peer_addrs_changed.notified() => {
                        // A fresher ticket for this endpoint arrived: retry
                        // with the new address instead of waiting out connect.
                        continue;
                    }
                    _ = dial_stop.changed() => {
                        if *dial_stop.borrow() { return; }
                        continue;
                    }
                    result = dial_endpoint.connect(current_addr, MUNDUS_CORE_SYNC_ALPN) => result,
                };
                match result {
                    Err(e) => {
                        let pause = redial.pause(false);
                        eprintln!(
                            "[iroh] connect to peer={} failed: {e}; retry in {pause:?}",
                            peer_id
                        );
                        tokio::select! {
                            _ = tokio::time::sleep(pause) => {}
                            _ = dial_peer_addrs_changed.notified() => {}
                            _ = dial_stop.changed() => {
                                if *dial_stop.borrow() { return; }
                            }
                        }
                    }
                    Ok(conn) => {
                        eprintln!("[iroh] connected to peer={}", conn.remote_id());
                        let out_rx = out_tx.subscribe();
                        let stop_rx = dial_stop.clone();
                        handle_connection(ConnectionParams {
                            conn,
                            is_dialer: true,
                            hello: hello.clone(),
                            out_rx,
                            stop_rx,
                            event_tx: dial_event_tx.clone(),
                            registry: dial_registry.clone(),
                            connections: dial_connections.clone(),
                            connection_generation: dial_connection_generation.clone(),
                            connection_closed: dial_connection_closed.clone(),
                        })
                        .await;

                        if *dial_stop.borrow() {
                            return;
                        }
                        let was_ready = dial_registry.take_readied(&peer_id.to_string());
                        tokio::select! {
                            _ = tokio::time::sleep(redial.pause(was_ready)) => {}
                            _ = dial_peer_addrs_changed.notified() => {}
                            _ = dial_stop.changed() => {
                                if *dial_stop.borrow() { return; }
                            }
                        }
                    }
                }
            }
        });

        let previous = self
            .dial_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(peer_id, handle);
        if let Some(prev) = previous {
            prev.abort();
        }
    }
}
