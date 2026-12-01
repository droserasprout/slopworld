// Entry uses the CLR's normal field initialization for texture-only game types.
// Keep eager constructors that register handlers or otherwise publish state.
using Mono.Cecil;
using Mono.Cecil.Cil;

internal static class BrowserTextureStartup
{
    // The browser compositor owns the menu artwork. Keep a valid texture for
    // the native Entry frame that runs before workspace rendering takes over.
    internal static void ReplacePlanetBackground(ModuleDefinition module)
    {
        var type = module.GetType("RimWorld.UI_BackgroundMain");
        var initializer = type.Methods.Single(method => method.Name == ".cctor");
        var name = initializer.Body.Instructions.Single(instruction =>
            instruction.OpCode == OpCodes.Ldstr
            && Equals(instruction.Operand, "UI/HeroArt/BGPlanet")
        );
        var required = name.Next;
        var lookup = required.Next;
        var store = lookup.Next;
        if (
            required.OpCode != OpCodes.Ldc_I4_1
            || lookup.OpCode != OpCodes.Call
            || !IsTextureInitialization(type, lookup)
            || store.OpCode != OpCodes.Stsfld
            || store.Operand is not FieldReference { Name: "BGPlanet" } field
        )
            throw new InvalidOperationException("Unexpected native menu background lookup");
        lookup.Operand = module.ImportReference(
            field.FieldType.Resolve().Methods.Single(method => method.Name == "get_blackTexture")
        );
        initializer.Body.GetILProcessor().Remove(name);
        initializer.Body.GetILProcessor().Remove(required);
    }

    internal static void DeferCorePreview(ModuleDefinition module, TypeDefinition probe)
    {
        var getter = module
            .GetType("Verse.ModMetaData")
            .Properties.Single(p => p.Name == "PreviewImage")
            .GetMethod;
        var il = getter.Body.GetILProcessor();
        var exists = getter.Body.Instructions.Single(instruction =>
            instruction.Operand is MethodReference method
            && method.FullName == "System.Boolean System.IO.File::Exists(System.String)"
        );
        // If the requested file is pending, return before the native getter
        // sets previewImageWasLoaded. A later draw re-enters the same getter.
        var check = il.Create(OpCodes.Dup);
        il.InsertBefore(exists, check);
        il.InsertBefore(
            exists,
            il.Create(
                OpCodes.Call,
                module.ImportReference(probe.Methods.Single(m => m.Name == "PreviewAvailable"))
            )
        );
        il.InsertBefore(exists, il.Create(OpCodes.Brtrue_S, exists));
        il.InsertBefore(exists, il.Create(OpCodes.Pop));
        il.InsertBefore(exists, il.Create(OpCodes.Ldnull));
        il.InsertBefore(exists, il.Create(OpCodes.Ret));
    }

    internal static int Defer(ModuleDefinition module)
    {
        int deferred = 0;
        foreach (var type in module.GetTypes())
        {
            var eager = type.CustomAttributes.FirstOrDefault(attribute =>
                attribute.AttributeType.FullName == "Verse.StaticConstructorOnStartup"
            );
            if (eager == null)
                continue;
            var initializer = type.Methods.SingleOrDefault(method => method.Name == ".cctor");
            if (initializer?.HasBody != true)
                continue;
            var instructions = initializer.Body.Instructions;
            if (
                instructions.Any(instruction => instruction.OpCode.Code == Code.Call)
                && instructions.All(instruction => IsTextureInitialization(type, instruction))
            )
            {
                type.CustomAttributes.Remove(eager);
                deferred++;
            }
        }
        return deferred;
    }

    private static bool IsTextureInitialization(TypeDefinition owner, Instruction instruction) =>
        instruction.OpCode.Code switch
        {
            Code.Ldstr or Code.Ldc_I4_0 or Code.Ldc_I4_1 or Code.Ret or Code.Nop => true,
            Code.Call => instruction.Operand is MethodReference method
                && method.FullName
                    == "T Verse.ContentFinder`1<UnityEngine.Texture2D>::Get(System.String,System.Boolean)",
            Code.Stsfld => instruction.Operand is FieldReference field
                && field.DeclaringType.FullName == owner.FullName
                && field.FieldType.FullName == "UnityEngine.Texture2D",
            _ => false,
        };
}
