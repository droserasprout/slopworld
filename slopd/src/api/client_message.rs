use super::types::*;
use crate::shared::wire;
use prost::Message;
pub(super) fn decode(bytes: &[u8]) -> anyhow::Result<ClientMsg> {
    use wire::client_message::Payload as P;
    let message = wire::ClientMessage::decode(bytes)?;
    fn convert<T: serde::de::DeserializeOwned>(value: impl serde::Serialize) -> anyhow::Result<T> {
        Ok(serde_json::from_value(serde_json::to_value(value)?)?)
    }
    Ok(
        match message
            .payload
            .ok_or_else(|| anyhow::anyhow!("missing command"))?
        {
            P::Redraw(v) => ClientMsg::Redraw {
                cols: v.cols.map(u16::try_from).transpose()?,
                rows: v.rows.map(u16::try_from).transpose()?,
            },
            P::Sub(v) => ClientMsg::Sub {
                name: v.name.ok_or_else(|| anyhow::anyhow!("missing name"))?,
                row_delta: v.row_delta.unwrap_or(false),
            },
            P::Unsub(v) => ClientMsg::Unsub {
                name: v.name.ok_or_else(|| anyhow::anyhow!("missing name"))?,
            },
            P::Keys(v) => ClientMsg::Keys(convert(v)?),
            P::Resize(v) => ClientMsg::Resize(convert(v)?),
            P::Scroll(v) => ClientMsg::Scroll(convert(v)?),
            P::Mouse(v) => ClientMsg::Mouse(convert(v)?),
            // Move image payloads directly; a JSON projection expands every byte into a value.
            P::Paste(v) => ClientMsg::Paste(PasteReq {
                name: v.name.ok_or_else(|| anyhow::anyhow!("missing name"))?,
                text: v.text.unwrap_or_default(),
                trace_id: v.trace_id.unwrap_or_default(),
                run_id: v.run_id,
                image_data: v.image_data,
            }),
            P::PastePrompt(v) => ClientMsg::PastePrompt(convert(v)?),
            P::Audio(v) => ClientMsg::Audio(v.into()),
            P::Focus(v) => ClientMsg::Focus {
                focused: v.focused,
                can_notify: v.can_notify,
            },
            P::Dismiss(v) => ClientMsg::Dismiss {
                ids: v.ids,
                session: v.session,
            },
            P::Ack(v) => ClientMsg::Ack {
                messages: v.messages,
            },
            P::TerminalColors(v) => {
                let color = |packed: u32| {
                    let [0, r, g, b] = packed.to_be_bytes() else {
                        anyhow::bail!("not a 24-bit color");
                    };
                    Ok([r, g, b])
                };
                ClientMsg::TerminalColors(crate::tmux::TerminalColors {
                    foreground: color(v.foreground)?,
                    background: color(v.background)?,
                })
            }
            P::Watch(v) => ClientMsg::Watch {
                directories: v.directories,
                files: v.files,
                checkouts: v.checkouts,
            },
        },
    )
}

#[cfg(test)]
#[path = "client_message_tests.rs"]
mod tests;
