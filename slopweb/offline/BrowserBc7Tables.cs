// Bc7BlockEncoder's static constructor searches 256×128×128 endpoint pairs for its
// mode-5 tables. Any static member, including decoder table reads, runs it first;
// interpreted, the first BC7 texture read paid about a second. Staging runs the
// engine's own constructor once and embeds the two resulting tables, so the
// browser constructor fills them from data instead of searching.
using System.Runtime.Loader;
using Mono.Cecil;
using Mono.Cecil.Cil;
using BindingFlags = System.Reflection.BindingFlags;

internal static class BrowserBc7Tables
{
    internal const string Description =
        "Bc7BlockEncoder mode-5 endpoint tables are computed at staging by the engine's own constructor and embedded";

    private const string Encoder = "Waylith.Graphics.Textures.BlockCompression.Bc7BlockEncoder";
    private static readonly string[] Tables = ["Mode5OptimalLow", "Mode5OptimalHigh"];

    // `assembly` is the unmodified engine image; `gameDir` resolves its dependencies.
    internal static void Apply(ModuleDefinition module, byte[] assembly, string gameDir)
    {
        var values = Compute(assembly, gameDir);
        var type = module.GetType(Encoder);
        var constructor = type.Methods.Single(m => m.IsConstructor && m.IsStatic);
        var instructions = constructor.Body.Instructions;
        // The search loop is the only loop bounded by 256; its body never runs.
        var bound = instructions.Single(i =>
            i.OpCode == OpCodes.Ldc_I4
            && (int)i.Operand == 256
            && i.Next.OpCode.FlowControl == FlowControl.Cond_Branch
        );
        bound.Operand = 0;

        var ret = instructions.Single(i => i.OpCode == OpCodes.Ret);
        var il = constructor.Body.GetILProcessor();
        var initialize = module.ImportReference(
            typeof(System.Runtime.CompilerServices.RuntimeHelpers).GetMethod("InitializeArray")!
        );
        var details = module.Types.Single(t => t.Name == "<PrivateImplementationDetails>");
        var size = details.NestedTypes.SingleOrDefault(t =>
            t.ClassSize == 256 && t.PackingSize == 1
        );
        if (size == null)
        {
            size = new TypeDefinition(
                "",
                "__StaticArrayInitTypeSize=256",
                TypeAttributes.NestedPrivate
                    | TypeAttributes.ExplicitLayout
                    | TypeAttributes.Sealed
                    | TypeAttributes.AnsiClass,
                module.ImportReference(typeof(ValueType))
            )
            {
                ClassSize = 256,
                PackingSize = 1,
            };
            details.NestedTypes.Add(size);
        }
        var exits = instructions.Where(i => i.Operand == ret).ToArray();
        Instruction fill = null!;
        foreach (var (name, data) in Tables.Zip(values))
        {
            var field = type.Fields.Single(f => f.Name == name);
            if (field.FieldType.FullName != "System.Byte[]" || data.Length != 256)
                throw new InvalidOperationException($"Unexpected {name} table shape");
            var rva = new FieldDefinition(
                "Slop" + name,
                FieldAttributes.Assembly
                    | FieldAttributes.Static
                    | FieldAttributes.InitOnly
                    | FieldAttributes.HasFieldRVA,
                size
            )
            {
                InitialValue = data,
            };
            details.Fields.Add(rva);
            var load = il.Create(OpCodes.Ldsfld, field);
            if (fill == null)
                fill = load;
            il.InsertBefore(ret, load);
            il.InsertBefore(ret, il.Create(OpCodes.Ldtoken, rva));
            il.InsertBefore(ret, il.Create(OpCodes.Call, initialize));
        }
        // Branches that left through the native return now fill the tables first.
        foreach (var exit in exits)
            exit.Operand = fill;
    }

    private static byte[][] Compute(byte[] assembly, string gameDir)
    {
        var context = new AssemblyLoadContext("bc7-tables", isCollectible: true);
        context.Resolving += (ctx, name) =>
        {
            var file = Path.Combine(gameDir, name.Name + ".dll");
            return File.Exists(file)
                ? ctx.LoadFromStream(new MemoryStream(File.ReadAllBytes(file)))
                : null;
        };
        try
        {
            var type = context
                .LoadFromStream(new MemoryStream(assembly))
                .GetType(Encoder, throwOnError: true)!;
            return Tables
                .Select(name =>
                    (byte[])
                        type.GetField(name, BindingFlags.NonPublic | BindingFlags.Static)!
                            .GetValue(null)!
                )
                .Select(table => table.ToArray())
                .ToArray();
        }
        finally
        {
            context.Unload();
        }
    }
}
