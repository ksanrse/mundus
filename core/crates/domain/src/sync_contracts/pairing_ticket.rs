use serde::{Deserialize, Serialize};

pub const PAIRING_TICKET_VERSION: u8 = 1;

/// Transport-neutral pairing data. This build ships iroh only; the envelope
/// exists so a future transport can be added additively without changing
/// what legacy raw iroh tickets mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingTicket {
    Iroh(String),
}

#[derive(Debug, Deserialize)]
struct Envelope {
    v: u8,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    ticket: Option<String>,
}

/// Parse either a legacy raw iroh ticket or a versioned JSON envelope.
/// An omitted transport in an envelope retains the legacy iroh meaning;
/// any other transport name is rejected — this build is iroh only.
pub fn parse_pairing_ticket(input: &str) -> Result<PairingTicket, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("pairing ticket is empty".to_string());
    }
    if !trimmed.starts_with('{') {
        return Ok(PairingTicket::Iroh(trimmed.to_string()));
    }

    let envelope: Envelope = serde_json::from_str(trimmed)
        .map_err(|error| format!("invalid pairing ticket envelope: {error}"))?;
    if envelope.v != PAIRING_TICKET_VERSION {
        return Err(format!("unsupported pairing ticket version {}", envelope.v));
    }
    let transport = envelope.transport.as_deref().unwrap_or("iroh");
    if transport != "iroh" {
        return Err(format!("unsupported pairing ticket transport: {transport}"));
    }
    envelope
        .ticket
        .filter(|ticket| !ticket.trim().is_empty())
        .map(|ticket| PairingTicket::Iroh(ticket.trim().to_string()))
        .ok_or_else(|| "iroh pairing ticket is missing ticket".to_string())
}

/// Encode the additive envelope used by new callers. Legacy raw iroh tickets
/// remain accepted by `parse_pairing_ticket` and by the existing iroh codec.
pub fn encode_pairing_ticket(ticket: &PairingTicket) -> Result<String, String> {
    #[derive(Serialize)]
    struct IrohEnvelope<'a> {
        v: u8,
        transport: &'static str,
        ticket: &'a str,
    }

    let PairingTicket::Iroh(ticket) = ticket;
    serde_json::to_string(&IrohEnvelope {
        v: PAIRING_TICKET_VERSION,
        transport: "iroh",
        ticket,
    })
    .map_err(|error| format!("failed to encode pairing ticket: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{encode_pairing_ticket, parse_pairing_ticket, PairingTicket};

    #[test]
    fn raw_ticket_is_legacy_iroh() {
        assert_eq!(
            parse_pairing_ticket(" endpoint-legacy ").expect("legacy ticket"),
            PairingTicket::Iroh("endpoint-legacy".to_string())
        );
    }

    #[test]
    fn envelope_dispatches_iroh_and_defaults_missing_transport() {
        for input in [
            r#"{"v":1,"transport":"iroh","ticket":"endpoint-one"}"#,
            r#"{"v":1,"ticket":"endpoint-one"}"#,
        ] {
            assert_eq!(
                parse_pairing_ticket(input).expect("iroh envelope"),
                PairingTicket::Iroh("endpoint-one".to_string())
            );
        }
    }

    #[test]
    fn envelope_round_trip_preserves_the_ticket() {
        let ticket = PairingTicket::Iroh("endpoint-one".to_string());
        let encoded = encode_pairing_ticket(&ticket).expect("encode envelope");
        assert_eq!(
            parse_pairing_ticket(&encoded).expect("decode envelope"),
            ticket
        );
    }

    #[test]
    fn malformed_or_unsupported_envelopes_fail_closed() {
        for input in [
            r#"{"v":2,"transport":"iroh","ticket":"endpoint-one"}"#,
            r#"{"v":1,"transport":"other","ticket":"endpoint-one"}"#,
            r#"{"v":1,"transport":"iroh"}"#,
            "{not-json",
            "",
        ] {
            assert!(parse_pairing_ticket(input).is_err(), "accepted {input}");
        }
    }
}
