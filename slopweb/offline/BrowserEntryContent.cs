// The browser workspace stays in Entry: it never creates a game, world or map,
// and Entry runs a silent mixer. Skip startup work that only colony play reads.
// Each patch verifies the installed shape so a game update fails staging
// instead of silently skipping something else.
using Mono.Cecil;
using Mono.Cecil.Cil;

internal static class BrowserEntryContent
{
    // World, pawn and debug material initializers measured at 330 ms of eager
    // startup. Without the attribute the CLR runs them on first type use.
    private static readonly string[] WorldOnlyInitializers =
    [
        "RimWorld.Planet.WorldRoutePlanner",
        "RimWorld.Planet.WorldMaterials",
        "RimWorld.Planet.WorldDebugMatsSpectrum",
        "RimWorld.PawnNameDatabaseShuffled",
        "RimWorld.CompDarklightOverlay",
        "RimWorld.CompProjectileInterceptor",
        "Verse.DebugMatsSpectrum",
        "Verse.DebugMatsRandom",
    ];

    internal static readonly string[] Descriptions =
    [
        "Entry skips ThingDef map graphics; ThingDef.graphic stays unset because no map is drawn",
        "Entry skips sub-sound grain resolution and one-shot playback; the silent mixer never plays them",
        "Entry skips loading solid pawn bios; no pawn is generated",
        $"Deferred {WorldOnlyInitializers.Length} world, pawn and debug-material static constructors until CLR use",
    ];

    internal static void Apply(ModuleDefinition module)
    {
        SkipDeferredAction(module, "Verse.ThingDef", "PostLoad", "get_Graphic");
        SkipDeferredAction(
            module,
            "Verse.Sound.SubSoundDef",
            "ResolveReferences",
            "GetResolvedGrains"
        );
        foreach (var name in new[] { "PlayOneShot", "PlayOneShotOnCamera" })
            ReturnImmediately(
                module.GetType("Verse.Sound.SoundStarter").Methods.Single(m => m.Name == name)
            );
        SkipBios(module);
        foreach (var name in WorldOnlyInitializers)
        {
            var type =
                module.GetType(name) ?? throw new InvalidOperationException("Missing " + name);
            var eager = type.CustomAttributes.Single(attribute =>
                attribute.AttributeType.FullName == "Verse.StaticConstructorOnStartup"
            );
            type.CustomAttributes.Remove(eager);
        }
    }

    // `owner.method` queues one ExecuteWhenFinished closure that calls `marker`.
    // Empty that closure so the queue keeps its order and count.
    private static void SkipDeferredAction(
        ModuleDefinition module,
        string owner,
        string method,
        string marker
    )
    {
        var queuing = module.GetType(owner).Methods.Single(m => m.Name == method && m.HasBody);
        var closure = queuing
            .Body.Instructions.Where(i => i.OpCode == OpCodes.Ldftn)
            .Select(i => ((MethodReference)i.Operand).Resolve())
            .Single(m =>
                m.Body.Instructions.Any(i =>
                    i.Operand is MethodReference { Name: var name } && name == marker
                )
            );
        if (
            !queuing.Body.Instructions.Any(i =>
                i.Operand is MethodReference { Name: "ExecuteWhenFinished" }
            )
        )
            throw new InvalidOperationException($"{owner}.{method} no longer defers its work");
        ReturnImmediately(closure);
    }

    private static void SkipBios(ModuleDefinition module)
    {
        var call = module
            .GetType("Verse.PlayDataLoader")
            .NestedTypes.SelectMany(t => t.Methods)
            .Where(m => m.HasBody && m.Name.StartsWith("<DoPlayLoad>", StringComparison.Ordinal))
            .SelectMany(m => m.Body.Instructions)
            .Single(i =>
                i.Operand
                    is MethodReference
                    {
                        Name: "LoadAllBios",
                        DeclaringType.FullName: "RimWorld.SolidBioDatabase"
                    } bios
                && bios.Parameters.Count == 0
                && bios.ReturnType.FullName == "System.Void"
            );
        // A static void call with no arguments leaves the stack unchanged.
        call.OpCode = OpCodes.Nop;
        call.Operand = null;
    }

    private static void ReturnImmediately(MethodDefinition method)
    {
        if (method.ReturnType.FullName != "System.Void" || !method.HasBody)
            throw new InvalidOperationException("Expected a void body for " + method.FullName);
        var il = method.Body.GetILProcessor();
        il.InsertBefore(method.Body.Instructions[0], il.Create(OpCodes.Ret));
    }
}
