# Compatibility policy

SlopWorld contracts support only their current format. Do not add migrations, fallbacks for
old formats, or checks for retired storage locations. When a contract changes, update every
participant and the note that describes it in the same change. Each store validates its own
schema and recovers its own interrupted transactions.

[Wire protocol](protocol-wire.md) owns wire decisions, [configuration
stores](daemon-config-stores.md) and the focused catalog notes own persistence decisions,
and the [API reference](../docs/src/reference/api.md) owns what public routes guarantee.
