namespace RimWorld
{
    enum MessageTypeDefOf
    {
        TaskCompletion,
        RejectInput,
        NeutralEvent,
    }
}

namespace SlopWorld
{
    static class UiNotice
    {
        internal static string Last;

        internal static void Show(string text, RimWorld.MessageTypeDefOf type) => Last = text;
    }

    internal sealed class JukeboxLikesEditor(string original)
    {
        internal string Original => original;
    }

    partial class WorkspaceWindow
    {
        internal static JukeboxLikesEditor LikesEditor;

        internal static void OpenOverPane(JukeboxLikesEditor editor) => LikesEditor = editor;
    }
}

namespace UnityEngine
{
    public static partial class Application
    {
        internal static string OpenedUrl;

        public static void OpenURL(string url) => OpenedUrl = url;
    }
}
