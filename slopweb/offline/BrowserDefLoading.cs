// Definition loading spends interpreted time in reflection scans that desktop JIT
// hides. Each patch keeps the native result and order; adapters own the runtime
// side. Shapes are verified so a game update fails staging.
using Mono.Cecil;
using Mono.Cecil.Cil;

internal static class BrowserDefLoading
{
    internal static readonly string[] Descriptions =
    [
        "Def copy indexes each mod and patched definition list by runtime type once instead of filtering it per DefDatabase type",
        "XmlInheritance duplicate-node field names for the game assembly are recorded at staging; only mod assemblies that can reference the attribute are reflected",
    ];

    internal static void Apply(ModuleDefinition module, ModuleDefinition adapters)
    {
        IndexDefinitionCopy(module, adapters.GetType("BrowserAdapters.BrowserDefIndex"));
        RecordDuplicateNodeFields(
            module,
            adapters.GetType("BrowserAdapters.BrowserXmlInheritance")
        );
    }

    private static void IndexDefinitionCopy(ModuleDefinition module, TypeDefinition adapter)
    {
        var loader = module.GetType("Verse.PlayDataLoader");
        var (method, label) = loader
            .Methods.Concat(loader.NestedTypes.SelectMany(t => t.Methods))
            .Where(m => m.HasBody)
            .SelectMany(m => m.Body.Instructions.Select(i => (m, i)))
            .Single(p =>
                p.i.OpCode == OpCodes.Ldstr
                && (string)p.i.Operand == "Copy all Defs from mods to global databases."
            );
        var copy = method
            .Body.Instructions.SkipWhile(i => i != label)
            .First(i =>
                i.Operand is MethodReference { Name: "ForEach" } m
                && m.DeclaringType.FullName == "System.Threading.Tasks.Parallel"
            );
        var native = (GenericInstanceMethod)copy.Operand;
        if (
            native.GenericArguments.Single().FullName != "System.Type"
            || native.Parameters.Count != 2
            || native.ReturnType.FullName != "System.Threading.Tasks.ParallelLoopResult"
        )
            throw new InvalidOperationException("Definition copy no longer runs per Def type");
        copy.Operand = module.ImportReference(adapter.Methods.Single(m => m.Name == "CopyAll"));

        // Both per-type filters in the copy: each mod's list and the patched list.
        foreach (
            var (owner, name) in new[]
            {
                ("Verse.GenDefDatabase", "DefsToGoInDatabase"),
                ("Verse.DefDatabase`1", "AddAllInMods"),
            }
        )
        {
            var filter = module.GetType(owner).Methods.Single(m => m.Name == name);
            var ofType = filter.Body.Instructions.Single(i =>
                i.Operand is GenericInstanceMethod { Name: "OfType" } m
                && m.DeclaringType.FullName == "System.Linq.Enumerable"
            );
            var replacement = new GenericInstanceMethod(
                module.ImportReference(adapter.Methods.Single(m => m.Name == "OfType"))
            );
            replacement.GenericArguments.Add(
                ((GenericInstanceMethod)ofType.Operand).GenericArguments.Single()
            );
            ofType.Operand = replacement;
        }
    }

    private static void RecordDuplicateNodeFields(ModuleDefinition module, TypeDefinition adapter)
    {
        const string attributeName = "Verse.XmlInheritanceAllowDuplicateNodes";
        var attribute = module.GetType(attributeName);
        bool Marks(TypeReference type)
        {
            // Only game-defined attribute classes can derive from a game attribute.
            for (
                var t = type as TypeDefinition;
                t?.Module == module;
                t = t.BaseType as TypeDefinition
            )
                if (t == attribute)
                    return true;
            return false;
        }
        // Type.GetFields() returns public static and instance fields; every type
        // declaring one is itself in GenTypes.AllTypes, so declared fields suffice.
        var names = module
            .GetTypes()
            .SelectMany(t => t.Fields)
            .Where(f => f.IsPublic && f.CustomAttributes.Any(a => Marks(a.AttributeType)))
            .Select(f => f.Name)
            .Distinct()
            .Order(StringComparer.Ordinal)
            .ToArray();
        if (names.Length == 0)
            throw new InvalidOperationException("No duplicate-node fields found");

        var inheritance = module.GetType("Verse.XmlInheritance");
        var constructor = inheritance.Methods.Single(m => m.IsConstructor && m.IsStatic);
        var instructions = constructor.Body.Instructions;
        var allTypes = instructions.Single(i =>
            i.Operand is MethodReference { Name: "get_AllTypes" } m
            && m.DeclaringType.FullName == "Verse.GenTypes"
        );
        if (
            allTypes.Next.Operand is not MethodReference { Name: "GetEnumerator" }
            || !instructions.Any(i => i.Operand is MethodReference { Name: "IsDefined" })
            || !instructions.Any(i => i.OpCode == OpCodes.Ldtoken && i.Operand == attribute)
        )
            throw new InvalidOperationException("XmlInheritance no longer scans all types");
        var set = inheritance.Fields.Single(f => f.Name == "allowDuplicateNodesFieldNames");
        var il = constructor.Body.GetILProcessor();
        var prefix = new List<Instruction>
        {
            il.Create(OpCodes.Ldsfld, set),
            il.Create(OpCodes.Ldc_I4, names.Length),
            il.Create(OpCodes.Newarr, module.TypeSystem.String),
        };
        for (var i = 0; i < names.Length; i++)
        {
            prefix.Add(il.Create(OpCodes.Dup));
            prefix.Add(il.Create(OpCodes.Ldc_I4, i));
            prefix.Add(il.Create(OpCodes.Ldstr, names[i]));
            prefix.Add(il.Create(OpCodes.Stelem_Ref));
        }
        prefix.Add(il.Create(OpCodes.Ldtoken, attribute));
        prefix.Add(
            il.Create(
                OpCodes.Call,
                module.ImportReference(typeof(Type).GetMethod(nameof(Type.GetTypeFromHandle))!)
            )
        );
        foreach (var instruction in prefix)
            il.InsertBefore(allTypes, instruction);
        il.InsertAfter(
            allTypes,
            il.Create(
                OpCodes.Call,
                module.ImportReference(adapter.Methods.Single(m => m.Name == "TypesToScan"))
            )
        );
        CoreBootstrap.ExpandBranches(constructor);
    }
}
