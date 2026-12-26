//! Zero-dependency interactive terminal menu (`mundus menu` / `mundus ui`).
//!
//! Connects to whichever local target is active (`mundus-server` or desktop
//! `mundus-engine`), lists paired peers with numbered choices, and lets the
//! operator run common status, pairing, sync, and policy actions interactively.

use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::client::ControlClient;
use crate::commands::discover;
use crate::config::Target;
use crate::engine_client::LocalTarget;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PeerEntry {
    pub(crate) device_id: String,
    pub(crate) device_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Status,
    Peers,
    ShowPairingCode,
    EnterPairingCode,
    RemoteStatus,
    PauseSync,
    ResumeSync,
    ViewPolicy,
    Quit,
}

pub(crate) async fn run(target: &Target) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = io::stdout();

    loop {
        let peers = fetch_peers(&client).await;
        let _ = write!(stdout, "{}", format_menu(client.target(), &peers));
        let _ = stdout.flush();

        let Some(input) = prompt_line(&mut reader, &mut stdout, "Select action: ")? else {
            break;
        };
        let Some(action) = parse_action(&input) else {
            println!("Unknown choice: {input:?}");
            continue;
        };
        if matches!(action, MenuAction::Quit) {
            break;
        }
        handle_action(&client, action, &peers, &mut reader, &mut stdout).await?;
    }
    Ok(ExitCode::SUCCESS)
}

async fn handle_action(
    client: &ControlClient,
    action: MenuAction,
    peers: &[PeerEntry],
    reader: &mut impl BufRead,
    stdout: &mut impl Write,
) -> Result<(), String> {
    match action {
        MenuAction::Status => {
            let health = client.get("/v1/health").await;
            let snapshot = client.get("/v1/sync/snapshot").await;
            print_result(health.and_then(|h| snapshot.map(|s| json!({ "health": h, "sync": s }))));
        }
        MenuAction::Peers => {
            print_result(
                client
                    .get("/v1/sync/peers")
                    .await
                    .map(|v| crate::peers::peers_summary(&v)),
            );
        }
        MenuAction::ShowPairingCode => {
            print_result(client.post("/v1/sync/pair/show", &json!({})).await);
        }
        MenuAction::EnterPairingCode => {
            if let Some(code) = prompt_line(reader, stdout, "Pairing code: ")? {
                if !code.is_empty() {
                    print_result(
                        client
                            .post("/v1/sync/pair/connect", &json!({ "pairing_code": code }))
                            .await,
                    );
                }
            }
        }
        MenuAction::RemoteStatus => {
            run_node_action(client, "/v1/node/status", peers, reader, stdout).await?;
        }
        MenuAction::PauseSync => {
            run_node_action(client, "/v1/node/sync/pause", peers, reader, stdout).await?;
        }
        MenuAction::ResumeSync => {
            run_node_action(client, "/v1/node/sync/resume", peers, reader, stdout).await?;
        }
        MenuAction::ViewPolicy => {
            if let Some(node) = pick_peer(reader, stdout, peers)? {
                let res = client
                    .post_raw("/v1/node/policy/get", &json!({ "node": node }))
                    .await;
                print_result(res.map(|(_, v)| v));
            } else if client.target().is_engine() {
                print_result(client.get("/v1/sync/policy/get").await);
            }
        }
        MenuAction::Quit => {}
    }
    Ok(())
}

async fn run_node_action(
    client: &ControlClient,
    path: &str,
    peers: &[PeerEntry],
    reader: &mut impl BufRead,
    stdout: &mut impl Write,
) -> Result<(), String> {
    if let Some(node) = pick_peer(reader, stdout, peers)? {
        let res = client.post_raw(path, &json!({ "node": node })).await;
        print_result(res.map(|(_, v)| v));
    }
    Ok(())
}

pub(crate) fn parse_action(input: &str) -> Option<MenuAction> {
    match input.trim().to_ascii_lowercase().as_str() {
        "s" | "1" => Some(MenuAction::Status),
        "p" | "2" => Some(MenuAction::Peers),
        "c" | "3" => Some(MenuAction::ShowPairingCode),
        "e" | "4" => Some(MenuAction::EnterPairingCode),
        "r" | "5" => Some(MenuAction::RemoteStatus),
        "u" | "6" => Some(MenuAction::PauseSync),
        "m" | "7" => Some(MenuAction::ResumeSync),
        "y" | "8" => Some(MenuAction::ViewPolicy),
        "q" | "quit" | "exit" => Some(MenuAction::Quit),
        _ => None,
    }
}

pub(crate) fn resolve_peer_choice(input: &str, peers: &[PeerEntry]) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(index) = trimmed.parse::<usize>() {
        if (1..=peers.len()).contains(&index) {
            return Some(peers[index - 1].device_id.clone());
        }
    }
    Some(trimmed.to_string())
}

pub(crate) fn format_menu(target: &LocalTarget, peers: &[PeerEntry]) -> String {
    let mut out = format!(
        "\nMundus CLI — connected to {} (pid {}, port {})\nPaired peers:\n",
        target.kind_label(),
        target.pid(),
        target.http_port()
    );
    if peers.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for (idx, peer) in peers.iter().enumerate() {
            out.push_str(&format!(
                "  [{}] {} ({})\n",
                idx + 1,
                peer.device_name,
                peer.device_id
            ));
        }
    }
    out.push_str(
        "Actions:\n  [s] Status  [p] Peers  [c] Show code  [e] Enter code\n  \
         [r] Remote status  [u] Pause sync  [m] Resume sync  [y] View policy  [q] Quit\n",
    );
    out
}

pub(crate) fn extract_peers(data: &Value) -> Vec<PeerEntry> {
    data.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|p| {
                    let id = p.get("device_id").and_then(Value::as_str)?.to_string();
                    let name = p
                        .get("device_name")
                        .and_then(Value::as_str)
                        .unwrap_or("unnamed")
                        .to_string();
                    Some(PeerEntry {
                        device_id: id,
                        device_name: name,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn fetch_peers(client: &ControlClient) -> Vec<PeerEntry> {
    client
        .get("/v1/sync/peers")
        .await
        .map(|v| extract_peers(&v))
        .unwrap_or_default()
}

fn pick_peer(
    reader: &mut impl BufRead,
    stdout: &mut impl Write,
    peers: &[PeerEntry],
) -> Result<Option<String>, String> {
    let prompt = if peers.is_empty() {
        "Peer device_id (blank to cancel/local): "
    } else {
        "Peer number or device_id (blank to cancel/local): "
    };
    Ok(prompt_line(reader, stdout, prompt)?.and_then(|raw| resolve_peer_choice(&raw, peers)))
}

fn prompt_line(
    reader: &mut impl BufRead,
    stdout: &mut impl Write,
    prompt: &str,
) -> Result<Option<String>, String> {
    let _ = write!(stdout, "{prompt}");
    let _ = stdout.flush();
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|err| format!("failed to read stdin: {err}"))?;
    Ok((n > 0).then(|| line.trim().to_string()))
}

fn print_result(result: Result<Value, String>) {
    match result {
        Ok(value) => {
            let printed =
                serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
            println!("{}", engine_base::observability::redact_text(&printed));
        }
        Err(err) => println!("Error: {}", engine_base::observability::redact_text(&err)),
    }
}

#[cfg(test)]
mod tests;
