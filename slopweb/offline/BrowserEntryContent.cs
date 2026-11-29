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
        "Entry defers ThingDef graphics and their derived UI icons until Widgets.ThingIcon first draws that def",
        "Entry skips sub-sound grain resolution and one-shot playback; the silent mixer never plays them",
        "Entry skips loading solid pawn bios; no pawn is generated",
        $"Deferred {WorldOnlyInitializers.Length} world, pawn and debug-material static constructors until CLR use",
    ];

    internal static void Apply(ModuleDefinition module)
    {
        DeferThingGraphics(module);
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

    // Entry draws only a few ThingDef icons (workspace doors, usage readouts and their
    // pickers), all through Widgets.ThingIcon. The startup graphic closure returns until
    // its def is first drawn; then it runs, followed by the icon resolution that native
    // startup ran after it and that found no graphic.
    private static void DeferThingGraphics(ModuleDefinition module)
    {
        var thing = module.GetType("Verse.ThingDef");
        var buildable = module.GetType("Verse.BuildableDef");
        var closure = DeferredAction(module, "Verse.ThingDef", "PostLoad", "get_Graphic");
        if (closure.DeclaringType != thing || closure.IsStatic || closure.HasParameters)
            throw new InvalidOperationException(
                "ThingDef graphic closure captures more than its def"
            );
        var requested = new FieldDefinition(
            "slopGraphicRequested",
            FieldAttributes.Private,
            module.TypeSystem.Boolean
        );
        thing.Fields.Add(requested);

        var il = closure.Body.GetILProcessor();
        var body = closure.Body.Instructions[0];
        il.InsertBefore(body, il.Create(OpCodes.Ldarg_0));
        il.InsertBefore(body, il.Create(OpCodes.Ldfld, requested));
        il.InsertBefore(body, il.Create(OpCodes.Brtrue, body));
        il.InsertBefore(body, il.Create(OpCodes.Ret));

        var ensure = new MethodDefinition(
            "SlopEnsureGraphic",
            MethodAttributes.Public | MethodAttributes.Static | MethodAttributes.HideBySig,
            module.TypeSystem.Void
        );
        ensure.Parameters.Add(new ParameterDefinition(thing));
        thing.Methods.Add(ensure);
        var e = ensure.Body.GetILProcessor();
        var done = e.Create(OpCodes.Ret);
        var icon = e.Create(OpCodes.Ldarg_0);
        var nullOrEmpty = module
            .GetType("Verse.GenText")
            .Methods.Single(m =>
                m.Name == "NullOrEmpty"
                && m.Parameters.Count == 1
                && m.Parameters[0].ParameterType.FullName == "System.String"
            );
        e.Append(e.Create(OpCodes.Ldarg_0));
        e.Append(e.Create(OpCodes.Brfalse, done));
        e.Append(e.Create(OpCodes.Ldarg_0));
        e.Append(e.Create(OpCodes.Ldfld, requested));
        e.Append(e.Create(OpCodes.Brtrue, done));
        e.Append(e.Create(OpCodes.Ldarg_0));
        e.Append(e.Create(OpCodes.Ldc_I4_1));
        e.Append(e.Create(OpCodes.Stfld, requested));
        // PostLoad queued the closure only for defs with graphic data.
        e.Append(e.Create(OpCodes.Ldarg_0));
        e.Append(e.Create(OpCodes.Ldfld, thing.Fields.Single(f => f.Name == "graphicData")));
        e.Append(e.Create(OpCodes.Brfalse, icon));
        e.Append(e.Create(OpCodes.Ldarg_0));
        e.Append(e.Create(OpCodes.Call, closure));
        // BuildableDef's startup closure resolves from the graphic only without an icon path.
        e.Append(icon);
        e.Append(e.Create(OpCodes.Ldfld, buildable.Fields.Single(f => f.Name == "uiIconPath")));
        e.Append(e.Create(OpCodes.Call, nullOrEmpty));
        e.Append(e.Create(OpCodes.Brfalse, done));
        e.Append(e.Create(OpCodes.Ldarg_0));
        e.Append(
            e.Create(OpCodes.Callvirt, buildable.Methods.Single(m => m.Name == "ResolveIcon"))
        );
        e.Append(done);

        var draw = module
            .GetType("Verse.Widgets")
            .Methods.Single(m =>
                m.Name == "ThingIcon" && m.Parameters[1].ParameterType.FullName == thing.FullName
            );
        var first = draw.Body.Instructions[0];
        var d = draw.Body.GetILProcessor();
        d.InsertBefore(first, d.Create(OpCodes.Ldarg_1));
        d.InsertBefore(first, d.Create(OpCodes.Call, ensure));
    }

    // `owner.method` queues one ExecuteWhenFinished closure that calls `marker`.
    // Empty that closure so the queue keeps its order and count.
    private static void SkipDeferredAction(
        ModuleDefinition module,
        string owner,
        string method,
        string marker
    ) => ReturnImmediately(DeferredAction(module, owner, method, marker));

    private static MethodDefinition DeferredAction(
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
        return closure;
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
