using RimWorld;
using Verse;
using Verse.Sound;

namespace SlopWorld
{
    // Mod confirmations and rejections use the shared timed bubble at the pointer and
    // keep the vanilla message type's sound.
    internal static class UiNotice
    {
        internal static void Show(string text, MessageTypeDef type)
        {
            type?.sound?.PlayOneShotOnCamera();
            UiBubble.Show(text.CapitalizeFirst(), UI.MousePositionOnUIInverted);
        }
    }
}
