# UI focus

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`WorkspacePanelOwner` owns panel focus. `FieldLifetime` owns editable-field state in
Settings, shared dialogs, the command palette, Search, Library, and WorkspaceWindow.
Closing a lifetime makes delayed edits inert, retires selection gestures, and
releases native keyboard focus still owned by that form. `FieldKeyboardFocus`
tracks both native acquisition and restored focus; retiring an older form must
preserve a newer field's focus. Cancellation need not cancel an outstanding
clipboard request.

`FieldFocusScope` owns focus memory in Settings, shared dialogs, and eligible
WorkspaceWindow content. When a form regains input, restore its remembered field only
if it is still registered and enabled/editable. Disabled and read-only fields do
not register. An explicit mouse press takes precedence. Scroll owners reveal the
focused field through nested areas; identity is by field name rather than geometry
or control ID.

Restoring focus does not move the caret. `TextFieldSelection` separately owns custom
word/line selection and selection dragging. Fields publish the focused editor’s selection to PRIMARY on release or the next idle
repaint, including when native input consumed the release.
Editor access uses Waylith’s ID for that occurrence of the named field.
Field Tab/Shift+Tab traversal remains unimplemented. Panel navigation belongs to [workspace layout](ui-dynamic-layout-architecture.md),
and terminal focus and key routing to [terminal input](mod-terminal.md).

Waylith suppresses game-key dispatch while a field captures text. The native keyboard
adapter admits workspace bindings and binding capture while retaining native editing
events; workspace dispatch still checks modal ownership before fields draw.
Custom editable styles must not use the native names `textarea` or `textfield`:
Waylith interprets backgroundless multiline controls with those names as read-only.

See [FieldFocusScope](../mod/Source/SlopWorld/UI/Text/FieldFocusScope.cs) and
[focus tests](../mod/Tests/FieldFocusTests.cs) for the local contracts.
