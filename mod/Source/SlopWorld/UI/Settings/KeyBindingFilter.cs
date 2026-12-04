using Verse;

namespace SlopWorld
{
    // Bindings the Keyboard page and shortcut help list: every mod-authored binding plus
    // the vanilla Accept and Cancel keys that windows rely on.
    public static class KeyBindingFilter
    {
        public static bool Kept(KeyBindingDef def)
        {
            if (def == null)
                return false;
            bool authored =
                ModEntry.Instance != null && def.modContentPack == ModEntry.Instance.Content;
            return authored || def.defName == "Accept" || def.defName == "Cancel";
        }
    }
}
