using Mono.Cecil;
using Mono.Cecil.Cil;

// Canvas draws the workspace without Vulkan pipelines. Keep the registered shader
// and its scene-grab declaration visible while postponing native source analysis.
internal static class BrowserShaderLayouts
{
    internal static void Apply(ModuleDefinition module)
    {
        var shader = module.GetType("Waylith.Rendering.Shader");
        var ctor = shader.Methods.Single(m => m.IsConstructor && !m.IsStatic);
        var reload = shader.Methods.Single(m => m.Name == "ReloadLayouts");
        var pending = new FieldDefinition(
            "browserLayoutsPending",
            FieldAttributes.Private,
            module.TypeSystem.Boolean
        );
        shader.Fields.Add(pending);

        // ReloadLayouts rebuilds both source layouts and validates their interfaces.
        // Mixed explicit/source layouts and precompiled stages keep the native constructor.
        var first = ctor
            .Body.Instructions.Single(i =>
                i.OpCode == OpCodes.Stfld
                && i.Operand is FieldReference f
                && f.Name == "vertexInputLayoutFromSource"
            )
            .Next;
        var define = ctor.Body.Instructions.Single(i =>
            i.Operand is MethodReference m
            && m.DeclaringType.FullName == "Waylith.Rendering.SceneGrabRegistry"
            && m.Name == "DefineFrom"
        );
        if (
            define.Previous.OpCode != OpCodes.Ldarg_3
            || define.Previous.Previous.Operand
                is not MethodReference { Name: "ValidateStageInterfaces" }
        )
            throw new InvalidOperationException("Shader registration contract changed");
        var il = ctor.Body.GetILProcessor();
        foreach (var name in new[] { "materialLayout", "vertexInputLayout", "precompiledStages" })
        {
            il.InsertBefore(
                first,
                il.Create(OpCodes.Ldarg, ctor.Parameters.Single(p => p.Name == name))
            );
            il.InsertBefore(first, il.Create(OpCodes.Brtrue, first));
        }
        il.InsertBefore(first, il.Create(OpCodes.Ldarg_0));
        il.InsertBefore(first, il.Create(OpCodes.Ldc_I4_1));
        il.InsertBefore(first, il.Create(OpCodes.Stfld, pending));
        il.InsertBefore(first, il.Create(OpCodes.Br, define.Previous));

        // Source-only reloads never consult either layout getter. Mark complete
        // after validation so an interrupted first read can retry the native work.
        il = reload.Body.GetILProcessor();
        var end = reload.Body.Instructions.Single(i => i.OpCode == OpCodes.Ret);
        il.InsertBefore(end, il.Create(OpCodes.Ldarg_0));
        il.InsertBefore(end, il.Create(OpCodes.Ldc_I4_0));
        il.InsertBefore(end, il.Create(OpCodes.Stfld, pending));
        foreach (
            var name in new[]
            {
                "get_MaterialLayout",
                "get_VertexInputLayout",
                "get_DepthOnlyAlphaTest",
                "get_HasErrors",
                "ConfigErrors",
                "Redefine",
            }
        )
        {
            var method = shader.Methods.Single(m => m.Name == name);
            il = method.Body.GetILProcessor();
            var start = method.Body.Instructions[0];
            il.InsertBefore(start, il.Create(OpCodes.Ldarg_0));
            il.InsertBefore(start, il.Create(OpCodes.Ldfld, pending));
            il.InsertBefore(start, il.Create(OpCodes.Brfalse, start));
            il.InsertBefore(start, il.Create(OpCodes.Ldarg_0));
            il.InsertBefore(start, il.Create(OpCodes.Call, reload));
        }
    }
}
