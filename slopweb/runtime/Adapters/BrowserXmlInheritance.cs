// XmlInheritance's static constructor reflects over every public field of every game
// and mod type to collect the names of fields carrying one game attribute. Staging
// records the game assembly's own names. Only assemblies that can reference the
// attribute, directly or through another such assembly, still need reflection, so
// the native loop receives just their types.
using System.Reflection;

namespace BrowserAdapters;

public static class BrowserXmlInheritance
{
    public static List<Type> TypesToScan(
        HashSet<string> names,
        string[] gameFields,
        Type attribute,
        List<Type> allTypes
    )
    {
        names.UnionWith(gameFields);
        var game = attribute.Assembly;
        var reachable = new HashSet<string> { game.GetName().Name! };
        var pending = allTypes.Select(t => t.Assembly).Distinct().Where(a => a != game).ToList();
        var scanned = new HashSet<Assembly>();
        for (var changed = true; changed; )
        {
            changed = false;
            foreach (var assembly in pending.ToArray())
            {
                if (!assembly.GetReferencedAssemblies().Any(r => reachable.Contains(r.Name!)))
                    continue;
                pending.Remove(assembly);
                scanned.Add(assembly);
                reachable.Add(assembly.GetName().Name!);
                changed = true;
            }
        }
        return allTypes.Where(t => scanned.Contains(t.Assembly)).ToList();
    }
}
