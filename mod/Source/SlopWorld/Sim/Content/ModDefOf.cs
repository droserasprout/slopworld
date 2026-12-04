using RimWorld;
using Verse;

namespace SlopWorld
{
    [DefOf]
    public static class ModDefOf
    {

        /// Hotkey on the selected agent's Terminal gizmo.
        public static KeyBindingDef SlopOpenTerminal;

        /// Hotkey on the selected agent's Start/Stop gizmo.
        public static KeyBindingDef SlopToggleSession;
        public static KeyBindingDef SlopResumeSession;

        /// Hotkey on the selected agent's Edit gizmo.
        public static KeyBindingDef SlopEditSession;

        /// Hotkey on the selected agent's Duplicate gizmo.
        public static KeyBindingDef SlopDuplicateSession;

        /// Hotkey on the selected agent's Remove gizmo.
        public static KeyBindingDef SlopRemoveSession;

        /// Hotkey on the selected session's Label gizmo.
        public static KeyBindingDef SlopLabelSession;

        /// Opens and closes the terminal from anywhere, agent selected or not.
        public static KeyBindingDef SlopQuickTerminal;

        /// F9: show or hide open files independently of the selected sidebar tab.
        public static KeyBindingDef SlopToggleOpenFiles;

        /// F10: opens and closes the board.
        public static KeyBindingDef SlopTogglePlanner;

        /// Toggles the window-manager fullscreen state.
        public static KeyBindingDef SlopToggleFullscreen;

        /// Ctrl+backquote: command palette, VSCode-style.
        public static KeyBindingDef SlopCommandPalette;

        /// F1: focus the agents view in the sidebar.
        public static KeyBindingDef SlopSidebarAgents;

        /// F2: focus the files view in the sidebar.
        public static KeyBindingDef SlopSidebarFiles;

        /// F3: focus the git view in the sidebar.
        public static KeyBindingDef SlopSidebarGit;

        /// F4: focus the search view in the sidebar.
        public static KeyBindingDef SlopSidebarSearch;

        /// F5: focus the tasks view in the sidebar.
        public static KeyBindingDef SlopSidebarTasks;

        /// F6: focus the Library view in the sidebar.
        public static KeyBindingDef SlopSidebarLibrary;

        /// Supplies the top bar's persona-core icon.
        public static ThingDef Ship_ComputerCore;

        /// Supplies the top bar's jukebox icon.
        public static ThingDef SlopJukebox;

        public static ThingDef SlopPlannerBench;

        // Not on SoundDefOf - vanilla only ever reaches it through a LetterDef - so it
        // gets a field here.
        public static SoundDef LetterArrive_BadUrgent;

        static ModDefOf() => DefOfHelper.EnsureInitializedInCtor(typeof(ModDefOf));
    }
}
