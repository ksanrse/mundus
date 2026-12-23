use serde::{Deserialize, Serialize};

pub const PAIRING_TICKET_VERSION: u8 = 1;

/// Transport-neutral pairing data. The concrete transport validates its own
/// key and address formats after this envelope has been dispatched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingTicket {
    Iroh(String),
    Tailcat { key: String, endpoints: Vec<String> },
}

impl PairingTicket {
    pub fn transport(&self) -> &'static str {
        match self {
            Self::Iroh(_) => "iroh",
            Self::Tailcat { .. } => "tailcat",
        }
    }
}

#[derive(Debug, Deserialize)]
struct Envelope {
    v: u8,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    endpoints: Option<Vec<String>>,
}

/// Parse either a legacy raw iroh ticket or a versioned JSON envelope.
/// An omitted transport in an envelope retains the legacy iroh meaning.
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
    match transport {
        "iroh" => envelope
            .ticket
            .filter(|ticket| !ticket.trim().is_empty())
            .map(|ticket| PairingTicket::Iroh(ticket.trim().to_string()))
            .ok_or_else(|| "iroh pairing ticket is missing ticket".to_string()),
        "tailcat" => {
            let key = envelope
                .key
                .filter(|key| !key.trim().is_empty())
                .ok_or_else(|| "tailcat pairing ticket is missing key".to_string())?;
            let endpoints = envelope
                .endpoints
                .ok_or_else(|| "tailcat pairing ticket is missing endpoints".to_string())?;
            Ok(PairingTicket::Tailcat {
                key: key.trim().to_string(),
                endpoints,
            })
        }
        other => Err(format!("unsupported pairing ticket transport: {other}")),
    }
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
    #[derive(Serialize)]
    struct TailcatEnvelope<'a> {
        v: u8,
        transport: &'static str,
        key: &'a str,
        endpoints: &'a [String],
    }

    match ticket {
        PairingTicket::Iroh(ticket) => serde_json::to_string(&IrohEnvelope {
            v: PAIRING_TICKET_VERSION,
            transport: "iroh",
            ticket,
        }),
        PairingTicket::Tailcat { key, endpoints } => serde_json::to_string(&TailcatEnvelope {
            v: PAIRING_TICKET_VERSION,
            transport: "tailcat",
            key,
            endpoints,
        }),
    }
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
    fn envelope_dispatches_tailcat_without_iroh_validation() {
        let input =
            r#"{"v":1,"transport":"tailcat","key":"peer-key","endpoints":["127.0.0.1:4242"]}"#;
        assert_eq!(
            parse_pairing_ticket(input).expect("tailcat envelope"),
            PairingTicket::Tailcat {
                key: "peer-key".to_string(),
                endpoints: vec!["127.0.0.1:4242".to_string()],
            }
        );
    }

    #[test]
    fn envelope_round_trip_preserves_transport_data() {
        for ticket in [
            PairingTicket::Iroh("endpoint-one".to_string()),
            PairingTicket::Tailcat {
                key: "peer-key".to_string(),
                endpoints: vec!["127.0.0.1:4242".to_string()],
            },
        ] {
            let encoded = encode_pairing_ticket(&ticket).expect("encode envelope");
            assert_eq!(
                parse_pairing_ticket(&encoded).expect("decode envelope"),
                ticket
            );
        }
    }

    #[test]
    fn malformed_or_unsupported_envelopes_fail_closed() {
        for input in [
            r#"{"v":2,"transport":"iroh","ticket":"endpoint-one"}"#,
            r#"{"v":1,"transport":"unknown","ticket":"endpoint-one"}"#,
            r#"{"v":1,"transport":"iroh"}"#,
            r#"{"v":1,"transport":"tailcat","key":"peer-key"}"#,
            "{not-json",
        ] {
            assert!(parse_pairing_ticket(input).is_err(), "accepted {input}");
        }
    }
}
