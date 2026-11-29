// The browser ships only Core's English language data (host Core staging). Force
// English before Verse reads language metadata, and keep native language controls
// from starting a play-data reload, which the browser Entry cannot rebuild in place.
using Mono.Cecil;
using Mono.Cecil.Cil;

internal static class BrowserLanguagePatch
{
    internal static void Apply(AssemblyDefinition game)
    {
        var module = game.MainModule;
        var database = module.GetType("Verse.LanguageDatabase");
        var language = module.GetType("Verse.LoadedLanguage");
        var select = database.Methods.Single(m =>
            m.Name == "SelectLanguage"
            && m.IsStatic
            && m.ReturnType.FullName == "System.Void"
            && m.Parameters.Count == 1
            && m.Parameters[0].ParameterType.FullName == language.FullName
        );
        var il = select.Body.GetILProcessor();
        il.InsertBefore(select.Body.Instructions[0], il.Create(OpCodes.Ret));

        // Apply after Prefs has read its native default (the system language) and
        // before Verse assigns activeLanguage or reads metadata.
        var metadata = database.Methods.Single(m =>
            m.Name == "InitAllMetadata"
            && m.IsStatic
            && m.Parameters.Count == 0
            && m.ReturnType.FullName == "System.Void"
        );
        var preference = module
            .GetType("Verse.Prefs")
            .Properties.Single(p =>
                p.Name == "LangFolderName"
                && p.PropertyType.FullName == "System.String"
                && p.SetMethod.IsStatic
            );
        il = metadata.Body.GetILProcessor();
        var first = metadata.Body.Instructions[0];
        il.InsertBefore(first, il.Create(OpCodes.Ldstr, "English"));
        il.InsertBefore(first, il.Create(OpCodes.Call, preference.SetMethod));
    }
}
