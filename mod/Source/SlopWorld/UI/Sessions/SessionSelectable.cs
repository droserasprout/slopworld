namespace SlopWorld
{
    /// <summary>The current session for sidebar, keyboard, and terminal-pane selection.</summary>
    public static class SessionSelectable
    {
        public static string Current
        {
            get => _current;
            set
            {
                _current = value;
                var info = SessionHub.Instance.Get(value);
                if (info != null)
                    WorkspaceNavigation.Shared.Remember(value, Sidebar.IsRouted(info));
                Sidebar.RememberAgent(value);
            }
        }

        static string _current;

        // A reader refresh replaces identity without selecting a new item. In particular,
        // the current session may be hidden behind a more recently visited native file.
        internal static void ReplaceReader(string oldName, string newName)
        {
            _current = WorkspaceNavigation.Shared.ReplaceReader(oldName, newName, _current);
        }

        public static bool HasCurrent =>
            Current != null && SessionHub.Instance.Get(Current) != null;
    }
}
