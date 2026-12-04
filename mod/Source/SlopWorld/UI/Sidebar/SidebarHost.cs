using System.Collections.Generic;
using RimWorld;
using UnityEngine;
using Verse;

namespace SlopWorld
{
    // Host the sidebar inside the workspace window after its opaque fill, and share the
    // sidebar's hover and hit-test gates with other workspace views.
    public static class SidebarHost
    {
        static readonly List<ColonistBar.Entry> EmptyEntries = new();
        static readonly List<Vector2> EmptyLocations = new();

        // True only for the length of the workspace window's call to Draw.
        public static bool Drawing { get; private set; }

        // A stacked dialog leaves the sidebar visible below it but must block its input.
        public static bool Blocked { get; private set; }

        public static bool Interactive => !Blocked;

        // Use direct screen-rect hit testing because Mouse.IsOver rejects input from an
        // absorbing window.
        public static bool MouseOver(Rect r) => r.Contains(Event.current.mousePosition);

        // Hover requires interactive chrome and no float menu.
        public static bool Hover(Rect r) =>
            Interactive && Find.WindowStack?.FloatMenu == null && MouseOver(r);

        // UiMenu is used for the sidebar's own context menus. Keep it out of Hover: the
        // status bar shares that predicate for presses, and its doors intentionally replace
        // an open UiMenu when clicked.
        public static bool SidebarHover(Rect r) =>
            Find.WindowStack?.WindowOfType<UiMenu>() == null && Hover(r);

        public static bool Suppressed => Settings.SidebarHidden;

        public static bool BarShown => UI.screenWidth > 0 && UI.screenHeight > 0;

        // The layout keeps room for the add strip whenever the panel is on screen.
        public static bool ShowAdd => BarShown;

        // From WorkspaceWindow.DoWindowContents, after the background fill.
        public static void Draw(bool interactive)
        {
            if (Drawing || Settings.SidebarHidden)
                return;
            if (Event.current.type == EventType.Layout)
                return;

            Drawing = true;
            Blocked = !interactive;
            try
            {
                Sidebar.Place(EmptyEntries, EmptyLocations, 0);
                Sidebar.DrawBack();
                Sidebar.DrawFront();
            }
            finally
            {
                Sidebar.EndDraw();
                Drawing = false;
                Blocked = false;
            }
        }
    }
}
