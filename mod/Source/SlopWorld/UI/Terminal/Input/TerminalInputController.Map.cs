using UnityEngine;
using Verse;

namespace SlopWorld
{
    sealed partial class TerminalInputController
    {
        internal static bool HandleMapSessionNavigation(Event e)
        {
            if (Find.WindowStack?.WindowOfType<WorkspaceWindow>() != null)
                return false;
            if (TryFileWalkDirection(e, out var fileDirection))
            {
                e.Use();
                Sidebar.WalkReader(fileDirection);
                return true;
            }
            if (!TryTabWalkDirection(e, out var direction))
                return false;
            e.Use();
            WalkMapSession(direction);
            return true;
        }

        internal static void NavigateSession(int direction)
        {
            if (Find.WindowStack?.WindowOfType<WorkspaceWindow>() == null)
                WalkMapSession(direction);
            else
                WalkSession(direction);
        }

        /// <summary>Move through the session list by <paramref name="dir"/> (-1 or 1).</summary>
        static void WalkMapSession(int dir)
        {
            SelectAdjacentSession(dir);
        }
    }
}
