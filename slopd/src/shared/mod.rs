// Protocol bindings generated from shared/protocol.yaml, plus handwritten serialization helpers.
pub(crate) mod application_paths;
pub(crate) mod briefing;
pub(crate) mod protocol;
mod serde;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the daemon compresses, slopctl never uses sockets; shared tests cover both halves"
    )
)]
pub(crate) mod socket_deflate;

#[expect(
    dead_code,
    reason = "the protobuf schema includes types used by other consumers"
)]
pub(crate) mod wire {
    include!(concat!(env!("OUT_DIR"), "/slopworld.rs"));
}
pub(crate) mod http_wire;
pub(crate) mod secret_toml;
