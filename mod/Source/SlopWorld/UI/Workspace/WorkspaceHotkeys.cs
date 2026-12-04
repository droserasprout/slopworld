using UnityEngine;
using Verse;

namespace SlopWorld
{
    // GameComponentOnGUI handles the map help shortcut and Alt+number shortcuts.
    // Patch_WorkspaceShortcuts dispatches workspace shortcuts before components and widgets run.
    public class WorkspaceHotkeys : GameComponent
    {
        public WorkspaceHotkeys(Game game) { }

        public override void GameComponentOnGUI()
        {
            // Components run before the window stack. If a workspace window exists, let it handle number keys.
            // Otherwise, handle Alt+number for map selection.
            if (Find.WindowStack?.WindowOfType<WorkspaceWindow>() != null)
            {
                if (ShortcutHelpView.HandleContentKey(Event.current))
                    return;
                return;
            }
            if (ShortcutHelpView.HandleBackgroundKey(Event.current))
                return;

            if (
                Event.current.type != EventType.KeyDown
                || !Event.current.alt
                || Event.current.shift
            )
                return;
            int slot = SlotKey(Event.current);
            if (slot < 0)
                return;

            Event.current.Use();
            FocusSlot(slot);
        }

        // The zero key selects the tenth slot.
        public static int SlotKey(Event e)
        {
            var k = e.keyCode;
            if (k >= KeyCode.Alpha1 && k <= KeyCode.Alpha9)
                return k - KeyCode.Alpha1;
            if (k >= KeyCode.Keypad1 && k <= KeyCode.Keypad9)
                return k - KeyCode.Keypad1;
            if (k == KeyCode.Alpha0 || k == KeyCode.Keypad0)
                return 9;
            return -1;
        }

        // Ignore slots beyond the end of the list.
        static void FocusSlot(int slot)
        {
            var order = Sidebar.Sessions();
            if (slot >= order.Count)
                return;

            // Select the session for the requested slot.
            SessionSelectable.Current = order[slot];
        }

        internal static void Toggle()
        {
            var open = Find.WindowStack?.WindowOfType<WorkspaceWindow>();
            if (open != null)
            {
                // Content views use the workspace window. F12 returns to its terminal pane if one exists.
                // Otherwise, leave the view and try to open a live session.
                if (WorkspaceWindow.Showing != null)
                {
                    bool hasPane = WorkspaceWindow.HasBackingPane;
                    open.Leave(false);
                    if (hasPane)
                        return;
                }
                else
                {
                    open.Close();
                    return;
                }
            }

            var session = AnyLive();
            if (session != null)
            {
                SessionSelectable.Current = session;
                WorkspaceWindow.Open(session);
            }
        }

        // Check sessions in portrait order first, then check all sessions in the hub.
        // The fallback includes sessions hidden by collapsed project groups.
        static string AnyLive()
        {
            foreach (var session in Sidebar.Sessions())
                if (Live(session))
                    return session;

            foreach (var info in SessionHub.Instance.Sessions)
                if (info.Alive)
                    return info.Name;
            return null;
        }

        static bool Live(string session)
        {
            if (session == null)
                return false;
            var info = SessionHub.Instance.Get(session);
            return info != null && info.Alive;
        }
    }
}
