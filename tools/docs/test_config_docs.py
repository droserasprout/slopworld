"""Keep the settings-file reference check strict about missing, unknown and unlisted keys."""

from tools.docs.config_docs import gaps

SOURCE = """
pub struct Daemon {
    pub bind: String,
    #[serde(default)]
    pub items: BTreeMap<String, Item>,
    pub alerts: Alerts,
}
pub struct Item {
    pub poll: bool,
}
pub struct Alerts {
    pub done: Channels,
    pub failed: Channels,
}
pub struct Channels {
    pub os: bool,
}
pub struct Defaults {
    pub agent: String,
}
"""

PAGE = """
## `[daemon]`

| Key | Description |
| --- | --- |
| `bind` | Listener. |
| `items.<key>.poll` | Poll. |
| `alerts.<event>.os` | Events are `done` and `failed`. |

## `[defaults]`

| Key | Description |
| --- | --- |
| `agent` | Agent. |
"""


def test_complete_page_has_no_gaps() -> None:
    assert gaps(SOURCE, PAGE) == []


def test_missing_key_fails() -> None:
    assert gaps(SOURCE, PAGE.replace('| `bind` | Listener. |\n', '')) == ['[daemon]: missing `bind`']


def test_key_without_a_field_fails() -> None:
    page = PAGE.replace('| `agent` | Agent. |', '| `agent` | Agent. |\n| `shell` | Shell. |')
    assert gaps(SOURCE, page) == ['[defaults]: unknown `shell`']


def test_placeholder_must_list_each_field_name() -> None:
    page = PAGE.replace('`done` and `failed`', '`done`')
    assert gaps(SOURCE, page) == ['[daemon]: `alerts.failed.os` does not list `failed`']
