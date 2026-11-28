using Mono.Cecil;
using Mono.Cecil.Cil;

internal static class BrowserDefXmlPatch
{
    internal static void Apply(ModuleDefinition module, TypeDefinition adapter)
    {
        MethodReference Import(string name) =>
            module.ImportReference(adapter.Methods.Single(m => m.Name == name));
        var manager = module.GetType("Verse.LoadedModManager");
        var load = manager.Methods.Single(m => m.Name == "LoadAllActiveMods");
        var call = load.Body.Instructions.Single(i =>
            i.Operand is MethodReference { Name: "LoadModXML" }
        );
        var il = load.Body.GetILProcessor();
        il.InsertBefore(call, il.Create(OpCodes.Ldnull));
        il.InsertBefore(call, il.Create(OpCodes.Ldftn, (MethodReference)call.Operand));
        var ctor = module.ImportReference(
            typeof(Func<bool, List<object>>).GetConstructors().Single()
        );
        var delegateType = Import("Collect").Parameters[1].ParameterType;
        var create = new MethodReference(".ctor", module.TypeSystem.Void, delegateType)
        {
            HasThis = true,
        };
        foreach (var p in ctor.Parameters)
            create.Parameters.Add(new ParameterDefinition(p.ParameterType));
        il.InsertBefore(call, il.Create(OpCodes.Newobj, create));
        call.Operand = Import("Collect");
        load
            .Body.Instructions.Single(i =>
                i.Operand is MethodReference { Name: "CombineIntoUnifiedXML" }
            )
            .Operand = Import("Combine");

        var file = module
            .GetType("Verse.LoadableXmlAsset")
            .Methods.Single(m =>
                m.IsConstructor
                && m.Parameters.FirstOrDefault()?.ParameterType.FullName == "System.IO.FileInfo"
            );
        var read = file.Body.Instructions.Single(i =>
            i.Operand is MethodReference m
            && m.FullName == "System.Void System.Xml.XmlDocument::Load(System.Xml.XmlReader)"
        );
        file.Body.GetILProcessor().InsertBefore(read, Instruction.Create(OpCodes.Ldarg_0));
        read.OpCode = OpCodes.Call;
        read.Operand = Import("Read");
    }
}
