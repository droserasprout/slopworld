using Verse;

namespace SlopWorld
{
    // Workspace and map chrome share screenshot visibility policy.
    public static class WorkspaceVisibility
    {
        public static bool Hidden => Find.ScreenshotModeHandler?.FiltersCurrentEvent ?? false;
    }
}
