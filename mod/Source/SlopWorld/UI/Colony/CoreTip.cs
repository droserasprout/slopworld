using System.Collections.Generic;
using System.IO;
using UnityEngine;
using Verse;

namespace SlopWorld
{
    // The top bar's persona-core menu: "Hint" shows 2-4 tip bubbles in sequence, each lasting
    // three seconds; "Advice" uses the same bubble for a Magic 8 Ball answer.
    public static class CoreTip
    {
        // Both clients embed the same canonical answers; rolling needs no daemon connection.
        static readonly string[] AdviceAnswers = LoadAdviceAnswers();

        static string[] LoadAdviceAnswers()
        {
            using (
                var stream = typeof(CoreTip).Assembly.GetManifestResourceStream(
                    "SlopWorld.Magic8Ball"
                )
            )
            using (var reader = new StreamReader(stream))
                return reader
                    .ReadToEnd()
                    .Split(new[] { '\r', '\n' }, System.StringSplitOptions.RemoveEmptyEntries);
        }

        // Menu actions capture the opening pointer. The callbacks must still belong to this
        // workspace when the menu is answered.
        public static void OpenMenu()
        {
            var stack = Find.WindowStack;
            if (stack == null)
                return;
            var window = stack.WindowOfType<WorkspaceWindow>();
            var at = UI.MousePositionOnUIInverted;
            var options = new List<FloatMenuOption>
            {
                new FloatMenuOption("Hint", () => ShowBubble(stack, window, at, false)),
                new FloatMenuOption("Advice", () => ShowBubble(stack, window, at, true)),
                new FloatMenuOption("Keyboard shortcuts", ShortcutHelpView.Toggle),
                new FloatMenuOption("Quit", QuitInterceptor.Request),
            };
            WorkspaceWindow.OpenOverPane(new UiMenu(options));
        }

        public static bool CanShowHint() => Find.WindowStack != null;

        // Palette requests use the current pointer; menu requests retain their opening anchor.
        public static void ShowHint() =>
            ShowBubble(
                Find.WindowStack,
                Find.WindowStack?.WindowOfType<WorkspaceWindow>(),
                UI.MousePositionOnUIInverted,
                false
            );

        static void ShowBubble(WindowStack stack, WorkspaceWindow window, Vector2 at, bool advice)
        {
            bool StillShowing() =>
                stack != null
                && Find.WindowStack == stack
                && stack.WindowOfType<WorkspaceWindow>() == window;

            if (StillShowing())
                UiBubble.Show(
                    advice
                        ? AdviceAnswers[Rand.Range(0, AdviceAnswers.Length)]
                        : Patch_LoadingTips.RandomTip,
                    at,
                    advice ? 0 : Rand.RangeInclusive(2, 4) - 1,
                    () => Patch_LoadingTips.RandomTip,
                    StillShowing
                );
        }
    }
}
