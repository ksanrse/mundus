//! Zero-dependency interactive terminal menu (`mundus menu` / `mundus ui`).
//!
//! Connects to whichever local target is active (`mundus-server` or desktop
//! `mundus-engine`), presents an arrow-key selectable list of actions and
//! paired peers on TTYs, and falls back to numbered/lettered input otherwise.

mod tty;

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

const MENU_ITEMS: &[(MenuAction, &str)] = &[
    (MenuAction::Status, "Status (local)"),
    (MenuAction::Peers, "Peers"),
    (MenuAction::ShowPairingCode, "Show pairing code"),
    (MenuAction::EnterPairingCode, "Enter pairing code"),
    (MenuAction::RemoteStatus, "Remote node status"),
    (MenuAction::PauseSync, "Pause remote sync"),
    (MenuAction::ResumeSync, "Resume remote sync"),
    (MenuAction::ViewPolicy, "View remote policy"),
    (MenuAction::Quit, "Quit"),
];
const NAV_FOOTER: &str = "↑/↓ or j/k to move • Enter to select • q/Esc to quit";
const PEER_FOOTER: &str = "↑/↓ or j/k to move • Enter to select • Esc/q to cancel";

pub(crate) async fn run(target: &Target) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    let interactive = tty::is_interactive();
    let labels: Vec<String> = MENU_ITEMS.iter().map(|(_, s)| (*s).to_string()).collect();

    loop {
        let peers = extract_peers(&client.get("/v1/sync/peers").await.unwrap_or(Value::Null));
        let Some(action) = select_action(client.target(), &peers, &labels, interactive)? else {
            break;
        };
        if matches!(action, MenuAction::Quit) {
            break;
        }
        if handle_action(&client, action, &peers, interactive).await? && interactive {
            let _ = tty::wait_for_continue();
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn select_action(
    target: &LocalTarget,
    peers: &[PeerEntry],
    labels: &[String],
    interactive: bool,
) -> Result<Option<MenuAction>, String> {
    if interactive {
        let (kind, pid, port) = (target.kind_label(), target.pid(), target.http_port());
        let header = format!(
            "Mundus CLI — connected to {kind} (pid {pid}, port {port})\nPaired peers: {}",
            peers.len()
        );
        let idx = tty::select_item(&header, labels, NAV_FOOTER)
            .map_err(|err| format!("menu input failed: {err}"))?;
        return Ok(Some(idx.map_or(MenuAction::Quit, |i| MENU_ITEMS[i].0)));
    }
    let _ = write!(io::stdout(), "{}", format_menu(target, peers));
    let _ = io::stdout().flush();
    loop {
        let Some(input) = prompt_line("Select action: ")? else {
            return Ok(None);
        };
        if let Some(action) = parse_action(&input) {
            return Ok(Some(action));
        }
        println!("Unknown choice: {input:?}");
    }
}

async fn handle_action(
    client: &ControlClient,
    action: MenuAction,
    peers: &[PeerEntry],
    interactive: bool,
) -> Result<bool, String> {
    match action {
        MenuAction::Status => {
            let h = client.get("/v1/health").await;
            let s = client.get("/v1/sync/snapshot").await;
            print_result(h.and_then(|h| s.map(|s| json!({ "health": h, "sync": s }))));
        }
        MenuAction::Peers => {
            let r = client.get("/v1/sync/peers").await;
            print_result(r.map(|v| crate::peers::peers_summary(&v)));
        }
        MenuAction::ShowPairingCode => {
            print_result(client.post("/v1/sync/pair/show", &json!({})).await);
        }
        MenuAction::EnterPairingCode => {
            let Some(code) = prompt_line("\nPairing code: ")?.filter(|c| !c.is_empty()) else {
                return Ok(false);
            };
            let body = json!({ "pairing_code": code });
            print_result(client.post("/v1/sync/pair/connect", &body).await);
        }
        MenuAction::RemoteStatus
        | MenuAction::PauseSync
        | MenuAction::ResumeSync
        | MenuAction::ViewPolicy => {
            let (path, title) = match action {
                MenuAction::RemoteStatus => ("/v1/node/status", "Remote node status"),
                MenuAction::PauseSync => ("/v1/node/sync/pause", "Pause remote sync"),
                MenuAction::ResumeSync => ("/v1/node/sync/resume", "Resume remote sync"),
                _ => ("/v1/node/policy/get", "View remote policy"),
            };
            if let Some(node) = pick_peer(peers, title, interactive)? {
                let res = client.post_raw(path, &json!({ "node": node })).await;
                print_result(res.map(|(_, v)| v));
            } else if matches!(action, MenuAction::ViewPolicy)
                && peers.is_empty()
                && client.target().is_engine()
            {
                print_result(client.get("/v1/sync/policy/get").await);
            } else {
                return Ok(false);
            }
        }
        MenuAction::Quit => return Ok(false),
    }
    Ok(true)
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
    let (k, pid, port) = (target.kind_label(), target.pid(), target.http_port());
    let mut out =
        format!("\nMundus CLI — connected to {k} (pid {pid}, port {port})\nPaired peers:\n");
    if peers.is_empty() {
        out.push_str("  (none)\n");
    } else {
        for (i, p) in peers.iter().enumerate() {
            let (n, id) = (&p.device_name, &p.device_id);
            out.push_str(&format!("  [{}] {n} ({id})\n", i + 1));
        }
    }
    out.push_str(
        "Actions:\n  [s] Status  [p] Peers  [c] Show code  [e] Enter code\n  \
         [r] Remote status  [u] Pause sync  [m] Resume sync  [y] View policy  [q] Quit\n",
    );
    out
}

pub(crate) fn extract_peers(data: &Value) -> Vec<PeerEntry> {
    let parse = |p: &Value| {
        let device_id = p.get("device_id")?.as_str()?.into();
        let name = p.get("device_name").and_then(Value::as_str);
        Some(PeerEntry {
            device_id,
            device_name: name.unwrap_or("unnamed").into(),
        })
    };
    let items = data.as_array().map(Vec::as_slice).unwrap_or_default();
    items.iter().filter_map(parse).collect()
}

fn pick_peer(peers: &[PeerEntry], title: &str, tty_on: bool) -> Result<Option<String>, String> {
    if tty_on && !peers.is_empty() {
        let labels: Vec<String> = peers
            .iter()
            .map(|p| format!("{} ({})", p.device_name, p.device_id))
            .collect();
        let hdr = format!("{title} — select peer");
        let idx = tty::select_item(&hdr, &labels, PEER_FOOTER)
            .map_err(|e| format!("peer picker failed: {e}"))?;
        return Ok(idx.map(|i| peers[i].device_id.clone()));
    }
    let prompt = match peers.is_empty() {
        true => "\nPeer device_id (blank to cancel/local): ",
        false => "\nPeer number or device_id (blank to cancel/local): ",
    };
    Ok(prompt_line(prompt)?.and_then(|raw| resolve_peer_choice(&raw, peers)))
}

fn prompt_line(prompt: &str) -> Result<Option<String>, String> {
    let _ = write!(io::stdout(), "{prompt}").and_then(|()| io::stdout().flush());
    let mut line = String::new();
    let n = io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| format!("stdin: {e}"))?;
    Ok((n > 0).then(|| line.trim().to_string()))
}

fn print_result(result: Result<Value, String>) {
    println!();
    match result {
        Ok(v) => {
            let text = serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string());
            println!("{}", engine_base::observability::redact_text(&text));
        }
        Err(e) => println!("Error: {}", engine_base::observability::redact_text(&e)),
    }
}

#[cfg(test)]
mod tests;
