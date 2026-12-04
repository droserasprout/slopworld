using RimWorld;
using Verse;

namespace SlopWorld
{
    [DefOf]
    public static class ModDefOf
    {
        /// Collapses an agent's colonist while its process is stopped.
        public static HediffDef SlopOffline;

        /// The violet haze GasFx rolls between.
        public static FleckDef SlopGas;
        public static FleckDef SlopGasDeep;
        public static FleckDef SlopGasWarm;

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

        /// Player pawn action: path to the cursor.
        public static KeyBindingDef SlopPlayerGo;

        /// Player pawn action: launch a fireball at the cursor.
        public static KeyBindingDef SlopPlayerFireball;

        /// Player pawn action: launch a rejuvenating water ball at the cursor.
        public static KeyBindingDef SlopPlayerRejuvenate;

        /// Player pawn action: teleport to the cursor.
        public static KeyBindingDef SlopPlayerTeleport;

        /// Player pawn action: call the cat to the cursor.
        public static KeyBindingDef SlopPlayerCatWhistle;

        /// The colony's one and only pet.
        public static PawnKindDef Cat;

        /// The machine persona at the map's centre.
        public static ThingDef Ship_ComputerCore;

        /// The radio set that comes down with the first clanker.
        public static ThingDef SlopJukebox;

        public static ThingDef SlopPlannerBench;

        /// The player pawn's fireball projectile.
        public static ThingDef SlopFireball;

        /// The player pawn's water-ball projectile.
        public static ThingDef SlopWaterBall;

        // Not on SoundDefOf - vanilla only ever reaches it through a LetterDef - so it
        // gets a field here.
        public static SoundDef LetterArrive_BadUrgent;

        static ModDefOf() => DefOfHelper.EnsureInitializedInCtor(typeof(ModDefOf));
    }
}
