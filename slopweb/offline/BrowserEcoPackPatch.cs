// Extend the installed pack's entry table before it builds deduplication aliases.
// Native readers keep their codec, size and CRC checks and the original mapped path.
using Mono.Cecil;
using Mono.Cecil.Cil;

internal static class BrowserEcoPackPatch
{
    internal static void Apply(ModuleDefinition engine, TypeDefinition probe)
    {
        var pack = engine.GetType("Waylith.Assets.AssetPack");
        var entry = pack.NestedTypes.Single(t => t.Name == "Entry");
        var register = probe.NestedTypes.Single(t => t.Name == "RegisterEcoMember");
        var callback = register.Methods.Single(m => m.Name == "Invoke");
        var add = new MethodDefinition(
            "RegisterBrowserEcoMember",
            MethodAttributes.Private,
            engine.TypeSystem.Void
        );
        foreach (var parameter in callback.Parameters)
            add.Parameters.Add(
                new ParameterDefinition(
                    parameter.Name,
                    ParameterAttributes.None,
                    engine.ImportReference(parameter.ParameterType)
                )
            );
        pack.Methods.Add(add);
        var il = add.Body.GetILProcessor();
        il.Emit(OpCodes.Ldarg_0);
        il.Emit(OpCodes.Ldfld, pack.Fields.Single(f => f.Name == "entries"));
        foreach (var parameter in add.Parameters)
            il.Emit(OpCodes.Ldarg, parameter);
        var codecs = engine.GetType("Waylith.Assets.AssetPackCodec");
        int Value(string name) =>
            Convert.ToInt32(
                codecs.Fields.Single(f => f.Name == name).Constant,
                System.Globalization.CultureInfo.InvariantCulture
            );
        if (Value("Store") != 0 || Value("Zstd") != 1)
            throw new InvalidOperationException("Unexpected Eco pack codecs");
        il.Emit(
            OpCodes.Newobj,
            entry.Methods.Single(m => m.IsConstructor && m.Parameters.Count == 5)
        );
        var directory = pack.Methods.Single(m => m.Name == "ReadCentralDirectory");
        var insert = directory
            .Body.Instructions.Select(i => i.Operand)
            .OfType<MethodReference>()
            .Single(m => m.Name == "set_Item");
        il.Emit(OpCodes.Callvirt, insert);
        il.Emit(OpCodes.Ret);

        var ctor = pack.Methods.Single(m => m.IsConstructor && !m.IsStatic);
        var hashes = ctor.Body.Instructions.Single(i =>
            i.Operand is MethodReference { Name: "ReadContentHashes" }
        );
        var before = hashes.Previous.Previous;
        if (before.OpCode != OpCodes.Ldarg_0 || hashes.Previous.OpCode != OpCodes.Ldarg_0)
            throw new InvalidOperationException("Unexpected asset manifest initialization");
        il = ctor.Body.GetILProcessor();
        foreach (
            var instruction in new[]
            {
                il.Create(OpCodes.Ldarg_0),
                il.Create(OpCodes.Ldstr, "slopweb.members"),
                il.Create(OpCodes.Call, pack.Methods.Single(m => m.Name == "Contains")),
                il.Create(OpCodes.Brfalse, before),
                il.Create(OpCodes.Ldarg_0),
                il.Create(OpCodes.Ldstr, "slopweb.members"),
                il.Create(
                    OpCodes.Call,
                    pack.Methods.Single(m =>
                        m.Name == "Read"
                        && m.Parameters[0].ParameterType.FullName == "System.String"
                    )
                ),
                il.Create(OpCodes.Ldarg_0),
                il.Create(OpCodes.Ldftn, add),
                il.Create(
                    OpCodes.Newobj,
                    engine.ImportReference(register.Methods.Single(m => m.IsConstructor))
                ),
                il.Create(
                    OpCodes.Call,
                    engine.ImportReference(
                        probe.Methods.Single(m => m.Name == "RegisterEcoMembers")
                    )
                ),
            }
        )
            il.InsertBefore(before, instruction);

        var payload = pack.Methods.Single(m => m.Name == "Payload");
        il = payload.Body.GetILProcessor();
        var mapped = payload.Body.Instructions[0];
        var offset = entry.Methods.Single(m => m.Name == "get_LocalHeaderOffset");
        foreach (
            var instruction in new[]
            {
                il.Create(OpCodes.Ldarg_1),
                il.Create(OpCodes.Call, offset),
                il.Create(OpCodes.Ldc_I4_0),
                il.Create(OpCodes.Conv_I8),
                il.Create(OpCodes.Bge, mapped),
                il.Create(OpCodes.Ldarg_1),
                il.Create(OpCodes.Call, offset),
                il.Create(
                    OpCodes.Call,
                    engine.ImportReference(probe.Methods.Single(m => m.Name == "LooseEcoPayload"))
                ),
                il.Create(OpCodes.Ret),
            }
        )
            il.InsertBefore(mapped, instruction);
    }
}
