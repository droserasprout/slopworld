using Mono.Cecil;
using Mono.Cecil.Cil;

// Verse stores shared parsing delegates under Object (or Def). Remember their
// concrete aliases in the same cache so repeated fields skip type classification.
internal static class BrowserXmlParserCache
{
    internal static void Apply(ModuleDefinition module)
    {
        var parser = module.GetType("Verse.DirectXmlToObjectNew");
        foreach (
            var name in new[]
            {
                "GetFieldSetterForType",
                "GetListItemAdderForType",
                "GetDefParserForType",
            }
        )
        {
            var method = parser.Methods.Single(m => m.Name == name);
            var body = method.Body;
            var classify = body.Instructions.Single(i =>
                i.Operand is MethodReference { Name: "TypeCanBeDeserializedWithSharedBody" }
            );
            var lookup = body.Instructions.Single(i =>
                i.Operand is MethodReference { Name: "TryGetValue" }
            );
            var store = body.Instructions.Single(i =>
                i.Operand is MethodReference { Name: "set_Item" }
            );
            var cache = (FieldReference)lookup.Previous.Previous.Previous.Operand;
            var concrete = new VariableDefinition(method.Parameters.Single().ParameterType);
            var result = new VariableDefinition(method.ReturnType);
            body.Variables.Add(concrete);
            body.Variables.Add(result);
            var il = body.GetILProcessor();
            // The native guard has already placed the type on the stack.
            var slow = il.Create(OpCodes.Ldloc, concrete);
            foreach (
                var instruction in new[]
                {
                    il.Create(OpCodes.Stloc, concrete),
                    il.Create(OpCodes.Ldloc, concrete),
                    il.Create(OpCodes.Brfalse, slow),
                    il.Create(OpCodes.Ldsfld, cache),
                    il.Create(OpCodes.Ldloc, concrete),
                    il.Create(OpCodes.Ldloca, result),
                    il.Create(OpCodes.Callvirt, (MethodReference)lookup.Operand),
                    il.Create(OpCodes.Brfalse, slow),
                    il.Create(OpCodes.Ldloc, result),
                    il.Create(OpCodes.Ret),
                    slow,
                }
            )
                il.InsertBefore(classify, instruction);

            // Only the native shared-key hit and successful creation paths
            // reach these returns. Exceptions leave the concrete key absent.
            foreach (
                var ret in body
                    .Instructions.SkipWhile(i => i != classify)
                    .Where(i => i.OpCode == OpCodes.Ret)
                    .ToArray()
            )
            {
                ret.OpCode = OpCodes.Stloc;
                ret.Operand = result;
                var cursor = ret;
                foreach (
                    var instruction in new[]
                    {
                        il.Create(OpCodes.Ldsfld, cache),
                        il.Create(OpCodes.Ldloc, concrete),
                        il.Create(OpCodes.Ldloc, result),
                        il.Create(OpCodes.Callvirt, (MethodReference)store.Operand),
                        il.Create(OpCodes.Ldloc, result),
                        il.Create(OpCodes.Ret),
                    }
                )
                {
                    il.InsertAfter(cursor, instruction);
                    cursor = instruction;
                }
            }
        }
    }
}
